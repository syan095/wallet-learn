use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use wallet_learn::{ledger::BlockCommit, store::Store};

fn write_config(db: &Path) -> PathBuf {
    let path = env::temp_dir().join(format!(
        "wallet-ui-cmd-{}-{}.toml",
        process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::write(
        &path,
        format!(
            r#"
rpc_url = "http://127.0.0.1:1"
vault_owner = "0x0000000000000000000000000000000000000001"
vault_address = "0x1111111111111111111111111111111111111111"
token_address = "0x2222222222222222222222222222222222222222"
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
fn ui_command_prints_the_loopback_url_and_serves_the_page() {
    let db = env::temp_dir().join(format!("wallet-ui-cmd-{}.db", process::id()));
    let config = write_config(&db);
    let mut block_hash = [0u8; 32];
    block_hash[31] = 3;
    let store = Store::open(&db).unwrap();
    store
        .commit_block(&BlockCommit {
            number: 3,
            hash: block_hash,
            parent_hash: [0; 32],
            tx_hashes: vec![],
            credits: vec![],
            chain_id: 1,
            included: vec![],
        })
        .unwrap();
    let scanned = store.scanned_txs().unwrap();
    drop(store);
    assert!(
        Store::open_readonly(&db)
            .unwrap()
            .commit_block(&BlockCommit {
                number: 4,
                hash: block_hash,
                parent_hash: [0; 32],
                tx_hashes: vec![],
                credits: vec![],
                chain_id: 1,
                included: vec![],
            })
            .is_err()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_wallet"))
        .args(["ui", "--config", config.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let url = line.trim();
    assert_eq!(url, "http://127.0.0.1:4173/");

    let mut stream = TcpStream::connect("127.0.0.1:4173").unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    write!(
        stream,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut page = String::new();
    let _ = stream.read_to_string(&mut page);
    assert!(page.contains("Ledger balance"));
    assert!(page.contains("Anvil Chain"));
    thread::sleep(Duration::from_millis(300));
    let store = Store::open(&db).unwrap();
    let tip = store.tip().unwrap().unwrap();
    assert_eq!(tip.number, 3);
    assert_eq!(tip.hash, block_hash);
    assert_eq!(store.scanned_txs().unwrap(), scanned);

    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_file(config);
    let _ = fs::remove_file(db);
}
