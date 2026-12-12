use serde_json::Value;
use tungstenite::Message;

use crate::rpc::{self, parse_block, parse_quantity};
use crate::store::Store;

pub struct ChainBlock {
    pub number: u64,
    pub hash: [u8; 32],
    pub transactions: Vec<[u8; 32]>,
}

pub fn catch_up(
    store: &Store,
    head: ChainBlock,
    mut fetch: impl FnMut(u64) -> Result<ChainBlock, String>,
) -> Result<(), String> {
    match store.tip().map_err(|err| err.to_string())? {
        None => apply(store, &head)?,
        Some(tip) if tip.number < head.number => {
            for number in (tip.number + 1)..head.number {
                let block = fetch(number)?;
                if block.number != number {
                    return Err(format!("block {number} returned as {}", block.number));
                }
                apply(store, &block)?;
            }
            apply(store, &head)?;
        }
        Some(_) => {}
    }
    Ok(())
}

fn apply(store: &Store, block: &ChainBlock) -> Result<(), String> {
    store
        .apply_block(block.number, &block.hash, &block.transactions)
        .map_err(|err| err.to_string())
}

pub fn catch_up_rpc(store: &Store, rpc_url: &str) -> Result<(), String> {
    let agent = rpc::agent();
    let head = parse_block(&rpc::rpc(
        &agent,
        rpc_url,
        "eth_getBlockByNumber",
        serde_json::json!(["latest", true]),
    )?)?;
    catch_up(store, head, |number| {
        let value = rpc::rpc(
            &agent,
            rpc_url,
            "eth_getBlockByNumber",
            serde_json::json!([format!("0x{number:x}"), true]),
        )?;
        parse_block(&value)
    })
}

pub fn apply_new_head(store: &Store, rpc_url: &str, number: u64) -> Result<(), String> {
    let start = match store.tip().map_err(|err| err.to_string())? {
        Some(tip) if number <= tip.number => return Ok(()),
        Some(tip) => tip.number + 1,
        None => number,
    };
    let agent = rpc::agent();
    for height in start..=number {
        let value = rpc::rpc(
            &agent,
            rpc_url,
            "eth_getBlockByNumber",
            serde_json::json!([format!("0x{height:x}"), true]),
        )?;
        apply(store, &parse_block(&value)?)?;
    }
    Ok(())
}

pub fn subscribe_once(store: &Store, rpc_url: &str, ws_url: &str) -> Result<(), String> {
    let (mut socket, _) = tungstenite::connect(ws_url).map_err(|err| err.to_string())?;
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "eth_subscribe",
        "params": ["newHeads"],
    });
    socket
        .send(Message::text(request.to_string()))
        .map_err(|err| err.to_string())?;
    loop {
        match socket.read().map_err(|err| err.to_string())? {
            Message::Text(text) => on_socket_text(store, rpc_url, &text)?,
            Message::Ping(data) => {
                socket
                    .send(Message::Pong(data))
                    .map_err(|err| err.to_string())?;
            }
            Message::Close(_) => return Ok(()),
            _ => {}
        }
    }
}

fn on_socket_text(store: &Store, rpc_url: &str, text: &str) -> Result<(), String> {
    let value: Value = serde_json::from_str(text).map_err(|err| err.to_string())?;
    let Some(result) = value.pointer("/params/result") else {
        return Ok(());
    };
    let number = parse_quantity(
        result
            .get("number")
            .and_then(Value::as_str)
            .ok_or("new head has no number")?,
    )?;
    apply_new_head(store, rpc_url, number)
}
