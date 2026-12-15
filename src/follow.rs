use std::{
    fmt::{Display, Formatter, Result as FmtResult},
    io::ErrorKind,
    time::Duration,
};

use serde_json::{Value, from_str, json};
use tungstenite::{Error, Message, connect, stream::MaybeTlsStream};
use ureq::Agent;

use crate::{
    chain::{Block, Chain, ChainError},
    ledger::{Ledger, NEGATIVE_UNWIND, ReceiptBlock},
    rpc::{self, Header, attach_receipts, parse_block, parse_header, parse_quantity},
    withdraw::SurvivingTx,
};

#[derive(Debug)]
pub enum FollowError {
    Fatal(String),
    Retry(String),
}

impl Display for FollowError {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Self::Fatal(err) | Self::Retry(err) => write!(f, "{err}"),
        }
    }
}

impl FollowError {
    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::Fatal(_))
    }
}

pub fn catch_up<S, F, H>(
    chain: &mut Chain<S>,
    head: Block,
    max_rewind_depth: u64,
    mut fetch: F,
    mut header: H,
) -> Result<(), FollowError>
where
    S: Ledger,
    F: FnMut(u64) -> Result<Block, String>,
    H: FnMut([u8; 32]) -> Result<Header, String>,
{
    let Some(tip) = chain.ledger.tip().map_err(FollowError::Retry)? else {
        return chain.import_block(&head).map_err(follow_from_chain);
    };
    if head.hash == tip.hash {
        return Ok(());
    }
    if let Some(number) = chain
        .ledger
        .block_number(&head.hash)
        .map_err(FollowError::Retry)?
    {
        if number < tip.number {
            let depth = tip.number - number;
            if depth > max_rewind_depth {
                return Err(fatal(
                    &chain.ledger,
                    format!("rewind of {depth} blocks exceeds max_rewind_depth {max_rewind_depth}"),
                ));
            }
            return rewind_withdraws(chain, &head.hash, &[]).map_err(follow_from_chain);
        }
    }
    if head.number > tip.number && extends_tip(chain, &tip.hash, &head, &mut fetch)? {
        return Ok(());
    }
    let (ancestor, ancestor_number) = find_ancestor(chain, &head, &mut header)?;
    let depth = tip.number.saturating_sub(ancestor_number);
    if depth > max_rewind_depth {
        return Err(fatal(
            &chain.ledger,
            format!("rewind of {depth} blocks exceeds max_rewind_depth {max_rewind_depth}"),
        ));
    }
    let mut fresh = Vec::new();
    let mut number = ancestor_number + 1;
    while number < head.number {
        let block = fetch(number).map_err(FollowError::Retry)?;
        if block.number != number {
            return Err(FollowError::Retry(format!(
                "block {number} returned as {}",
                block.number
            )));
        }
        fresh.push(block);
        number += 1;
    }
    if head.number > ancestor_number {
        fresh.push(head.clone());
    }
    let surviving = surviving_txs(&fresh);
    rewind_withdraws(chain, &ancestor, &surviving).map_err(follow_from_chain)?;
    for block in &fresh {
        chain.import_block(block).map_err(follow_from_chain)?;
    }
    Ok(())
}

/// Plan withdrawal cancels against the blocks still saved, then unwind, then apply.
///
/// The plan has to be made before `unwind` drops those blocks. `surviving` is
/// the transactions on the chain that will replace them. A finalized withdrawal
/// on a dropped block, or a cancel that would make `pending_withdraw` negative,
/// records the error and returns [`ChainError::Negative`] without unwinding.
fn rewind_withdraws<S: Ledger>(
    chain: &mut Chain<S>,
    ancestor: &[u8; 32],
    surviving: &[SurvivingTx],
) -> Result<(), ChainError> {
    let dropped = dropped_hashes(&chain.ledger, ancestor)?;
    let plan = chain
        .ledger
        .plan_withdraw_rewind(&dropped, surviving)
        .map_err(|err| {
            if fatal_ledger(&err) {
                let _ = chain.ledger.record_error(&err);
                ChainError::Negative
            } else {
                ChainError::Ledger(err)
            }
        })?;
    chain.unwind(ancestor)?;
    chain
        .ledger
        .apply_withdraw_rewind(&plan)
        .map_err(ChainError::Ledger)
}

