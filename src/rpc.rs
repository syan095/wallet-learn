use std::time::Duration;

use alloy_primitives::{
    Address, U256,
    hex::{decode, encode},
};
use serde_json::{Value, from_str, json, to_vec};
use ureq::Agent;

use crate::chain::{Block, Log, Tx};

pub fn ws_url(rpc_url: &str) -> Result<String, String> {
    if let Some(rest) = rpc_url.strip_prefix("https://") {
        Ok(format!("wss://{rest}"))
    } else if let Some(rest) = rpc_url.strip_prefix("http://") {
        Ok(format!("ws://{rest}"))
    } else {
        Err(format!(
            "rpc url must start with http:// or https://, got {rpc_url}"
        ))
    }
}

pub fn format_hash(hash: &[u8; 32]) -> String {
    format!("0x{}", encode(hash))
}

pub fn agent() -> Agent {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(2)))
        .build()
        .into()
}

pub fn rpc(agent: &Agent, rpc_url: &str, method: &str, params: Value) -> Result<Value, String> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let body = to_vec(&payload).map_err(|err| err.to_string())?;
    let mut response = agent
        .post(rpc_url)
        .content_type("application/json")
        .send(body)
        .map_err(|err| err.to_string())?;
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|err| err.to_string())?;
    let parsed: Value = from_str(&text).map_err(|err| err.to_string())?;
    if let Some(err) = parsed.get("error") {
        if !err.is_null() {
            return Err(err.to_string());
        }
    }
    parsed
        .get("result")
        .cloned()
        .ok_or_else(|| "rpc response has no result".to_string())
}

pub struct Header {
    pub number: u64,
    pub hash: [u8; 32],
    pub parent_hash: [u8; 32],
}

pub fn parse_header(value: &Value) -> Result<Header, String> {
    if value.is_null() {
        return Err("block is null".to_string());
    }
    let number = parse_quantity(
        value
            .get("number")
            .and_then(Value::as_str)
            .ok_or("block has no number")?,
    )?;
    let hash = parse_hash(
        value
            .get("hash")
            .and_then(Value::as_str)
            .ok_or("block has no hash")?,
    )?;
    let parent_hash = parse_hash(
        value
            .get("parentHash")
            .and_then(Value::as_str)
            .ok_or("block has no parentHash")?,
    )?;
    Ok(Header {
        number,
        hash,
        parent_hash,
    })
}

pub fn parse_block(value: &Value) -> Result<Block, String> {
    if value.is_null() {
        return Err("block is null".to_string());
    }
    let number = parse_quantity(
        value
            .get("number")
            .and_then(Value::as_str)
            .ok_or("block has no number")?,
    )?;
    let hash = parse_hash(
        value
            .get("hash")
            .and_then(Value::as_str)
            .ok_or("block has no hash")?,
    )?;
    let parent_hash = parse_hash(
        value
            .get("parentHash")
            .and_then(Value::as_str)
            .ok_or("block has no parentHash")?,
    )?;
    let txs = value
        .get("transactions")
        .and_then(Value::as_array)
        .ok_or("block has no transactions")?;
    let mut transactions = Vec::with_capacity(txs.len());
    for tx in txs {
        transactions.push(parse_tx(tx)?);
    }
    Ok(Block {
        number,
        hash,
        parent_hash,
        transactions,
    })
}

pub fn attach_receipts(block: &mut Block, receipts: &Value) -> Result<(), String> {
    let receipts = receipts.as_array().ok_or("receipts are not an array")?;
    for receipt in receipts {
        let hash = parse_hash(
            receipt
                .get("transactionHash")
                .and_then(Value::as_str)
                .ok_or("receipt has no transactionHash")?,
        )?;
        let status = receipt
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("0x0");
        let Some(tx) = block.transactions.iter_mut().find(|tx| tx.hash == hash) else {
            continue;
        };
        tx.succeeded = status == "0x1";
        tx.logs.clear();
        if !tx.succeeded {
            continue;
        }
        let Some(logs) = receipt.get("logs").and_then(Value::as_array) else {
            continue;
        };
        for log in logs {
            tx.logs.push(parse_log(log)?);
        }
    }
    Ok(())
}

fn parse_tx(value: &Value) -> Result<Tx, String> {
    if let Some(hash) = value.as_str() {
        return Ok(Tx {
            hash: parse_hash(hash)?,
            from: None,
            succeeded: true,
            to: None,
            value: U256::ZERO,
            logs: Vec::new(),
        });
    }
    let hash = parse_hash(
        value
            .get("hash")
            .and_then(Value::as_str)
            .ok_or("transaction has no hash")?,
    )?;
    let to = match value.get("to").and_then(Value::as_str) {
        Some(raw) => Some(raw.parse::<Address>().map_err(|err| err.to_string())?),
        None => None,
    };
    let amount = match value.get("value").and_then(Value::as_str) {
        Some(raw) => parse_u256(raw)?,
        None => U256::ZERO,
    };
    let from = match value.get("from").and_then(Value::as_str) {
        Some(raw) => Some(raw.parse::<Address>().map_err(|err| err.to_string())?),
        None => None,
    };
    Ok(Tx {
        hash,
        from,
        succeeded: true,
        to,
        value: amount,
        logs: Vec::new(),
    })
}

