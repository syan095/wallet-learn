use std::{
    fs,
    io::Error as IoError,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use alloy_primitives::{Address, hex::encode};
use rusqlite::{Connection, Error as SqliteError, ErrorCode, OpenFlags, Transaction, params};
use thiserror::Error;

use crate::{
    deposit::deposit_address,
    ledger::{BlockCommit, Credit, Ledger, Tip, add_amount},
};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] SqliteError),
    #[error("create database directory: {0}")]
    Directory(IoError),
    #[error("balance is not an integer string of the smallest unit")]
    Amount,
    #[error("block number does not fit the ledger")]
    BlockNumber,
    #[error("stored hash is not 32 bytes")]
    Hash,
    #[error("database file is missing: {0}")]
    Missing(PathBuf),
    #[error("user is already registered")]
    Conflict,
    #[error("{0}")]
    Deposit(String),
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(StoreError::Directory)?;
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
            CREATE TABLE IF NOT EXISTS deposit_events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                body TEXT NOT NULL
            );
            CREATE UNIQUE INDEX IF NOT EXISTS users_deposit_address ON users(deposit_address);
            CREATE UNIQUE INDEX IF NOT EXISTS users_derivation_index ON users(derivation_index);
            ",
        )?;
        ensure_external_address(&conn)?;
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

    pub fn commit_block(&self, commit: &BlockCommit) -> Result<(), StoreError> {
        let number = i64::try_from(commit.number).map_err(|_| StoreError::BlockNumber)?;
        let conn = self.lock();
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO blocks (hash, number, parent_hash) VALUES (?1, ?2, ?3)
             ON CONFLICT(hash) DO UPDATE SET
                number = excluded.number,
                parent_hash = excluded.parent_hash",
            params![
                commit.hash.as_slice(),
                number,
                commit.parent_hash.as_slice()
            ],
        )?;
        for credit in &commit.credits {
            apply_credit(&tx, credit)?;
        }
        for hash in &commit.tx_hashes {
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
        tx.execute(
            "INSERT INTO chain_cursor (id, block_number, block_hash) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
                block_number = excluded.block_number,
                block_hash = excluded.block_hash",
            params![number, commit.hash.as_slice()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn register(&self) -> Result<RegisteredUser, StoreError> {
        let conn = self.lock();
        let index: i64 = conn.query_row(
            "SELECT COALESCE(MAX(derivation_index), -1) + 1 FROM users",
            [],
            |row| row.get(0),
        )?;
        let index_u32 = u32::try_from(index).map_err(|_| StoreError::BlockNumber)?;
        let address = deposit_address(index_u32).map_err(StoreError::Deposit)?;
        let id = index.to_string();
        let deposit_address = address.to_string();
        conn.execute(
            "INSERT INTO users (id, deposit_address, derivation_index) VALUES (?1, ?2, ?3)",
            params![id, deposit_address, index],
        )
        .map_err(user_insert_error)?;
        Ok(RegisteredUser {
            id,
            deposit_address,
            derivation_index: index,
        })
    }

    pub fn register_external(&self, external: &str) -> Result<RegisteredUser, StoreError> {
        let external: Address = external
            .parse()
            .map_err(|_| StoreError::Deposit(format!("外部地址无效: {external}")))?;
        let external = external.to_string();
        let conn = self.lock();
        let existing: i64 = conn.query_row(
            "SELECT COUNT(*) FROM users WHERE external_address = ?1",
            params![external],
            |row| row.get(0),
        )?;
        if existing != 0 {
            return Err(StoreError::Conflict);
        }
        let index: i64 = conn.query_row(
            "SELECT COALESCE(MAX(derivation_index), -1) + 1 FROM users",
            [],
            |row| row.get(0),
        )?;
        let index_u32 = u32::try_from(index).map_err(|_| StoreError::BlockNumber)?;
        let address = deposit_address(index_u32).map_err(StoreError::Deposit)?;
        let id = index.to_string();
        let deposit_address = address.to_string();
        conn.execute(
            "INSERT INTO users (id, deposit_address, derivation_index, external_address)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, deposit_address, index, external],
        )
        .map_err(user_insert_error)?;
        Ok(RegisteredUser {
            id,
            deposit_address,
            derivation_index: index,
        })
    }

    pub fn user_by_external(&self, external: &str) -> Result<Option<RegisteredUser>, StoreError> {
        let external: Address = external
            .parse()
            .map_err(|_| StoreError::Deposit(format!("外部地址无效: {external}")))?;
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, deposit_address, derivation_index
             FROM users WHERE external_address = ?1",
        )?;
        let mut rows = stmt.query(params![external.to_string()])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(RegisteredUser {
            id: row.get(0)?,
            deposit_address: row.get(1)?,
            derivation_index: row.get(2)?,
        }))
    }

    pub fn append_event(&self, body: &str) -> Result<(), StoreError> {
        let conn = self.lock();
        let tx = conn.unchecked_transaction()?;
        insert_event(&tx, body)?;
        tx.commit()?;
        Ok(())
    }

    pub fn newest_events(&self, limit: u32) -> Result<Vec<(i64, String)>, StoreError> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT seq, body FROM deposit_events ORDER BY seq DESC LIMIT ?1")?;
        let mut rows = stmt.query(params![limit])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            events.push((row.get(0)?, row.get(1)?));
        }
        events.reverse();
        Ok(events)
    }

    pub fn insert_user(&self, id: &str, address: &str, index: i64) -> Result<(), StoreError> {
        self.lock()
            .execute(
                "INSERT INTO users (id, deposit_address, derivation_index) VALUES (?1, ?2, ?3)",
                params![id, address, index],
            )
            .map_err(user_insert_error)?;
        Ok(())
    }

    fn all_users(&self) -> Result<Vec<RegisteredUser>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, deposit_address, derivation_index FROM users ORDER BY derivation_index ASC",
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
            hash: hash.as_slice().try_into().map_err(|_| StoreError::Hash)?,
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
            hashes.push(hash.as_slice().try_into().map_err(|_| StoreError::Hash)?);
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

