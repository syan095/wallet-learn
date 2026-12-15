use std::{
    env, fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process,
    sync::{Arc, Mutex},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_consensus::{Transaction, transaction::SignerRecoverable};
use alloy_eips::eip2718::Decodable2718;
use alloy_primitives::{Address, hex};
use rusqlite::Connection;

use wallet_learn::{
    ledger::{BlockCommit, Credit, Ledger},
    signer::{DevSigner, Signer},
    status::{self, Page},
    store::Store,
    wallet_api::{self, below_balance},
};

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-web-{}-{nanos}.db", process::id()))
}

fn credit(payer: Address, amount: &str) -> Credit {
    Credit {
        deposit_id: [7; 32],
        chain_id: 1,
        block_hash: [1; 32],
        tx_hash: [2; 32],
        log_index: -1,
        user_id: "0".into(),
        asset: "eth".into(),
        amount: amount.into(),
        block_number: 3,
        payer: Some(payer),
    }
}

#[test]
fn external_register_is_next_index_and_cli_stays_unlinked() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let external = "0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737";
    let first = store.register_external(external).unwrap();
    assert_eq!(first.derivation_index, 0);
    assert!(store.register_external(external).is_err());
    assert_eq!(
        store
            .user_by_external(external)
            .unwrap()
            .unwrap()
            .deposit_address,
        first.deposit_address
    );
    let cli = store.register().unwrap();
    assert_eq!(cli.derivation_index, 1);
    assert!(
        store
            .user_by_external(&cli.deposit_address)
            .unwrap()
            .is_none()
    );
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn opening_an_old_database_adds_the_external_address() {
    let path = temp_db();
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "CREATE TABLE users (
            id TEXT PRIMARY KEY,
            deposit_address TEXT NOT NULL,
            derivation_index INTEGER NOT NULL
        )",
        [],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    let user = store
        .register_external("0x21A673d0232eEf4Aa6A73435985df09651504229")
        .unwrap();
    assert_eq!(
        store
            .user_by_external("0x21A673d0232eEf4Aa6A73435985df09651504229")
            .unwrap()
            .unwrap()
            .deposit_address,
        user.deposit_address
    );
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn a_new_credit_appends_three_raw_events_once() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let payer: Address = "0x21A673d0232eEf4Aa6A73435985df09651504229"
        .parse()
        .unwrap();
    let commit = BlockCommit {
        number: 3,
        hash: [1; 32],
        parent_hash: [0; 32],
        tx_hashes: vec![[2; 32]],
        credits: vec![credit(payer, "1000000000000000000")],
        chain_id: 1,
        included: vec![],
    };
    store.commit_block(&commit).unwrap();
    store.commit_block(&commit).unwrap();
    let events = store.newest_events(10).unwrap();
    assert_eq!(events.len(), 3);
    assert!(events[0].1.contains("\"kind\":\"seen\""));
    assert!(events[1].1.contains("\"kind\":\"succeeded\""));
    assert!(events[1].1.contains("\"amount\":\"1000000000000000000\""));
    assert!(events[2].1.contains("\"kind\":\"credited\""));
    assert!(events[2].1.contains("\"amount\":\"1000000000000000000\""));
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.newest_events(10).unwrap().len(), 3);
    drop(reopened);
    let _ = fs::remove_file(path);
}

#[test]
fn newest_ten_events_keep_order() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    for index in 0..12 {
        store.append_event(&format!("e{index}")).unwrap();
    }
    drop(store);
    let store = Store::open(&path).unwrap();
    let bodies = store
        .newest_events(10)
        .unwrap()
        .into_iter()
        .map(|(_, body)| body)
        .collect::<Vec<_>>();
    assert_eq!(
        bodies,
        (2..12).map(|index| format!("e{index}")).collect::<Vec<_>>()
    );
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn newest_thousand_events_keep_order() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    for index in 0..1002 {
        store.append_event(&format!("e{index}")).unwrap();
    }
    drop(store);
    let store = Store::open(&path).unwrap();
    let bodies = store
        .newest_events(1000)
        .unwrap()
        .into_iter()
        .map(|(_, body)| body)
        .collect::<Vec<_>>();
    assert_eq!(bodies.len(), 1000);
    assert_eq!(bodies[0], "e2");
    assert_eq!(bodies[999], "e1001");
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn pending_is_apart_from_the_ledger_and_errors_are_red() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let external = "0x21A673d0232eEf4Aa6A73435985df09651504229";
    let user = store.register_external(external).unwrap();
    store.set_balance(&user.id, "eth", "5").unwrap();
    store
        .set_pending(&user.id, "eth", "1000000000000000000")
        .unwrap();
    store.record_error("deposit block mismatch").unwrap();
    let bound = status::spawn(
        "127.0.0.1:0",
        Page {
            store: Arc::new(store),
            rpc_url: "http://127.0.0.1:1".into(),
            token_asset: "0x0000000000000000000000000000000000000001".into(),
            accounts: vec![external.parse().unwrap()],
            wallet_url: "http://127.0.0.1:1".into(),
        },
    )
    .unwrap();
    let page = http_get(bound, "/");
    assert!(page.contains("<ul id=\"feed\">"));
    assert!(!page.contains("<ol id=\"feed\">"));
    assert!(page.contains("height: 16em"));
    assert!(page.contains("overflow: auto"));
    assert!(page.contains("id=\"pending-eth\""));
    assert!(page.contains("event.kind === \"error\""));
    assert!(page.contains("className = \"error\""));
    let account = http_get(bound, &format!("/api/account?address={external}"));
    assert!(account.contains("\"ledger_eth\":\"5\""));
    assert!(account.contains("\"pending_eth\":\"1000000000000000000\""));
    let status = http_get(bound, "/api/status");
    assert!(status.contains("deposit block mismatch"));
    assert!(status.contains("\"kind\":\"error\""));
    let _ = fs::remove_file(path);
}

