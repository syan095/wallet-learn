use std::{
    fs,
    io::{Error as IoError, ErrorKind},
    path::{Path, PathBuf},
};

use alloy_primitives::Address;
use serde::Deserialize;
use thiserror::Error;
use toml::{Value, de::Error as TomlError, from_str};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Config {
    pub rpc_url: String,
    pub vault_owner: Address,
    pub vault_address: Address,
    pub token_address: Address,
    pub external_accounts: Vec<Address>,
    pub gas_station: Address,
    pub database_path: PathBuf,
    pub max_rewind_depth: u64,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("read config {path}: {source}")]
    Read { path: PathBuf, source: IoError },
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
            Err(err) if err.kind() == ErrorKind::NotFound => {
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
            from_str(&text).map_err(|err: TomlError| ConfigError::Parse(err.to_string()))?;
        if contains_secret(&value) {
            return Err(ConfigError::SecretField);
        }
        let config: Config = value
            .try_into()
            .map_err(|err: TomlError| ConfigError::Parse(err.to_string()))?;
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
        Value::Table(table) => table
            .iter()
            .any(|(key, child)| is_secret_key(key) || contains_secret(child)),
        Value::Array(items) => items.iter().any(contains_secret),
        Value::String(_)
        | Value::Integer(_)
        | Value::Float(_)
        | Value::Boolean(_)
        | Value::Datetime(_) => false,
    }
}

fn is_secret_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "private_key" | "privatekey" | "mnemonic" | "seed" | "secret"
    )
}
