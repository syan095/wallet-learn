use std::{
    env,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process,
    sync::Arc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use alloy_primitives::Address;
use rusqlite::{Connection, params};
use serde_json::{Value, from_slice, from_str, json};

use wallet_learn::{ledger::BlockCommit, rpc::format_hash, status, store::Store};

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-ui-{}-{nanos}.db", process::id()))
}

fn hash(byte: u8) -> [u8; 32] {
    let mut hash = [0u8; 32];
    hash[31] = byte;
    hash
}

fn commit(store: &Store, number: u64, hash: [u8; 32], txs: &[[u8; 32]]) {
    store
        .commit_block(&BlockCommit {
            number,
            hash,
            parent_hash: [0; 32],
            tx_hashes: txs.to_vec(),
            credits: vec![],
            chain_id: 1,
            included: vec![],
        })
        .unwrap();
}

fn insert_user(path: &Path, id: &str, address: &str, index: i64) {
    let conn = Connection::open(path).unwrap();
    conn.execute(
        "INSERT INTO users (id, deposit_address, derivation_index) VALUES (?1, ?2, ?3)",
        params![id, address, index],
    )
    .unwrap();
}

fn address(index: i64) -> String {
    format!("0x{index:040x}")
}

fn page(store: Store, rpc: String, token: String) -> status::Page {
    status::Page {
        store: Arc::new(store),
        rpc_url: rpc,
        token_asset: token,
        accounts: Vec::new(),
        wallet_url: "http://127.0.0.1:1".into(),
    }
}

fn http_get(addr: SocketAddr, path: &str) -> String {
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

fn read_body(stream: &mut TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    loop {
        let end = buf.windows(4).position(|window| window == b"\r\n\r\n");
        if let Some(end) = end {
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

fn spawn_rpc(handler: impl Fn(Value) -> Value + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = read_body(&mut stream);
            if body.is_empty() {
                continue;
            }
            let request: Value = from_slice(&body).unwrap();
            let result = handler(request.clone());
            let response = json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "result": result,
            });
            let bytes = response.to_string();
            let raw = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}",
                bytes.len()
            );
            let _ = stream.write_all(raw.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn block_json(number: u64, hash: [u8; 32], txs: &[[u8; 32]]) -> Value {
    json!({
        "number": format!("0x{number:x}"),
        "hash": format_hash(&hash),
        "parentHash": format_hash(&[0; 32]),
        "transactions": txs.iter().map(|tx| json!({"hash": format_hash(tx)})).collect::<Vec<_>>(),
    })
}

#[test]
fn registered_users_and_relayer_come_from_the_ledger() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    for index in 0i64..=20 {
        insert_user(&path, &index.to_string(), &address(index), index);
    }
    let token: Address = "0x000000000000000000000000000000000000abcd"
        .parse()
        .unwrap();
    let checksum = token.to_string();
    assert_ne!(checksum, checksum.to_ascii_lowercase());
    store
        .set_balance("0", "eth", "1500000000000000000")
        .unwrap();
    store.set_balance("1", "eth", "1").unwrap();
    store
        .set_balance("0", &checksum.to_ascii_lowercase(), "1")
        .unwrap();
    store.set_balance("0", &checksum, "0").unwrap();
    store.set_balance("outsider", "eth", "999").unwrap();

    let rpc = "http://127.0.0.1:1";
    let addr = status::spawn("127.0.0.1:0", page(store, rpc.into(), checksum)).unwrap();
    let body: Value = from_str(&http_get(addr, "/api/status")).unwrap();

    let users = body["users"].as_array().unwrap();
    assert_eq!(users.len(), 20);
    assert_eq!(users[0]["deposit_address"], address(0));
    assert_eq!(users[0]["eth"], "1500000000000000000");
    assert_eq!(users[0]["test"], "0");
    assert_eq!(users[1]["deposit_address"], address(1));
    assert_eq!(users[1]["eth"], "1");
    assert_eq!(users[1]["test"], "0");
    assert!(!body.to_string().contains(&address(20)));
    assert!(!body.to_string().contains("outsider"));
    assert_eq!(body["relayer"]["scanning"], false);
    assert!(body["relayer"]["block_number"].is_null());
    assert!(body["relayer"]["block_hash"].is_null());
    assert_eq!(body["relayer"]["transactions"].as_array().unwrap().len(), 0);

    let page = http_get(addr, "/");
    assert!(page.contains("Ledger balance"));
    assert!(page.contains("Anvil Chain"));
    assert!(page.contains("setInterval(pull, 1000)"));
    assert!(page.contains("尚未扫块"));
    assert!(page.contains("id=\"anvil-error\""));
    assert!(page.contains("id=\"user-rows\""));
    assert!(page.contains("function formatUnits"));
    assert!(!page.contains("0x8c0b40c5747191c0f8247b1705621255137bbce869deaad53930d0060e18561e"));
    assert_ne!(
        page.find("id=\"anvil-error\""),
        page.find("id=\"user-rows\"")
    );
}

#[test]
fn relayer_lists_newest_hash_first() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let a = hash(1);
    let b = hash(2);
    commit(&store, 12, hash(12), &[a, b]);
    let addr = status::spawn(
        "127.0.0.1:0",
        page(store, "http://127.0.0.1:1".into(), "0x0".into()),
    )
    .unwrap();
    let body: Value = from_str(&http_get(addr, "/api/status")).unwrap();
    assert_eq!(body["relayer"]["scanning"], true);
    assert_eq!(body["relayer"]["block_number"], 12);
    assert_eq!(body["relayer"]["block_hash"], format_hash(&hash(12)));
    assert_eq!(
        body["relayer"]["transactions"],
        json!([format_hash(&b), format_hash(&a)])
    );
}