fn fatal_ledger(err: &str) -> bool {
    err == NEGATIVE_UNWIND || err.starts_with("withdraw reserve short")
}

/// Block hashes from the saved tip back to, but not including, `ancestor`.
fn dropped_hashes<S: Ledger>(ledger: &S, ancestor: &[u8; 32]) -> Result<Vec<[u8; 32]>, ChainError> {
    let Some(tip) = ledger.tip().map_err(ChainError::Ledger)? else {
        return Ok(Vec::new());
    };
    let mut hash = tip.hash;
    let mut dropped = Vec::new();
    while hash != *ancestor {
        dropped.push(hash);
        hash = ledger
            .parent_hash(&hash)
            .map_err(ChainError::Ledger)?
            .ok_or_else(|| ChainError::Ledger("ancestor is not on the saved chain".into()))?;
    }
    Ok(dropped)
}

/// Transactions in the blocks that are about to be imported.
///
/// A withdrawn transaction is kept only when it appears here. A hash that
/// exists only on the dropped branch is absent.
fn surviving_txs(blocks: &[Block]) -> Vec<SurvivingTx> {
    blocks
        .iter()
        .flat_map(|block| {
            block.transactions.iter().map(|tx| SurvivingTx {
                tx_hash: tx.hash,
                block_hash: block.hash,
                block_number: block.number,
                succeeded: tx.succeeded,
            })
        })
        .collect()
}

fn extends_tip<S, F>(
    chain: &mut Chain<S>,
    tip_hash: &[u8; 32],
    head: &Block,
    fetch: &mut F,
) -> Result<bool, FollowError>
where
    S: Ledger,
    F: FnMut(u64) -> Result<Block, String>,
{
    let tip = chain.ledger.tip().map_err(FollowError::Retry)?;
    let Some(tip) = tip else {
        return Ok(false);
    };
    if head.number == tip.number + 1 {
        if head.parent_hash != *tip_hash {
            return Ok(false);
        }
        chain.import_block(head).map_err(follow_from_chain)?;
        return Ok(true);
    }
    let next = fetch(tip.number + 1).map_err(FollowError::Retry)?;
    if next.number != tip.number + 1 {
        return Err(FollowError::Retry(format!(
            "block {} returned as {}",
            tip.number + 1,
            next.number
        )));
    }
    if next.parent_hash != *tip_hash {
        return Ok(false);
    }
    chain.import_block(&next).map_err(follow_from_chain)?;
    import_through(chain, tip.number + 2, head, fetch)?;
    Ok(true)
}

fn import_through<S, F>(
    chain: &mut Chain<S>,
    from_number: u64,
    head: &Block,
    fetch: &mut F,
) -> Result<(), FollowError>
where
    S: Ledger,
    F: FnMut(u64) -> Result<Block, String>,
{
    if head.number < from_number {
        return Ok(());
    }
    let mut number = from_number;
    while number < head.number {
        let block = fetch(number).map_err(FollowError::Retry)?;
        if block.number != number {
            return Err(FollowError::Retry(format!(
                "block {number} returned as {}",
                block.number
            )));
        }
        chain.import_block(&block).map_err(follow_from_chain)?;
        number += 1;
    }
    chain.import_block(head).map_err(follow_from_chain)?;
    Ok(())
}

