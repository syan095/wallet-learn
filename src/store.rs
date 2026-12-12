use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("create database directory: {0}")]
    Directory(std::io::Error),
    #[error("balance is not an integer string of the smallest unit")]
    Amount,
    #[error("block number does not fit the ledger")]
    BlockNumber,
    #[error("stored hash is not 32 bytes")]
    Hash,
    #[error("database file is missing: {0}")]
    Missing(std::path::PathBuf),
}

pub struct Tip {
    pub number: u64,
    pub hash: [u8; 32],
}

pub struct Store {
    conn: Mutex<Connection>,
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
        conn.busy_timeout(Duration::from_secs(2))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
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
            CREATE TABLE IF NOT EXISTS scanned_txs (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                tx_hash BLOB NOT NULL
            );
            ",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_readonly(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if !path.exists() {
            return Err(StoreError::Missing(path.to_path_buf()));
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn set_balance(&self, user_id: &str, asset: &str, amount: &str) -> Result<(), StoreError> {
        validate_amount(amount)?;
        self.lock().execute(
            "INSERT INTO balances (user_id, asset, amount) VALUES (?1, ?2, ?3)
             ON CONFLICT (user_id, asset) DO UPDATE SET amount = excluded.amount",
            params![user_id, asset, amount],
        )?;
        Ok(())
    }

    pub fn balance(&self, user_id: &str, asset: &str) -> Result<String, StoreError> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT amount FROM balances WHERE user_id = ?1 AND asset = ?2")?;
        let mut rows = stmt.query(params![user_id, asset])?;
        if let Some(row) = rows.next()? {
            Ok(row.get(0)?)
        } else {
            Ok("0".to_string())
        }
    }

    pub fn business_rows_except_balances(&self) -> Result<u64, StoreError> {
        let conn = self.lock();
        let mut total = 0u64;
        for table in [
            "users",
            "deposits",
            "blocks",
            "chain_cursor",
            "account_nonce",
        ] {
            let count: i64 =
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })?;
            total += u64::try_from(count).expect("count fits");
        }
        Ok(total)
    }

    pub fn apply_block(
        &self,
        number: u64,
        block_hash: &[u8; 32],
        tx_hashes: &[[u8; 32]],
    ) -> Result<(), StoreError> {
        let number = i64::try_from(number).map_err(|_| StoreError::BlockNumber)?;
        let conn = self.lock();
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO chain_cursor (id, block_number, block_hash) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
                block_number = excluded.block_number,
                block_hash = excluded.block_hash",
            params![number, block_hash.as_slice()],
        )?;
        for hash in tx_hashes {
            tx.execute(
                "INSERT INTO scanned_txs (tx_hash) VALUES (?1)",
                params![hash.as_slice()],
            )?;
        }
        tx.execute(
            "DELETE FROM scanned_txs WHERE seq NOT IN (
                SELECT seq FROM scanned_txs ORDER BY seq DESC LIMIT 20
            )",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn tip(&self) -> Result<Option<Tip>, StoreError> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT block_number, block_hash FROM chain_cursor WHERE id = 1")?;
        let mut rows = stmt.query([])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let number: i64 = row.get(0)?;
        let hash: Vec<u8> = row.get(1)?;
        Ok(Some(Tip {
            number: u64::try_from(number).map_err(|_| StoreError::BlockNumber)?,
            hash: hash_bytes(&hash)?,
        }))
    }

    pub fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, StoreError> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT tx_hash FROM scanned_txs ORDER BY seq DESC LIMIT 20")?;
        let mut rows = stmt.query([])?;
        let mut hashes = Vec::new();
        while let Some(row) = rows.next()? {
            let hash: Vec<u8> = row.get(0)?;
            hashes.push(hash_bytes(&hash)?);
        }
        Ok(hashes)
    }

    pub fn registered_users(&self) -> Result<Vec<RegisteredUser>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, deposit_address, derivation_index
             FROM users ORDER BY derivation_index ASC LIMIT 20",
        )?;
        let mut rows = stmt.query([])?;
        let mut users = Vec::new();
        while let Some(row) = rows.next()? {
            users.push(RegisteredUser {
                id: row.get(0)?,
                deposit_address: row.get(1)?,
                derivation_index: row.get(2)?,
            });
        }
        Ok(users)
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|err| err.into_inner())
    }
}

pub struct RegisteredUser {
    pub id: String,
    pub deposit_address: String,
    pub derivation_index: i64,
}

fn hash_bytes(bytes: &[u8]) -> Result<[u8; 32], StoreError> {
    bytes.try_into().map_err(|_| StoreError::Hash)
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