#[test]
fn anvil_panel_walks_blocks_and_stays_apart_from_the_ledger() {
    let t0 = hash(1);
    let t1 = hash(2);
    let t2 = hash(3);
    let rpc = spawn_rpc(move |request| {
        let tag = request["params"][0].as_str().unwrap();
        match tag {
            "latest" | "0x2" => block_json(2, hash(202), &[t2]),
            "0x1" => block_json(1, hash(201), &[]),
            "0x0" => block_json(0, hash(200), &[t0, t1]),
            _ => Value::Null,
        }
    });
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let addr = status::spawn("127.0.0.1:0", page(store, rpc, "0x0".into())).unwrap();
    let body: Value = from_str(&http_get(addr, "/api/status")).unwrap();
    assert_eq!(body["anvil"]["ok"], true);
    assert_eq!(body["anvil"]["block_number"], 2);
    assert_eq!(body["anvil"]["block_hash"], format_hash(&hash(202)));
    assert_eq!(
        body["anvil"]["transactions"],
        json!([format_hash(&t2), format_hash(&t1), format_hash(&t0)])
    );

    let only = hash(9);
    let rpc = spawn_rpc(move |request| {
        let tag = request["params"][0].as_str().unwrap();
        if tag == "latest" || tag == "0x0" {
            block_json(0, hash(50), &[only])
        } else {
            Value::Null
        }
    });
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let addr = status::spawn("127.0.0.1:0", page(store, rpc, "0x0".into())).unwrap();
    let body: Value = from_str(&http_get(addr, "/api/status")).unwrap();
    assert_eq!(body["anvil"]["transactions"], json!([format_hash(&only)]));
}

#[test]
fn ledger_side_survives_rpc_failure_and_a_lagging_tip() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    insert_user(&path, "0", &address(0), 0);
    store.set_balance("0", "eth", "2").unwrap();
    commit(&store, 4, hash(4), &[hash(8)]);
    let before = store.balance("0", "eth").unwrap();
    let tip = store.tip().unwrap().unwrap().number;
    let scanned = store.scanned_txs().unwrap();

    let addr = status::spawn(
        "127.0.0.1:0",
        page(
            store,
            "http://127.0.0.1:1".into(),
            "0x0000000000000000000000000000000000000001".into(),
        ),
    )
    .unwrap();
    let first: Value = from_str(&http_get(addr, "/api/status")).unwrap();
    let second: Value = from_str(&http_get(addr, "/api/status")).unwrap();
    assert_eq!(first, second);
    assert_eq!(first["anvil"]["ok"], false);
    assert!(first["anvil"].get("block_number").is_none());
    assert_eq!(first["users"][0]["deposit_address"], address(0));
    assert_eq!(first["relayer"]["block_number"], 4);
    assert_eq!(first["relayer"]["block_hash"], format_hash(&hash(4)));

    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.balance("0", "eth").unwrap(), before);
    assert_eq!(reopened.tip().unwrap().unwrap().number, tip);
    assert_eq!(reopened.scanned_txs().unwrap(), scanned);

    let txs: Vec<[u8; 32]> = (1..=20).map(hash).collect();
    let rpc = spawn_rpc(move |_| block_json(9, hash(9), &txs));
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    insert_user(&path, "0", &address(0), 0);
    commit(&store, 4, hash(4), &[]);
    let addr = status::spawn("127.0.0.1:0", page(store, rpc, "0x0".into())).unwrap();
    let body: Value = from_str(&http_get(addr, "/api/status")).unwrap();
    assert_eq!(body["relayer"]["block_number"], 4);
    assert_eq!(body["anvil"]["block_number"], 9);
    assert_eq!(body["users"][0]["deposit_address"], address(0));
}
