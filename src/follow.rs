use std::{io::ErrorKind, time::Duration};

use serde_json::{Value, from_str, json};
use tungstenite::{Error, Message, connect, stream::MaybeTlsStream};
use ureq::Agent;

use crate::{
    chain::{Block, Chain},
    ledger::Ledger,
    rpc::{self, attach_receipts, parse_block, parse_quantity},
};

pub fn catch_up<S: Ledger>(
    chain: &mut Chain<S>,
    head: Block,
    mut fetch: impl FnMut(u64) -> Result<Block, String>,
) -> Result<(), String> {
    match chain.ledger.tip()? {
        None => chain.import_block(&head).map_err(|err| err.to_string())?,
        Some(tip) if tip.number < head.number => {
            for number in (tip.number + 1)..head.number {
                let block = fetch(number)?;
                if block.number != number {
                    return Err(format!("block {number} returned as {}", block.number));
                }
                chain.import_block(&block).map_err(|err| err.to_string())?;
            }
            chain.import_block(&head).map_err(|err| err.to_string())?;
        }
        Some(_) => {}
    }
    Ok(())
}

pub fn catch_up_rpc<S: Ledger>(chain: &mut Chain<S>, rpc_url: &str) -> Result<(), String> {
    let agent = rpc::agent();
    let head = load_block(&agent, rpc_url, "latest")?;
    catch_up(chain, head, |number| {
        load_block(&agent, rpc_url, &format!("0x{number:x}"))
    })
}

pub fn apply_new_head<S: Ledger>(
    chain: &mut Chain<S>,
    rpc_url: &str,
    number: u64,
) -> Result<(), String> {
    let start = match chain.ledger.tip()? {
        Some(tip) if number <= tip.number => return Ok(()),
        Some(tip) => tip.number + 1,
        None => number,
    };
    let agent = rpc::agent();
    for height in start..=number {
        let block = load_block(&agent, rpc_url, &format!("0x{height:x}"))?;
        chain.import_block(&block).map_err(|err| err.to_string())?;
    }
    Ok(())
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

pub fn subscribe_once<S: Ledger>(
    chain: &mut Chain<S>,
    rpc_url: &str,
    ws_url: &str,
) -> Result<(), String> {
    let (mut socket, _) = connect(ws_url).map_err(|err| err.to_string())?;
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
        .map_err(|err| err.to_string())?;
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                if on_socket_text(chain, rpc_url, &text)? {
                    return Ok(());
                }
            }
            Ok(Message::Ping(data)) => {
                socket
                    .send(Message::Pong(data))
                    .map_err(|err| err.to_string())?;
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(Error::Io(err))
                if err.kind() == ErrorKind::WouldBlock || err.kind() == ErrorKind::TimedOut =>
            {
                return Ok(());
            }
            Err(err) => return Err(err.to_string()),
        }
    }
}

fn on_socket_text<S: Ledger>(
    chain: &mut Chain<S>,
    rpc_url: &str,
    text: &str,
) -> Result<bool, String> {
    let value: Value = from_str(text).map_err(|err| err.to_string())?;
    let Some(result) = value.pointer("/params/result") else {
        return Ok(false);
    };
    let number = parse_quantity(
        result
            .get("number")
            .and_then(Value::as_str)
            .ok_or("new head has no number")?,
    )?;
    apply_new_head(chain, rpc_url, number)?;
    Ok(true)
}
