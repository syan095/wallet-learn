use std::path::Path;

use rusqlite::{params, Connection};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("create database directory: {0}")]
    Directory(std::io::Error),
    #[error("balance is not an integer string of the smallest unit")]
    Amount,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(StoreError::Directory)?;
            }
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS balances (
                user_id TEXT NOT NULL,
                asset TEXT NOT NULL,
                amount TEXT NOT NULL,
                PRIMARY KEY (user_id, asset)
            );
            CREATE TABLE IF NOT EXISTS users (
                id TEXT PRIMARY KEY,
                deposit_address TEXT NOT NULL,
                derivation_index INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS deposits (
                deposit_id BLOB PRIMARY KEY,
                chain_id INTEGER NOT NULL,
                block_hash BLOB NOT NULL,
                tx_hash BLOB NOT NULL,
                log_index INTEGER NOT NULL,
                user_id TEXT NOT NULL,
                asset TEXT NOT NULL,
                amount TEXT NOT NULL,
                block_number INTEGER NOT NULL,
                UNIQUE (chain_id, block_hash, tx_hash, log_index)
            );
            CREATE TABLE IF NOT EXISTS blocks (
                hash BLOB PRIMARY KEY,
                number INTEGER NOT NULL,
                parent_hash BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS chain_cursor (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                block_number INTEGER NOT NULL,
                block_hash BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS account_nonce (
                address TEXT PRIMARY KEY,
                next_nonce INTEGER NOT NULL
            );
            ",
        )?;
        Ok(Self { conn })
    }

    pub fn set_balance(&self, user_id: &str, asset: &str, amount: &str) -> Result<(), StoreError> {
        validate_amount(amount)?;
        self.conn.execute(
            "INSERT INTO balances (user_id, asset, amount) VALUES (?1, ?2, ?3)
             ON CONFLICT (user_id, asset) DO UPDATE SET amount = excluded.amount",
            params![user_id, asset, amount],
        )?;
        Ok(())
    }

    pub fn balance(&self, user_id: &str, asset: &str) -> Result<String, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT amount FROM balances WHERE user_id = ?1 AND asset = ?2")?;
        let mut rows = stmt.query(params![user_id, asset])?;
        if let Some(row) = rows.next()? {
            Ok(row.get(0)?)
        } else {
            Ok("0".to_string())
        }
    }

    pub fn business_rows_except_balances(&self) -> Result<u64, StoreError> {
        let mut total = 0u64;
        for table in ["users", "deposits", "blocks", "chain_cursor", "account_nonce"] {
            let count: i64 = self
                .conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))?;
            total += u64::try_from(count).expect("count fits");
        }
        Ok(total)
    }
}

fn validate_amount(amount: &str) -> Result<(), StoreError> {
    if !amount.is_empty() && amount.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err(StoreError::Amount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "wallet-store-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        path
    }

    #[test]
    fn balance_round_trip_default_and_reopen() {
        let path = temp_db();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.balance("alice", "eth").unwrap(), "0");
        store.set_balance("alice", "eth", "1000").unwrap();
        assert_eq!(store.balance("alice", "eth").unwrap(), "1000");
        assert_eq!(store.business_rows_except_balances().unwrap(), 0);
        drop(store);

        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.balance("alice", "eth").unwrap(), "1000");
        assert_eq!(reopened.business_rows_except_balances().unwrap(), 0);
        let _ = std::fs::remove_file(path);
    }
}
