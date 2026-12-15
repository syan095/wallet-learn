use std::{
    env,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process, thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use alloy_primitives::Address;
use serde_json::{Value, from_slice, json};
use tungstenite::{Message, accept};

use wallet_learn::{
    chain::Chain, follow::subscribe_once, ledger::BlockCommit, rpc::format_hash, store::Store,
};

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-sub-{}-{nanos}.db", process::id()))
}

fn hash(byte: u8) -> [u8; 32] {
    let mut hash = [0u8; 32];
    hash[31] = byte;
    hash
}

fn read_body(stream: &mut TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    loop {
        if let Some(end) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            let mut len = 0usize;
            for line in headers.lines() {
                if let Some(value) = line.trim().strip_prefix("content-length:") {
                    len = value.trim().parse().unwrap_or(0);
                }
            }
            let start = end + 4;
            while buf.len() < start + len {
                let n = stream.read(&mut tmp).unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            return buf[start..start + len].to_vec();
        }
        match stream.read(&mut tmp) {
            Ok(0) => return Vec::new(),
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => return Vec::new(),
        }
    }
}

#[test]
fn new_head_appends_transactions_newest_last_in_the_block() {
    let t8a = hash(1);
    let t8b = hash(2);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rpc_port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = read_body(&mut stream);
            if body.is_empty() {
                continue;
            }
            let request: Value = from_slice(&body).unwrap();
            let method = request["method"].as_str().unwrap_or("");
            let tag = request["params"][0].as_str().unwrap_or("");
            let result = if method == "eth_getBlockReceipts" {
                json!([])
            } else if tag == "0x8" {
                json!({
                    "number": "0x8",
                    "hash": format_hash(&hash(8)),
                    "parentHash": format_hash(&hash(7)),
                    "transactions": [
                        {"hash": format_hash(&t8a)},
                        {"hash": format_hash(&t8b)},
                    ],
                })
            } else {
                Value::Null
            };
            let response = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
            let bytes = response.to_string();
            let raw = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}",
                bytes.len()
            );
            let _ = stream.write_all(raw.as_bytes());
        }
    });

    let ws_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();
    thread::spawn(move || {
        let (stream, _) = ws_listener.accept().unwrap();
        let mut socket = accept(stream).unwrap();
        let _ = socket.read().unwrap();
        let note = json!({
            "jsonrpc": "2.0",
            "method": "eth_subscription",
            "params": {
                "subscription": "0x1",
                "result": {"number": "0x8", "hash": format_hash(&hash(80))}
            }
        });
        socket.send(Message::text(note.to_string())).unwrap();
        socket.send(Message::Close(None)).unwrap();
        let _ = socket.read();
    });

    let path = temp_db();
    let store = Store::open(&path).unwrap();
    store
        .commit_block(&BlockCommit {
            number: 7,
            hash: hash(7),
            parent_hash: [0; 32],
            tx_hashes: vec![],
            credits: vec![],
            chain_id: 1,
            included: vec![],
        })
        .unwrap();
    let mut chain = Chain::new(store, 31337, Address::ZERO);
    subscribe_once(
        &mut chain,
        &format!("http://127.0.0.1:{rpc_port}"),
        &format!("ws://127.0.0.1:{ws_port}"),
        64,
    )
    .unwrap();

    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 8);
    assert_eq!(chain.ledger.scanned_txs().unwrap(), vec![t8b, t8a]);
}