fn apply_credit(tx: &Transaction<'_>, credit: &Credit) -> Result<(), StoreError> {
    validate_amount(&credit.amount)?;
    let block_number = i64::try_from(credit.block_number).map_err(|_| StoreError::BlockNumber)?;
    let chain_id = i64::try_from(credit.chain_id).map_err(|_| StoreError::BlockNumber)?;
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO deposits (
            deposit_id, chain_id, block_hash, tx_hash, log_index,
            user_id, asset, amount, block_number
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            credit.deposit_id.as_slice(),
            chain_id,
            credit.block_hash.as_slice(),
            credit.tx_hash.as_slice(),
            credit.log_index,
            credit.user_id,
            credit.asset,
            credit.amount,
            block_number,
        ],
    )?;
    if inserted == 0 {
        return Ok(());
    }
    let current = match tx.query_row(
        "SELECT amount FROM balances WHERE user_id = ?1 AND asset = ?2",
        params![credit.user_id, credit.asset],
        |row| row.get::<_, String>(0),
    ) {
        Ok(amount) => amount,
        Err(SqliteError::QueryReturnedNoRows) => "0".to_string(),
        Err(err) => return Err(err.into()),
    };
    let sum = add_amount(&current, &credit.amount).map_err(|_| StoreError::Amount)?;
    tx.execute(
        "INSERT INTO balances (user_id, asset, amount) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id, asset) DO UPDATE SET amount = excluded.amount",
        params![credit.user_id, credit.asset, sum],
    )?;
    if let Some(payer) = credit.payer {
        let user = payer.to_string();
        let token = if credit.asset == "eth" { "ETH" } else { "TEST" };
        let deposit_id = format!("0x{}", encode(credit.deposit_id));
        insert_event(
            tx,
            &format!(
                r#"{{"kind":"seen","user":"{user}","token":"{token}","deposit_id":"{deposit_id}"}}"#
            ),
        )?;
        insert_event(
            tx,
            &format!(
                r#"{{"kind":"succeeded","user":"{user}","token":"{token}","deposit_id":"{deposit_id}","amount":"{}"}}"#,
                credit.amount
            ),
        )?;
        insert_event(
            tx,
            &format!(
                r#"{{"kind":"credited","user":"{user}","token":"{token}","amount":"{}"}}"#,
                credit.amount
            ),
        )?;
    }
    Ok(())
}

