use std::fs;
use std::process::Command;

fn write_config(owner: &str, db: &std::path::Path) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "wallet-cli-{}-{}.toml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::write(
        &path,
        format!(
            r#"
rpc_url = "http://127.0.0.1:8545"
vault_owner = "{owner}"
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
"#,
            db.display()
        ),
    )
    .unwrap();
    path
}

fn wallet() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wallet"))
}

#[test]
fn status_matches_owner_and_rejects_a_different_one() {
    let db = std::env::temp_dir().join(format!("wallet-cli-{}.db", std::process::id()));
    let ok = write_config("0x36e6c79e20091AFB64E337F0738704f7Fe36327f", &db);
    let good = wallet()
        .args(["status", "--config", ok.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        good.status.success(),
        "{}",
        String::from_utf8_lossy(&good.stderr)
    );
    let text = String::from_utf8(good.stdout).unwrap();
    assert!(text.contains("signer: 0x36e6c79e20091AFB64E337F0738704f7Fe36327f"));
    assert!(text.contains("vault_owner: 0x36e6c79e20091AFB64E337F0738704f7Fe36327f"));

    let bad = write_config("0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3", &db);
    let mismatch = wallet()
        .args(["status", "--config", bad.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
}

#[test]
fn balance_survives_a_new_process() {
    let db = std::env::temp_dir().join(format!(
        "wallet-cli-balance-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config = write_config("0x36e6c79e20091AFB64E337F0738704f7Fe36327f", &db);
    let set = wallet()
        .args([
            "balance",
            "set",
            "--config",
            config.to_str().unwrap(),
            "0x21A673d0232eEf4Aa6A73435985df09651504229",
            "eth",
            "1000",
        ])
        .output()
        .unwrap();
    assert!(
        set.status.success(),
        "{}",
        String::from_utf8_lossy(&set.stderr)
    );

    let get = wallet()
        .args([
            "balance",
            "get",
            "--config",
            config.to_str().unwrap(),
            "0x21A673d0232eEf4Aa6A73435985df09651504229",
            "eth",
        ])
        .output()
        .unwrap();
    assert!(
        get.status.success(),
        "{}",
        String::from_utf8_lossy(&get.stderr)
    );
    assert_eq!(String::from_utf8(get.stdout).unwrap().trim(), "1000");
    let _ = fs::remove_file(db);
    let _ = fs::remove_file(config);
}

#[test]
fn balance_rejects_a_name() {
    let db = std::env::temp_dir().join(format!("wallet-cli-name-{}.db", std::process::id()));
    let config = write_config("0x36e6c79e20091AFB64E337F0738704f7Fe36327f", &db);
    let get = wallet()
        .args([
            "balance",
            "get",
            "--config",
            config.to_str().unwrap(),
            "alice",
            "eth",
        ])
        .output()
        .unwrap();
    assert!(!get.status.success());
    let err = String::from_utf8(get.stderr).unwrap();
    assert!(err.contains("只接受以太坊地址"));
    let _ = fs::remove_file(config);
}