fn find_ancestor<S, H>(
    chain: &Chain<S>,
    head: &Block,
    header: &mut H,
) -> Result<([u8; 32], u64), FollowError>
where
    S: Ledger,
    H: FnMut([u8; 32]) -> Result<Header, String>,
{
    let Some(min) = chain
        .ledger
        .min_block_number()
        .map_err(FollowError::Retry)?
    else {
        return Err(fatal(
            &chain.ledger,
            "rewind did not find a saved ancestor".to_string(),
        ));
    };
    let mut current = Header {
        number: head.number,
        hash: head.hash,
        parent_hash: head.parent_hash,
    };
    loop {
        if let Some(number) = chain
            .ledger
            .block_number(&current.hash)
            .map_err(FollowError::Retry)?
        {
            return Ok((current.hash, number));
        }
        if let Some(number) = chain
            .ledger
            .block_number(&current.parent_hash)
            .map_err(FollowError::Retry)?
        {
            return Ok((current.parent_hash, number));
        }
        if current.number < min || current.number.saturating_sub(1) < min {
            return Err(fatal(
                &chain.ledger,
                "rewind did not find a saved ancestor".to_string(),
            ));
        }
        let parent = header(current.parent_hash).map_err(FollowError::Retry)?;
        if parent.hash != current.parent_hash {
            return Err(FollowError::Retry(
                "header hash does not match parent".into(),
            ));
        }
        if parent.number >= current.number {
            return Err(FollowError::Retry("parent is not lower".into()));
        }
        if parent.number < min
            && chain
                .ledger
                .block_number(&parent.hash)
                .map_err(FollowError::Retry)?
                .is_none()
        {
            return Err(fatal(
                &chain.ledger,
                "rewind did not find a saved ancestor".to_string(),
            ));
        }
        current = parent;
    }
}

fn follow_from_chain(err: ChainError) -> FollowError {
    match err {
        ChainError::Negative => FollowError::Fatal(err.to_string()),
        other => FollowError::Retry(other.to_string()),
    }
}

pub fn catch_up_rpc<S: Ledger>(
    chain: &mut Chain<S>,
    rpc_url: &str,
    max_rewind_depth: u64,
) -> Result<(), FollowError> {
    let agent = rpc::agent();
    let head = load_block(&agent, rpc_url, "latest").map_err(FollowError::Retry)?;
    catch_up(
        chain,
        head,
        max_rewind_depth,
        |number| load_block(&agent, rpc_url, &format!("0x{number:x}")),
        |hash| load_header(&agent, rpc_url, hash),
    )?;
    finalize_rpc(chain, rpc_url)
}

pub fn apply_new_head<S: Ledger>(
    chain: &mut Chain<S>,
    rpc_url: &str,
    number: u64,
    max_rewind_depth: u64,
) -> Result<(), FollowError> {
    let agent = rpc::agent();
    let head = load_block(&agent, rpc_url, &format!("0x{number:x}")).map_err(FollowError::Retry)?;
    catch_up(
        chain,
        head,
        max_rewind_depth,
        |height| load_block(&agent, rpc_url, &format!("0x{height:x}")),
        |hash| load_header(&agent, rpc_url, hash),
    )?;
    finalize_rpc(chain, rpc_url)
}

fn finalize_rpc<S: Ledger>(chain: &mut Chain<S>, rpc_url: &str) -> Result<(), FollowError> {
    let agent = rpc::agent();
    let value = rpc::rpc(
        &agent,
        rpc_url,
        "eth_getBlockByNumber",
        json!(["finalized", false]),
    )
    .map_err(FollowError::Retry)?;
    if value.is_null() {
        return Ok(());
    }
    let header = parse_header(&value).map_err(FollowError::Retry)?;
    let txs = chain
        .ledger
        .pending_txs_until(&header.hash)
        .map_err(FollowError::Retry)?;
    let mut receipts = Vec::new();
    for tx_hash in txs {
        if let Some(receipt) = load_receipt(&agent, rpc_url, tx_hash).map_err(FollowError::Retry)? {
            receipts.push(receipt);
        }
    }
    match chain.ledger.finalize_to(&header.hash, &receipts) {
        Ok(()) => Ok(()),
        Err(err) if err == NEGATIVE_UNWIND || err.starts_with("withdraw reserve short") => {
            Err(FollowError::Fatal(err))
        }
        Err(err) => Err(FollowError::Retry(err)),
    }
}