fn insert_event(tx: &Transaction<'_>, body: &str) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO deposit_events (body) VALUES (?1)",
        params![body],
    )?;
    tx.execute(
        "DELETE FROM deposit_events WHERE seq NOT IN (
            SELECT seq FROM deposit_events ORDER BY seq DESC LIMIT 100
        )",
        [],
    )?;
    Ok(())
}

fn ensure_external_address(conn: &Connection) -> Result<(), StoreError> {
    let mut stmt = conn.prepare("PRAGMA table_info(users)")?;
    let mut rows = stmt.query([])?;
    let mut found = false;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == "external_address" {
            found = true;
        }
    }
    if !found {
        conn.execute("ALTER TABLE users ADD COLUMN external_address TEXT", [])?;
    }
    conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS users_external_address
         ON users(external_address) WHERE external_address IS NOT NULL",
        [],
    )?;
    Ok(())
}

fn user_insert_error(err: SqliteError) -> StoreError {
    match err {
        SqliteError::SqliteFailure(code, _) if code.code == ErrorCode::ConstraintViolation => {
            StoreError::Conflict
        }
        other => StoreError::Sqlite(other),
    }
}

impl Ledger for Store {
    fn tip(&self) -> Result<Option<Tip>, String> {
        Store::tip(self).map_err(|err| err.to_string())
    }

    fn balance(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Store::balance(self, user_id, asset).map_err(|err| err.to_string())
    }

    fn accounts(&self) -> Result<Vec<(String, Address)>, String> {
        self.all_users()
            .map_err(|err| err.to_string())?
            .into_iter()
            .map(|user| {
                let address = user.deposit_address.parse().map_err(|_| {
                    format!("stored deposit address {} is invalid", user.deposit_address)
                })?;
                Ok((user.id, address))
            })
            .collect()
    }

    fn commit_block(&self, commit: &BlockCommit) -> Result<(), String> {
        Store::commit_block(self, commit).map_err(|err| err.to_string())
    }

    fn parent_hash(&self, hash: &[u8; 32]) -> Result<Option<[u8; 32]>, String> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT parent_hash FROM blocks WHERE hash = ?1")
            .map_err(|err| err.to_string())?;
        let mut rows = stmt
            .query(params![hash.as_slice()])
            .map_err(|err| err.to_string())?;
        let Some(row) = rows.next().map_err(|err| err.to_string())? else {
            return Ok(None);
        };
        let bytes: Vec<u8> = row.get(0).map_err(|err| err.to_string())?;
        bytes
            .as_slice()
            .try_into()
            .map(Some)
            .map_err(|_| StoreError::Hash.to_string())
    }

    fn deposit_count(&self) -> Result<u64, String> {
        self.lock()
            .query_row("SELECT COUNT(*) FROM deposits", [], |row| row.get(0))
            .map_err(|err| err.to_string())
            .and_then(|count: i64| u64::try_from(count).map_err(|err| err.to_string()))
    }

    fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, String> {
        Store::scanned_txs(self).map_err(|err| err.to_string())
    }
}

impl Ledger for std::sync::Arc<Store> {
    fn tip(&self) -> Result<Option<Tip>, String> {
        Ledger::tip(self.as_ref())
    }

    fn balance(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Ledger::balance(self.as_ref(), user_id, asset)
    }

    fn accounts(&self) -> Result<Vec<(String, Address)>, String> {
        Ledger::accounts(self.as_ref())
    }

    fn commit_block(&self, commit: &BlockCommit) -> Result<(), String> {
        Ledger::commit_block(self.as_ref(), commit)
    }

    fn parent_hash(&self, hash: &[u8; 32]) -> Result<Option<[u8; 32]>, String> {
        Ledger::parent_hash(self.as_ref(), hash)
    }

    fn deposit_count(&self) -> Result<u64, String> {
        Ledger::deposit_count(self.as_ref())
    }

    fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, String> {
        Ledger::scanned_txs(self.as_ref())
    }
}

fn validate_amount(amount: &str) -> Result<(), StoreError> {
    if !amount.is_empty() && amount.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err(StoreError::Amount)
    }
}
