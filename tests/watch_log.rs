use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use wallet_learn::{
    ledger::{BlockCommit, IncludedTx, Ledger},
    store::Store,
};

fn temp_root() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!("wallet-watch-{}-{nanos}", process::id()));
    fs::create_dir_all(root.join("data")).unwrap();
    root
}

fn write_config(root: &Path, db: &Path) -> PathBuf {
    let path = root.join("devnet.toml");
    fs::write(
        &path,
        format!(
            r#"
rpc_url = "http://127.0.0.1:1"
vault_owner = "0x36e6c79e20091AFB64E337F0738704f7Fe36327f"
vault_address = "0x0535b91b26437c62DD68cc35854c7608Db8BAd83"
token_address = "0xa9941b637514f91162349f666b196B5048c808c0"
external_accounts = [
  "0x21A673d0232eEf4Aa6A73435985df09651504229",
  "0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737",
  "0xF24C59b31340e229f4b8F315Ee5Fa4769873Ba73",
  "0xb139C826fAF2954fF74CF51BC892352666C778D8",
  "0xFE6e71F2EA19DC2382e3774FfAB512a11599a1F1",
]
gas_station = "0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3"
database_path = "{}"
max_rewind_depth = 64
"#,
            db.display()
        ),
    )
    .unwrap();
    path
}