fn parse_log(value: &Value) -> Result<Log, String> {
    let index = i64::try_from(parse_quantity(
        value
            .get("logIndex")
            .and_then(Value::as_str)
            .ok_or("log has no logIndex")?,
    )?)
    .map_err(|_| "log index does not fit".to_string())?;
    let address = value
        .get("address")
        .and_then(Value::as_str)
        .ok_or("log has no address")?
        .parse::<Address>()
        .map_err(|err| err.to_string())?;
    let topics = value
        .get("topics")
        .and_then(Value::as_array)
        .ok_or("log has no topics")?;
    let mut decoded = Vec::with_capacity(topics.len());
    for topic in topics {
        decoded.push(parse_hash(
            topic.as_str().ok_or("log topic is not a string")?,
        )?);
    }
    let data = decode_hex(
        value
            .get("data")
            .and_then(Value::as_str)
            .ok_or("log has no data")?,
    )?;
    Ok(Log {
        index,
        address,
        topics: decoded,
        data,
    })
}

pub fn eth_balance(agent: &Agent, rpc_url: &str, address: &str) -> Result<String, String> {
    let value = rpc(agent, rpc_url, "eth_getBalance", json!([address, "latest"]))?;
    let hex = value.as_str().ok_or("balance is not a string")?;
    Ok(parse_u256(hex)?.to_string())
}

pub fn token_balance(
    agent: &Agent,
    rpc_url: &str,
    token: &str,
    holder: &str,
) -> Result<String, String> {
    let holder: Address = holder.parse().map_err(|_| format!("地址无效: {holder}"))?;
    let mut data = vec![0x70, 0xa0, 0x82, 0x31];
    data.extend_from_slice(&[0u8; 12]);
    data.extend_from_slice(holder.as_slice());
    let value = rpc(
        agent,
        rpc_url,
        "eth_call",
        json!([{"to": token, "data": format!("0x{}", encode(&data))}, "latest"]),
    )?;
    let hex = value.as_str().ok_or("token balance is not a string")?;
    Ok(parse_u256(hex)?.to_string())
}

pub fn token_decimals(agent: &Agent, rpc_url: &str, token: &str) -> Result<u32, String> {
    let value = rpc(
        agent,
        rpc_url,
        "eth_call",
        json!([{"to": token, "data": "0x313ce567"}, "latest"]),
    )?;
    let hex = value.as_str().ok_or("decimals are not a string")?;
    let parsed = parse_u256(hex)?;
    u32::try_from(parsed).map_err(|_| "decimals do not fit".to_string())
}

fn parse_u256(hex: &str) -> Result<U256, String> {
    let hex = hex.strip_prefix("0x").unwrap_or(hex);
    if hex.is_empty() {
        return Ok(U256::ZERO);
    }
    U256::from_str_radix(hex, 16).map_err(|err| err.to_string())
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, String> {
    let hex = hex.strip_prefix("0x").unwrap_or(hex);
    if hex.is_empty() {
        return Ok(Vec::new());
    }
    decode(hex).map_err(|err| err.to_string())
}

pub fn parse_quantity(hex: &str) -> Result<u64, String> {
    let hex = hex.strip_prefix("0x").unwrap_or(hex);
    if hex.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(hex, 16).map_err(|err| err.to_string())
}

pub fn parse_hash(hex: &str) -> Result<[u8; 32], String> {
    let hex = hex.strip_prefix("0x").unwrap_or(hex);
    let bytes = decode(hex).map_err(|err| err.to_string())?;
    bytes
        .try_into()
        .map_err(|_| "hash is not 32 bytes".to_string())
}

pub struct AnvilPanel {
    pub ok: bool,
    pub error: Option<String>,
    pub block_number: Option<u64>,
    pub block_hash: Option<String>,
    pub transactions: Vec<String>,
}

pub fn anvil_panel(rpc_url: &str) -> AnvilPanel {
    match collect_anvil(rpc_url) {
        Ok(panel) => panel,
        Err(error) => AnvilPanel {
            ok: false,
            error: Some(error),
            block_number: None,
            block_hash: None,
            transactions: Vec::new(),
        },
    }
}

fn collect_anvil(rpc_url: &str) -> Result<AnvilPanel, String> {
    let agent = agent();
    let head = parse_block(&rpc(
        &agent,
        rpc_url,
        "eth_getBlockByNumber",
        json!(["latest", true]),
    )?)?;
    let mut transactions = Vec::new();
    push_newest(
        &mut transactions,
        &head
            .transactions
            .iter()
            .map(|tx| tx.hash)
            .collect::<Vec<_>>(),
    );
    let mut number = head.number;
    let mut seen = 1u32;
    while transactions.len() < 20 && number > 0 && seen < 2048 {
        number -= 1;
        seen += 1;
        let value = rpc(
            &agent,
            rpc_url,
            "eth_getBlockByNumber",
            json!([format!("0x{number:x}"), true]),
        )?;
        if value.is_null() {
            break;
        }
        let block = parse_block(&value)?;
        push_newest(
            &mut transactions,
            &block
                .transactions
                .iter()
                .map(|tx| tx.hash)
                .collect::<Vec<_>>(),
        );
    }
    Ok(AnvilPanel {
        ok: true,
        error: None,
        block_number: Some(head.number),
        block_hash: Some(format_hash(&head.hash)),
        transactions: transactions.iter().map(format_hash).collect(),
    })
}

fn push_newest(out: &mut Vec<[u8; 32]>, txs: &[[u8; 32]]) {
    for tx in txs.iter().rev() {
        if out.len() == 20 {
            return;
        }
        out.push(*tx);
    }
}
