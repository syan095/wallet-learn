use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use wallet_learn::{ledger::BlockCommit, store::Store};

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