#[test]
fn watch_logs_rpc_failure_and_stays_up_until_interrupt() {
    let root = temp_root();
    let db = root.join("data").join("wallet.db");
    let store = Store::open(&db).unwrap();
    store
        .commit_block(&BlockCommit {
            number: 1,
            hash: [1; 32],
            parent_hash: [0; 32],
            tx_hashes: vec![],
            credits: vec![],
            chain_id: 1,
            included: vec![],
        })
        .unwrap();
    drop(store);
    let config = write_config(&root, &db);
    let mut child = Command::new(env!("CARGO_BIN_EXE_wallet"))
        .args(["watch", "--config", config.to_str().unwrap()])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let log_path = root.join("data").join("relayer.log");
    let mut log = String::new();
    for _ in 0..50 {
        if log_path.exists() {
            log = fs::read_to_string(&log_path).unwrap_or_default();
        }
        if log.contains("started") && log.to_ascii_lowercase().contains("error") {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(child.try_wait().unwrap().is_none(), "watch exited: {log}");
    assert!(log.contains("started"), "{log}");
    assert!(log.to_ascii_lowercase().contains("error"), "{log}");
    assert!(!log.contains("keen"));
    assert!(!log.contains("aa31172c25679c8969a8959257ab1ba3f03f847ffe664ddde5c8e07f24b9f488"));

    let _ = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status();
    let _ = child.wait();
    log = fs::read_to_string(&log_path).unwrap_or(log);
    assert!(log.contains("stopped"), "{log}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn watch_exits_when_a_rewind_passes_the_depth_limit() {
    let root = temp_root();
    let db = root.join("data").join("wallet.db");
    let store = Store::open(&db).unwrap();
    let mut parent = [0u8; 32];
    for number in 1..=4 {
        let hash = hash_byte(number);
        store
            .commit_block(&BlockCommit {
                number,
                hash,
                parent_hash: parent,
                tx_hashes: vec![],
                credits: vec![],
                chain_id: 1,
                included: vec![],
            })
            .unwrap();
        parent = hash;
    }
    drop(store);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = read_http(&mut stream);
            let request: serde_json::Value =
                serde_json::from_slice(&body).unwrap_or(serde_json::json!({}));
            let method = request["method"].as_str().unwrap_or("");
            let result = if method == "eth_chainId" {
                serde_json::json!("0x7a69")
            } else if method == "eth_getBlockReceipts" {
                serde_json::json!([])
            } else if method == "eth_getBlockByNumber" {
                serde_json::json!({
                    "number": "0x2",
                    "hash": format!("0x{}", alloy_primitives::hex::encode(hash_byte(9))),
                    "parentHash": format!("0x{}", alloy_primitives::hex::encode(hash_byte(1))),
                    "transactions": [],
                })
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
    let config = root.join("devnet.toml");
    fs::write(
        &config,
        format!(
            r#"
rpc_url = "http://127.0.0.1:{port}"
vault_owner = "0x36e6c79e20091AFB64E337F0738704f7Fe36327f"
vault_address = "0x0535b91b26437c62DD68cc35854c7608Db8BAd83"
token_address = "0xa9941b637514f91162349f666b196B5048c808c0"
external_accounts = [
  "0x21A673d0232eEf4Aa6A73435985df09651504229",
  "0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737",
  "0xF24C59b31340e229f4b8F315Ee5Fa4769873Ba73",
  "0xb139C826fAF2954fF74CF51BC892352666C778D8",
  "0xFE6e71F2EA19DC2382e3774FfAB512a11599a1F1",
]
gas_station = "0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3"
database_path = "{}"
max_rewind_depth = 2
"#,
            db.display()
        ),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_wallet"))
        .args(["watch", "--config", config.to_str().unwrap()])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut exited = None;
    for _ in 0..50 {
        if let Some(status) = child.try_wait().unwrap() {
            exited = Some(status);
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if exited.is_none() {
        let _ = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status();
        let _ = child.wait();
    }
    let status = exited.expect("watch kept retrying a fatal rewind");
    assert!(!status.success());
    let store = Store::open(&db).unwrap();
    assert_eq!(store.tip().unwrap().unwrap().number, 4);
    drop(store);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_failed_withdraw_is_logged_and_the_process_stays_up() {
    let (root, db, tx_hash) = seed_withdraw(false, "2");
    let port = rpc_for(&tx_hash, "0x0");
    let config = write_watch_config(&root, &db, port, 64);
    let mut child = Command::new(env!("CARGO_BIN_EXE_wallet"))
        .args(["watch", "--config", config.to_str().unwrap()])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let log_path = root.join("data").join("relayer.log");
    let mut log = String::new();
    for _ in 0..50 {
        if log_path.exists() {
            log = fs::read_to_string(&log_path).unwrap_or_default();
        }
        if log.contains("withdraw failed_cancel") {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(child.try_wait().unwrap().is_none(), "{log}");
    assert!(
        log.contains(&format!("0x{}", alloy_primitives::hex::encode(tx_hash))),
        "{log}"
    );
    assert!(log.contains("user 0"));
    assert!(log.contains("amount 2"));
    assert!(!log.contains("aa31172c25679c8969a8959257ab1ba3f03f847ffe664ddde5c8e07f24b9f488"));
    let store = Store::open(&db).unwrap();
    assert_eq!(store.withdrawals().unwrap()[0].status, "failed_cancel");
    drop(store);
    let _ = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status();
    let _ = child.wait();
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_short_withdraw_reserve_is_logged_and_the_scan_exits() {
    let (root, db, tx_hash) = seed_withdraw(true, "0");
    let port = rpc_for(&tx_hash, "0x1");
    let config = write_watch_config(&root, &db, port, 64);
    let mut child = Command::new(env!("CARGO_BIN_EXE_wallet"))
        .args(["watch", "--config", config.to_str().unwrap()])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut exited = None;
    for _ in 0..50 {
        if let Some(status) = child.try_wait().unwrap() {
            exited = Some(status);
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let status = exited.unwrap_or_else(|| {
        let log = fs::read_to_string(root.join("data").join("relayer.log")).unwrap_or_default();
        panic!("short reserve should stop the scan\n{log}");
    });
    assert!(!status.success());
    let log = fs::read_to_string(root.join("data").join("relayer.log")).unwrap_or_default();
    assert!(log.contains("withdraw reserve short"));
    assert!(log.contains(&format!("0x{}", alloy_primitives::hex::encode(tx_hash))));
    assert!(log.contains("user 0"));
    assert!(log.contains("amount 2"));
    let store = Store::open(&db).unwrap();
    assert_eq!(store.withdrawals().unwrap()[0].status, "pending_withdraw");
    assert_eq!(store.pending_withdraw("0", "eth").unwrap(), "0");
    drop(store);
    let _ = fs::remove_dir_all(root);
}

fn seed_withdraw(succeeded: bool, reserved: &str) -> (PathBuf, PathBuf, [u8; 32]) {
    let root = temp_root();
    let db = root.join("data").join("wallet.db");
    let store = Store::open(&db).unwrap();
    store.set_balance("0", "eth", "2").unwrap();
    let id = store.request_withdraw("0", "eth", "2", "0xabc").unwrap();
    let tx_hash = hash_byte(8);
    store.bind_withdraw_tx(id, tx_hash).unwrap();
    let block = hash_byte(1);
    store
        .commit_block(&BlockCommit {
            number: 1,
            hash: block,
            parent_hash: [0; 32],
            chain_id: 31337,
            tx_hashes: vec![tx_hash],
            included: vec![IncludedTx {
                hash: tx_hash,
                succeeded,
            }],
            credits: vec![],
        })
        .unwrap();
    drop(store);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE balances SET pending_withdraw = ?1",
            rusqlite::params![reserved],
        )
        .unwrap();
    (root, db, tx_hash)
}

fn rpc_for(tx_hash: &[u8; 32], status: &str) -> u16 {
    let tx_hash = *tx_hash;
    let status = status.to_string();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let block = hash_byte(1);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = read_http(&mut stream);
            let request: serde_json::Value =
                serde_json::from_slice(&body).unwrap_or(serde_json::json!({}));
            let method = request["method"].as_str().unwrap_or("");
            let block_json = serde_json::json!({
                "number": "0x1",
                "hash": format!("0x{}", alloy_primitives::hex::encode(block)),
                "parentHash": format!("0x{}", alloy_primitives::hex::encode([0u8; 32])),
                "transactions": [],
            });
            let result = if method == "eth_chainId" {
                serde_json::json!("0x7a69")
            } else if method == "eth_getTransactionReceipt" {
                serde_json::json!({
                    "status": status,
                    "blockHash": format!("0x{}", alloy_primitives::hex::encode(block)),
                    "blockNumber": "0x1",
                    "transactionHash": format!("0x{}", alloy_primitives::hex::encode(tx_hash)),
                })
            } else if method == "eth_getBlockByNumber" {
                block_json
            } else if method == "eth_getBlockReceipts" {
                serde_json::json!([])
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
    port
}

fn write_watch_config(root: &Path, db: &Path, port: u16, depth: u64) -> PathBuf {
    let path = root.join("devnet.toml");
    fs::write(
        &path,
        format!(
            r#"
rpc_url = "http://127.0.0.1:{port}"
vault_owner = "0x36e6c79e20091AFB64E337F0738704f7Fe36327f"
vault_address = "0x0535b91b26437c62DD68cc35854c7608Db8BAd83"
token_address = "0xa9941b637514f91162349f666b196B5048c808c0"
external_accounts = [
  "0x21A673d0232eEf4Aa6A73435985df09651504229",
  "0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737",
  "0xF24C59b31340e229f4b8F315Ee5Fa4769873Ba73",
  "0xb139C826fAF2954fF74CF51BC892352666C778D8",
  "0xFE6e71F2EA19DC2382e3774FfAB512a11599a1F1",
]
gas_station = "0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3"
database_path = "{}"
max_rewind_depth = {depth}
"#,
            db.display()
        ),
    )
    .unwrap();
    path
}

fn hash_byte(number: u64) -> [u8; 32] {
    let mut hash = [0u8; 32];
    hash[31] = number as u8;
    hash
}

fn read_http(stream: &mut std::net::TcpStream) -> Vec<u8> {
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
                let n = match stream.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&tmp[..n]);
            }
            return buf[start..start + len].to_vec();
        }
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return Vec::new(),
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
}
