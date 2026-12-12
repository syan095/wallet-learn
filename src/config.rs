use std::fs;
use std::path::{Path, PathBuf};

use alloy_primitives::Address;
use serde::Deserialize;
use thiserror::Error;
use toml::Value;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Config {
    pub rpc_url: String,
    pub vault_owner: Address,
    pub vault_address: Address,
    pub token_address: Address,
    pub external_accounts: Vec<Address>,
    pub gas_station: Address,
    pub database_path: PathBuf,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("read config {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("config file is missing: {path}. Run scripts/devnet.sh first")]
    Missing { path: PathBuf },
    #[error("parse config: {0}")]
    Parse(String),
    #[error("config must not contain a private key or mnemonic")]
    SecretField,
    #[error("expected 5 external accounts, found {0}")]
    ExternalAccountCount(usize),
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(ConfigError::Missing {
                    path: path.to_path_buf(),
                });
            }
            Err(source) => {
                return Err(ConfigError::Read {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let value: Value =
            toml::from_str(&text).map_err(|err: toml::de::Error| ConfigError::Parse(err.to_string()))?;
        if contains_secret(&value) {
            return Err(ConfigError::SecretField);
        }
        let config: Config = value
            .try_into()
            .map_err(|err: toml::de::Error| ConfigError::Parse(err.to_string()))?;
        if config.external_accounts.len() != 5 {
            return Err(ConfigError::ExternalAccountCount(
                config.external_accounts.len(),
            ));
        }
        Ok(config)
    }
}

fn contains_secret(value: &Value) -> bool {
    match value {
        Value::Table(table) => table.iter().any(|(key, child)| {
            is_secret_key(key) || contains_secret(child)
        }),
        Value::Array(items) => items.iter().any(contains_secret),
        Value::String(_) | Value::Integer(_) | Value::Float(_) | Value::Boolean(_) | Value::Datetime(_) => {
            false
        }
    }
}

fn is_secret_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "private_key" | "privatekey" | "mnemonic" | "seed" | "secret"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_loads() {
        let config = Config::load("config/devnet.toml.example").unwrap();
        assert_eq!(config.external_accounts.len(), 5);
        assert!(config.rpc_url.starts_with("http"));
        assert!(!config.database_path.as_os_str().is_empty());
    }

    #[test]
    fn private_key_field_is_rejected() {
        let dir = std::env::temp_dir().join(format!("wallet-config-{}", std::process::id()));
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
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::SecretField)
        ));
    }
}
