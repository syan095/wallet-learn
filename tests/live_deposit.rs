use std::{
    env, fs,
    net::TcpListener,
    path::PathBuf,
    process::{self, Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use alloy_primitives::{Address, hex::decode};
use serde_json::{Value, from_slice};

use wallet_learn::store::Store;

fn temp_root() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!("wallet-live-{}-{nanos}", process::id()));
    fs::create_dir_all(root.join("data")).unwrap();
    root
}

fn foundry(bin: &str) -> Command {
    let mut command = Command::new(format!("{}/.foundry/bin/{bin}", env::var("HOME").unwrap()));
    command.env(
        "PATH",
        format!(
            "{}/.foundry/bin:{}",
            env::var("HOME").unwrap(),
            env::var("PATH").unwrap_or_default()
        ),
    );
    command
}

#[test]
fn register_watch_and_an_ether_transfer_credits_the_ledger() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let root = temp_root();
    let mut anvil = foundry("anvil")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--block-time",
            "1",
            "--init",
            "genesis.json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let rpc = format!("http://127.0.0.1:{port}");
    let mut ready = false;
    for _ in 0..50 {
        let up = Command::new("curl")
            .args([
                "--max-time",
                "1",
                "-sf",
                "-X",
                "POST",
                "-H",
                "content-type: application/json",
                "--data",
                r#"{"jsonrpc":"2.0","id":1,"method":"eth_blockNumber","params":[]}"#,
                &rpc,
            ])
            .output();
        if up.map(|output| output.status.success()).unwrap_or(false) {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(ready, "anvil did not start");

    let db = root.join("data").join("wallet.db");
    let config = root.join("devnet.toml");
    fs::write(
        &config,
        format!(
            r#"
rpc_url = "{rpc}"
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

    let registered = Command::new(env!("CARGO_BIN_EXE_wallet"))
        .args(["register", "--config", config.to_str().unwrap()])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        registered.status.success(),
        "{}",
        String::from_utf8_lossy(&registered.stderr)
    );
    let line = String::from_utf8(registered.stdout).unwrap();
    let deposit = line.split_whitespace().nth(1).unwrap().to_string();

    let mut watch = Command::new(env!("CARGO_BIN_EXE_wallet"))
        .args(["watch", "--config", config.to_str().unwrap()])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(500));

    let sent = foundry("cast")
        .args([
            "send",
            "--private-key",
            "0x8c0b40c5747191c0f8247b1705621255137bbce869deaad53930d0060e18561e",
            "--value",
            "5wei",
            &deposit,
            "--rpc-url",
            &rpc,
            "--async",
        ])
        .output()
        .unwrap();
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let tx_hash = String::from_utf8(sent.stdout).unwrap();
    let tx_hash = tx_hash.trim();

    let wanted = decode(tx_hash.trim_start_matches("0x")).unwrap();
    let wanted: [u8; 32] = wanted.try_into().unwrap();
    let mut credited = false;
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(200));
        let store = Store::open(&db).unwrap();
        if store.pending("0", "eth").unwrap() == "5" {
            let head = Command::new("curl")
                .args([
                    "--max-time",
                    "1",
                    "-sf",
                    "-X",
                    "POST",
                    "-H",
                    "content-type: application/json",
                    "--data",
                    r#"{"jsonrpc":"2.0","id":1,"method":"eth_blockNumber","params":[]}"#,
                    &rpc,
                ])
                .output()
                .unwrap();
            let body: Value = from_slice(&head.stdout).unwrap();
            let head_hex = body["result"].as_str().unwrap().trim_start_matches("0x");
            let head_number = u64::from_str_radix(head_hex, 16).unwrap();
            let tip = store.tip().unwrap().unwrap().number;
            let window = store.scanned_txs().unwrap();
            assert!(
                tip + 2 >= head_number,
                "tip {tip} head {head_number} tx {tx_hash}"
            );
            assert!(
                window.contains(&wanted),
                "tx {tx_hash} missing from {window:?}"
            );
            let users = store.registered_users().unwrap();
            assert_eq!(users.len(), 1);
            let got: Address = users[0].deposit_address.parse().unwrap();
            let expected: Address = deposit.parse().unwrap();
            assert_eq!(got, expected);
            for account in [
                "0x36e6c79e20091AFB64E337F0738704f7Fe36327f",
                "0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3",
                "0x21A673d0232eEf4Aa6A73435985df09651504229",
                "0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737",
                "0xF24C59b31340e229f4b8F315Ee5Fa4769873Ba73",
                "0xb139C826fAF2954fF74CF51BC892352666C778D8",
                "0xFE6e71F2EA19DC2382e3774FfAB512a11599a1F1",
            ] {
                assert_ne!(users[0].deposit_address, account);
            }
            credited = true;
            break;
        }
        drop(store);
        thread::sleep(Duration::from_millis(250));
    }

    let _ = Command::new("kill")
        .args(["-INT", &watch.id().to_string()])
        .status();
    let _ = watch.wait();
    let _ = anvil.kill();
    let _ = anvil.wait();
    let log = fs::read_to_string(root.join("data").join("relayer.log")).unwrap_or_default();
    let _ = fs::remove_dir_all(&root);
    assert!(credited, "ledger did not catch the transfer\n{log}");
    assert!(log.contains("imported block"), "{log}");
    assert!(log.contains("credited"), "{log}");
    assert!(
        log.contains("amount=5") || log.contains("amount=\"5\""),
        "{log}"
    );
    assert!(!log.contains("8c0b40c5747191c0f8247b1705621255137bbce869deaad53930d0060e18561e"));
}