fn load_receipt(
    agent: &Agent,
    rpc_url: &str,
    tx_hash: [u8; 32],
) -> Result<Option<ReceiptBlock>, String> {
    let value = rpc::rpc(
        agent,
        rpc_url,
        "eth_getTransactionReceipt",
        json!([rpc::format_hash(&tx_hash)]),
    )?;
    if value.is_null() {
        return Ok(None);
    }
    let block_hash = rpc::parse_hash(
        value
            .get("blockHash")
            .and_then(Value::as_str)
            .ok_or("receipt has no blockHash")?,
    )?;
    let block_number = parse_quantity(
        value
            .get("blockNumber")
            .and_then(Value::as_str)
            .ok_or("receipt has no blockNumber")?,
    )?;
    let status = value.get("status").and_then(Value::as_str).unwrap_or("0x1");
    Ok(Some(ReceiptBlock {
        tx_hash,
        block_hash,
        block_number,
        succeeded: status == "0x1",
    }))
}

fn fatal<S: Ledger>(ledger: &S, message: String) -> FollowError {
    let _ = ledger.record_error(&message);
    FollowError::Fatal(message)
}

pub fn load_block(agent: &Agent, rpc_url: &str, tag: &str) -> Result<Block, String> {
    let mut block = parse_block(&rpc::rpc(
        agent,
        rpc_url,
        "eth_getBlockByNumber",
        json!([tag, true]),
    )?)?;
    let receipts = rpc::rpc(agent, rpc_url, "eth_getBlockReceipts", json!([tag]))?;
    attach_receipts(&mut block, &receipts)?;
    Ok(block)
}

pub fn load_header(agent: &Agent, rpc_url: &str, hash: [u8; 32]) -> Result<Header, String> {
    let value = rpc::rpc(
        agent,
        rpc_url,
        "eth_getBlockByHash",
        json!([rpc::format_hash(&hash), false]),
    )?;
    parse_header(&value)
}

pub fn subscribe_once<S: Ledger>(
    chain: &mut Chain<S>,
    rpc_url: &str,
    ws_url: &str,
    max_rewind_depth: u64,
) -> Result<(), FollowError> {
    let (mut socket, _) = connect(ws_url).map_err(|err| FollowError::Retry(err.to_string()))?;
    if let MaybeTlsStream::Plain(tcp) = socket.get_mut() {
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(1)));
    }
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "eth_subscribe",
        "params": ["newHeads"],
    });
    socket
        .send(Message::text(request.to_string()))
        .map_err(|err| FollowError::Retry(err.to_string()))?;
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                if on_socket_text(chain, rpc_url, &text, max_rewind_depth)? {
                    return Ok(());
                }
            }
            Ok(Message::Ping(data)) => {
                socket
                    .send(Message::Pong(data))
                    .map_err(|err| FollowError::Retry(err.to_string()))?;
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(Error::Io(err))
                if err.kind() == ErrorKind::WouldBlock || err.kind() == ErrorKind::TimedOut =>
            {
                return Ok(());
            }
            Err(err) => return Err(FollowError::Retry(err.to_string())),
        }
    }
}

fn on_socket_text<S: Ledger>(
    chain: &mut Chain<S>,
    rpc_url: &str,
    text: &str,
    max_rewind_depth: u64,
) -> Result<bool, FollowError> {
    let value: Value = from_str(text).map_err(|err| FollowError::Retry(err.to_string()))?;
    let Some(result) = value.pointer("/params/result") else {
        return Ok(false);
    };
    let number = parse_quantity(
        result
            .get("number")
            .and_then(Value::as_str)
            .ok_or_else(|| FollowError::Retry("new head has no number".into()))?,
    )
    .map_err(FollowError::Retry)?;
    apply_new_head(chain, rpc_url, number, max_rewind_depth)?;
    Ok(true)
}
