use std::time::Duration;

use serde_json::{Value, json};
use ureq::Agent;

use crate::follow::ChainBlock;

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
    format!("0x{}", alloy_primitives::hex::encode(hash))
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
    let body = serde_json::to_vec(&payload).map_err(|err| err.to_string())?;
    let mut response = agent
        .post(rpc_url)
        .content_type("application/json")
        .send(body)
        .map_err(|err| err.to_string())?;
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|err| err.to_string())?;
    let parsed: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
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

pub fn parse_block(value: &Value) -> Result<ChainBlock, String> {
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
    let txs = value
        .get("transactions")
        .and_then(Value::as_array)
        .ok_or("block has no transactions")?;
    let mut transactions = Vec::with_capacity(txs.len());
    for tx in txs {
        let raw = if let Some(hash) = tx.as_str() {
            hash
        } else {
            tx.get("hash")
                .and_then(Value::as_str)
                .ok_or("transaction has no hash")?
        };
        transactions.push(parse_hash(raw)?);
    }
    Ok(ChainBlock {
        number,
        hash,
        transactions,
    })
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
    let bytes = alloy_primitives::hex::decode(hex).map_err(|err| err.to_string())?;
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
    push_newest(&mut transactions, &head.transactions);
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
        push_newest(&mut transactions, &block.transactions);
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