fn http_get(addr: std::net::SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut buf = String::new();
    stream.read_to_string(&mut buf).unwrap();
    buf.split("\r\n\r\n").nth(1).unwrap().to_string()
}

#[test]
fn an_over_available_withdraw_is_rejected_and_an_equal_amount_broadcasts() {
    let path = temp_db();
    let store = Arc::new(Store::open(&path).unwrap());
    let external = "0x21A673d0232eEf4Aa6A73435985df09651504229";
    let user = store.register_external(external).unwrap();
    store.set_balance(&user.id, "eth", "5").unwrap();
    store.set_pending(&user.id, "eth", "10").unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let rpc = spawn_rpc(Arc::clone(&sent), false);
    let vault: Address = "0x0535b91b26437c62DD68cc35854c7608Db8BAd83"
        .parse()
        .unwrap();
    let wallet =
        wallet_api::spawn("127.0.0.1:0", Arc::clone(&store), rpc, Address::ZERO, vault).unwrap();
    let rejected = http_post(
        wallet,
        "/withdraw",
        &format!(r#"{{"address":"{external}","token":"ETH","amount":"6"}}"#),
    );
    assert!(rejected.0 >= 400);
    assert!(sent.lock().unwrap().is_empty());
    assert!(store.withdrawals().unwrap().is_empty());
    assert_eq!(store.balance(&user.id, "eth").unwrap(), "5");

    let accepted = http_post(
        wallet,
        "/withdraw",
        &format!(r#"{{"address":"{external}","token":"ETH","amount":"5"}}"#),
    );
    assert_eq!(accepted.0, 200);
    let raw = sent.lock().unwrap()[0].trim_start_matches("0x").to_string();
    let bytes = hex::decode(raw).unwrap();
    let tx = alloy_consensus::TxEnvelope::decode_2718(&mut bytes.as_slice()).unwrap();
    assert_eq!(tx.recover_signer().unwrap(), DevSigner::new().address());
    assert_eq!(tx.to(), Some(vault));
    let row = store.withdrawals().unwrap().remove(0);
    assert_eq!(row.recipient.to_lowercase(), external.to_lowercase());
    assert_eq!(row.amount, "5");
    assert!(row.tx_hash.is_some());
    assert_eq!(store.balance(&user.id, "eth").unwrap(), "0");
    assert_eq!(store.pending_withdraw(&user.id, "eth").unwrap(), "5");
    assert_eq!(store.pending(&user.id, "eth").unwrap(), "10");
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn a_rejected_broadcast_returns_the_reserve() {
    let path = temp_db();
    let store = Arc::new(Store::open(&path).unwrap());
    let external = "0x21A673d0232eEf4Aa6A73435985df09651504229";
    let user = store.register_external(external).unwrap();
    store.set_balance(&user.id, "eth", "5").unwrap();
    let rpc = spawn_rpc(Arc::new(Mutex::new(Vec::new())), true);
    let wallet = wallet_api::spawn(
        "127.0.0.1:0",
        Arc::clone(&store),
        rpc,
        Address::ZERO,
        Address::ZERO,
    )
    .unwrap();
    let response = http_post(
        wallet,
        "/withdraw",
        &format!(r#"{{"address":"{external}","token":"ETH","amount":"5"}}"#),
    );
    assert!(response.0 >= 400);
    assert_eq!(store.balance(&user.id, "eth").unwrap(), "5");
    assert_eq!(store.pending_withdraw(&user.id, "eth").unwrap(), "0");
    assert!(store.withdrawals().unwrap().is_empty());
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn the_page_shows_pending_withdraw_and_the_stage_lines() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let external = "0x21A673d0232eEf4Aa6A73435985df09651504229";
    let user = store.register_external(external).unwrap();
    store
        .set_balance(&user.id, "eth", "1000000000000000000")
        .unwrap();
    store
        .request_withdraw(&user.id, "eth", "1000000000000000000", external)
        .unwrap();
    store
        .append_event(
            r#"{"kind":"withdraw_requested","user":"0x21A673d0232eEf4Aa6A73435985df09651504229","token":"ETH","amount":"1000000000000000000","tx":"0x11"}"#,
        )
        .unwrap();
    store
        .append_event(
            r#"{"kind":"withdraw_waiting","user":"0x21A673d0232eEf4Aa6A73435985df09651504229","token":"ETH","amount":"1000000000000000000","withdraw_id":"0x22"}"#,
        )
        .unwrap();
    store
        .append_event(
            r#"{"kind":"withdraw_finalized","user":"0x21A673d0232eEf4Aa6A73435985df09651504229","token":"ETH","amount":"1000000000000000000","withdraw_id":"0x22"}"#,
        )
        .unwrap();
    store
        .append_event(
            r#"{"kind":"error","message":"withdraw reserve short: tx 0x33 user 0 amount 1"}"#,
        )
        .unwrap();
    let bound = status::spawn(
        "127.0.0.1:0",
        Page {
            store: Arc::new(store),
            rpc_url: "http://127.0.0.1:1".into(),
            token_asset: "0x0000000000000000000000000000000000000001".into(),
            accounts: vec![external.parse().unwrap()],
            wallet_url: "http://127.0.0.1:1".into(),
        },
    )
    .unwrap();
    let page = http_get(bound, "/");
    let form = page.split("id=\"deposit-form\"").nth(1).unwrap();
    assert!(form.contains("id=\"withdraw\""));
    assert!(page.contains("Pending withdraw"));
    assert!(page.contains("withdraw requested: token: "));
    assert!(page.contains("withdraw waiting for finalize: withdrawId:"));
    assert!(page.contains("withdraw finalized: withdrawId:"));
    assert!(page.contains("greaterThan(raw, available)"));
    let guard = page.find("greaterThan(raw, available)").unwrap();
    let post = page.find("/api/withdraw").unwrap();
    assert!(guard < post);
    let account = http_get(bound, &format!("/api/account?address={external}"));
    assert!(account.contains("\"pending_withdraw_eth\":\"1000000000000000000\""));
    let stranger = http_get(
        bound,
        "/api/account?address=0x0000000000000000000000000000000000000002",
    );
    assert!(stranger.contains("\"registered\":false"));
    let status = http_get(bound, "/api/status");
    assert!(status.contains("withdraw_requested"));
    assert!(status.contains("withdraw_waiting"));
    assert!(status.contains("withdraw_finalized"));
    assert!(status.contains("withdraw reserve short"));
    assert!(page.contains("className = \"error\""));
    let _ = fs::remove_file(path);
}

fn spawn_rpc(sent: Arc<Mutex<Vec<String>>>, fail_send: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = read_body(&mut stream);
            let request: serde_json::Value =
                serde_json::from_slice(&body).unwrap_or(serde_json::json!({}));
            let method = request["method"].as_str().unwrap_or("");
            let result = if method == "eth_sendRawTransaction" && fail_send {
                let response = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": request["id"],
                    "error": {"code": -32000, "message": "broadcast rejected"},
                });
                let bytes = response.to_string();
                let raw = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}",
                    bytes.len()
                );
                let _ = stream.write_all(raw.as_bytes());
                continue;
            } else if method == "eth_sendRawTransaction" {
                sent.lock()
                    .unwrap()
                    .push(request["params"][0].as_str().unwrap_or("").to_string());
                serde_json::json!(
                    "0x0707070707070707070707070707070707070707070707070707070707070707"
                )
            } else if method == "eth_chainId" {
                serde_json::json!("0x7a69")
            } else if method == "eth_getTransactionCount" || method == "eth_gasPrice" {
                serde_json::json!("0x1")
            } else {
                serde_json::json!(null)
            };
            let response = serde_json::json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "result": result,
            });
            let bytes = response.to_string();
            let raw = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}",
                bytes.len()
            );
            let _ = stream.write_all(raw.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn read_body(stream: &mut TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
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
                let n = match stream.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&tmp[..n]);
            }
            return buf[start..(start + len).min(buf.len())].to_vec();
        }
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return Vec::new(),
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
}

fn http_post(addr: std::net::SocketAddr, path: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut buf = String::new();
    stream.read_to_string(&mut buf).unwrap();
    let status = buf
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    let body = buf.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    (status, body)
}

#[test]
fn amount_must_be_below_the_anvil_balance() {
    assert!(below_balance("1", "2"));
    assert!(!below_balance("2", "2"));
    assert!(!below_balance("10", "9"));
    assert!(below_balance("9", "10"));
    assert!(!below_balance("0", "0"));
}
