use std::{env, fs, process};

use wallet_learn::config::{Config, ConfigError};

#[test]
fn example_config_loads() {
    let config = Config::load("config/devnet.toml.example").unwrap();
    assert_eq!(config.external_accounts.len(), 5);
    assert!(config.rpc_url.starts_with("http"));
    assert!(!config.database_path.as_os_str().is_empty());
    assert_eq!(config.max_rewind_depth, 64);
    assert_eq!(
        Config::load("config/devnet.toml").unwrap().max_rewind_depth,
        64
    );
}

#[test]
fn rewind_depth_is_read_from_the_config_file() {
    let dir = env::temp_dir().join(format!("wallet-config-depth-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let set = dir.join("set.toml");
    fs::write(&set, sample(2)).unwrap();
    assert_eq!(Config::load(&set).unwrap().max_rewind_depth, 2);
    let _ = fs::remove_dir_all(dir);
}

fn sample(depth: u64) -> String {
    format!(
        r#"
rpc_url = "http://127.0.0.1:8545"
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
database_path = "data/wallet.db"
max_rewind_depth = {depth}
"#,
        depth = depth
    )
}

#[test]
fn private_key_field_is_rejected() {
    let dir = env::temp_dir().join(format!("wallet-config-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("secret.toml");
    fs::write(
        &path,
        r#"
rpc_url = "http://127.0.0.1:8545"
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
database_path = "data/wallet.db"
private_key = "0x1111111111111111111111111111111111111111111111111111111111111111"
"#,
    )
    .unwrap();
    assert!(matches!(Config::load(&path), Err(ConfigError::SecretField)));
    let _ = fs::remove_file(path);
}
