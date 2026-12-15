use std::{
    collections::HashMap,
    fs,
    io::Error as IoError,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use alloy_primitives::{Address, hex::encode};
use rusqlite::{Connection, Error as SqliteError, ErrorCode, OpenFlags, Transaction, params};
use thiserror::Error;
use tracing::{error, info};

use crate::{
    deposit::deposit_address,
    ledger::{
        BlockCommit, Credit, Ledger, NEGATIVE_UNWIND, ReceiptBlock, Tip, add_amount,
        blocks_through, sub_amount,
    },
    withdraw::{self, SurvivingTx, WithdrawBooks, WithdrawRewind, Withdrawal},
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
    #[error("ancestor is not on the saved chain")]
    NotOnChain,
    #[error("unwind would make a balance negative")]
    Negative,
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
        let balances_existed = table_exists(&conn, "balances")?;
        let pending_existed = column_exists(&conn, "balances", "pending_amount")?;
        let deposits_existed = table_exists(&conn, "deposits")?;
        let status_existed = column_exists(&conn, "deposits", "status")?;
        let cursor_existed = table_exists(&conn, "finalized_cursor")?;
        let reserved_existed = column_exists(&conn, "balances", "pending_withdraw")?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS balances (
                user_id TEXT NOT NULL,
                asset TEXT NOT NULL,
                amount TEXT NOT NULL,
                pending_amount TEXT NOT NULL DEFAULT '0',
                pending_withdraw TEXT NOT NULL DEFAULT '0',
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
                status TEXT NOT NULL DEFAULT 'pending',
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
            CREATE TABLE IF NOT EXISTS finalized_cursor (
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
            CREATE TABLE IF NOT EXISTS withdrawals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id TEXT NOT NULL,
                asset TEXT NOT NULL,
                amount TEXT NOT NULL,
                recipient TEXT NOT NULL,
                chain_id INTEGER,
                block_hash BLOB,
                block_number INTEGER,
                tx_hash BLOB,
                withdraw_id BLOB,
                status TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS deposit_events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                body TEXT NOT NULL
            );
            CREATE UNIQUE INDEX IF NOT EXISTS users_deposit_address ON users(deposit_address);
            CREATE UNIQUE INDEX IF NOT EXISTS users_derivation_index ON users(derivation_index);
            ",
        )?;
        if balances_existed && !pending_existed {
            conn.execute(
                "ALTER TABLE balances ADD COLUMN pending_amount TEXT NOT NULL DEFAULT '0'",
                [],
            )?;
        }
        if balances_existed && !reserved_existed {
            conn.execute(
                "ALTER TABLE balances ADD COLUMN pending_withdraw TEXT NOT NULL DEFAULT '0'",
                [],
            )?;
        }
        if deposits_existed && !status_existed {
            conn.execute(
                "ALTER TABLE deposits ADD COLUMN status TEXT NOT NULL DEFAULT 'pending'",
                [],
            )?;
            conn.execute("UPDATE deposits SET status = 'finalized'", [])?;
        }
        if !cursor_existed {
            conn.execute(
                "INSERT INTO finalized_cursor (id, block_number, block_hash)
                 SELECT 1, block_number, block_hash FROM chain_cursor WHERE id = 1",
                [],
            )?;
        }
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
        read_amount(self, user_id, asset, "amount")
    }

    pub fn pending(&self, user_id: &str, asset: &str) -> Result<String, StoreError> {
        read_amount(self, user_id, asset, "pending_amount")
    }

    pub fn set_pending(&self, user_id: &str, asset: &str, amount: &str) -> Result<(), StoreError> {
        validate_amount(amount)?;
        self.lock().execute(
            "INSERT INTO balances (user_id, asset, amount, pending_amount) VALUES (?1, ?2, '0', ?3)
             ON CONFLICT (user_id, asset) DO UPDATE SET pending_amount = excluded.pending_amount",
            params![user_id, asset, amount],
        )?;
        Ok(())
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
        let mut books = read_books(&tx)?;
        let included: Vec<([u8; 32], bool)> = commit
            .included
            .iter()
            .map(|tx| (tx.hash, tx.succeeded))
            .collect();
        withdraw::note_included(
            &mut books,
            commit.chain_id,
            commit.hash,
            commit.number,
            &included,
        )
        .map_err(StoreError::Deposit)?;
        write_books(&tx, &books)?;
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

    pub fn unwind_to(&self, ancestor: &[u8; 32]) -> Result<(), StoreError> {
        let conn = self.lock();
        let tip = match conn.query_row(
            "SELECT block_hash FROM chain_cursor WHERE id = 1",
            [],
            |row| row.get::<_, Vec<u8>>(0),
        ) {
            Ok(hash) => hash,
            Err(SqliteError::QueryReturnedNoRows) => return Err(StoreError::NotOnChain),
            Err(err) => return Err(err.into()),
        };
        let tip: [u8; 32] = tip.as_slice().try_into().map_err(|_| StoreError::Hash)?;
        if tip == *ancestor {
            return Ok(());
        }
        let tx = conn.unchecked_transaction()?;
        let ancestor_number: i64 = match tx.query_row(
            "SELECT number FROM blocks WHERE hash = ?1",
            params![ancestor.as_slice()],
            |row| row.get(0),
        ) {
            Ok(number) => number,
            Err(SqliteError::QueryReturnedNoRows) => return Err(StoreError::NotOnChain),
            Err(err) => return Err(err.into()),
        };
        let mut hash = tip;
        let mut dropped = Vec::new();
        while hash != *ancestor {
            let parent: Vec<u8> = match tx.query_row(
                "SELECT parent_hash FROM blocks WHERE hash = ?1",
                params![hash.as_slice()],
                |row| row.get(0),
            ) {
                Ok(parent) => parent,
                Err(SqliteError::QueryReturnedNoRows) => return Err(StoreError::NotOnChain),
                Err(err) => return Err(err.into()),
            };
            let parent: [u8; 32] = parent.as_slice().try_into().map_err(|_| StoreError::Hash)?;
            dropped.push(hash);
            hash = parent;
        }
        let mut credits = Vec::new();
        for hash in &dropped {
            let mut stmt = tx.prepare(
                "SELECT user_id, asset, amount, status FROM deposits WHERE block_hash = ?1",
            )?;
            let rows = stmt
                .query_map(params![hash.as_slice()], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            if rows.iter().any(|(_, _, _, status)| status == "finalized") {
                return Err(StoreError::Negative);
            }
            credits.extend(rows);
        }
        let mut pending_next: Vec<(String, String, String)> = Vec::new();
        for (user_id, asset, amount, status) in &credits {
            if status != "pending" {
                continue;
            }
            let current = match tx.query_row(
                "SELECT pending_amount FROM balances WHERE user_id = ?1 AND asset = ?2",
                params![user_id, asset],
                |row| row.get::<_, String>(0),
            ) {
                Ok(amount) => amount,
                Err(SqliteError::QueryReturnedNoRows) => "0".to_string(),
                Err(err) => return Err(err.into()),
            };
            let already = pending_next
                .iter()
                .rev()
                .find(|(id, name, _)| id == user_id && name == asset)
                .map(|(_, _, amount)| amount.clone());
            let current = already.unwrap_or(current);
            let next = sub_amount(&current, amount).map_err(|_| StoreError::Negative)?;
            pending_next.push((user_id.clone(), asset.clone(), next));
        }
        for (user_id, asset, next) in pending_next {
            tx.execute(
                "INSERT INTO balances (user_id, asset, amount, pending_amount)
                 VALUES (?1, ?2, '0', ?3)
                 ON CONFLICT (user_id, asset) DO UPDATE SET pending_amount = excluded.pending_amount",
                params![user_id, asset, next],
            )?;
        }
        for hash in &dropped {
            tx.execute(
                "DELETE FROM deposits WHERE block_hash = ?1",
                params![hash.as_slice()],
            )?;
            tx.execute(
                "DELETE FROM blocks WHERE hash = ?1",
                params![hash.as_slice()],
            )?;
        }
        tx.execute(
            "UPDATE chain_cursor SET block_number = ?1, block_hash = ?2 WHERE id = 1",
            params![ancestor_number, ancestor.as_slice()],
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
            user_id, asset, amount, block_number, status
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending')",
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
        "SELECT pending_amount FROM balances WHERE user_id = ?1 AND asset = ?2",
        params![credit.user_id, credit.asset],
        |row| row.get::<_, String>(0),
    ) {
        Ok(amount) => amount,
        Err(SqliteError::QueryReturnedNoRows) => "0".to_string(),
        Err(err) => return Err(err.into()),
    };
    let sum = add_amount(&current, &credit.amount).map_err(|_| StoreError::Amount)?;
    tx.execute(
        "INSERT INTO balances (user_id, asset, amount, pending_amount) VALUES (?1, ?2, '0', ?3)
         ON CONFLICT (user_id, asset) DO UPDATE SET pending_amount = excluded.pending_amount",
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
            SELECT seq FROM deposit_events ORDER BY seq DESC LIMIT 1000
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

    fn pending(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Store::pending(self, user_id, asset).map_err(|err| err.to_string())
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

    fn block_number(&self, hash: &[u8; 32]) -> Result<Option<u64>, String> {
        let conn = self.lock();
        match conn.query_row(
            "SELECT number FROM blocks WHERE hash = ?1",
            params![hash.as_slice()],
            |row| row.get::<_, i64>(0),
        ) {
            Ok(number) => u64::try_from(number)
                .map(Some)
                .map_err(|err| err.to_string()),
            Err(SqliteError::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn min_block_number(&self) -> Result<Option<u64>, String> {
        let conn = self.lock();
        let number: Option<i64> = conn
            .query_row("SELECT MIN(number) FROM blocks", [], |row| row.get(0))
            .map_err(|err| err.to_string())?;
        match number {
            Some(number) => u64::try_from(number)
                .map(Some)
                .map_err(|err| err.to_string()),
            None => Ok(None),
        }
    }

    fn unwind_to(&self, ancestor: &[u8; 32]) -> Result<(), String> {
        match Store::unwind_to(self, ancestor) {
            Ok(()) => Ok(()),
            Err(StoreError::Negative) => {
                let _ = self.record_error(NEGATIVE_UNWIND);
                Err(NEGATIVE_UNWIND.to_string())
            }
            Err(err) => Err(err.to_string()),
        }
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

    fn finalize_to(&self, hash: &[u8; 32], receipts: &[ReceiptBlock]) -> Result<(), String> {
        match finalize_deposits(self, hash, receipts) {
            Ok(()) => Ok(()),
            Err(StoreError::Negative) => {
                let _ = self.record_error(NEGATIVE_UNWIND);
                Err(NEGATIVE_UNWIND.to_string())
            }
            Err(StoreError::Deposit(message)) if message.starts_with("withdraw reserve short") => {
                let _ = self.record_error(&message);
                Err(NEGATIVE_UNWIND.to_string())
            }
            Err(err) => Err(err.to_string()),
        }
    }

    fn finalized_cursor(&self) -> Result<Option<Tip>, String> {
        let conn = self.lock();
        match conn.query_row(
            "SELECT block_number, block_hash FROM finalized_cursor WHERE id = 1",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)),
        ) {
            Ok((number, hash)) => Ok(Some(Tip {
                number: u64::try_from(number).map_err(|err| err.to_string())?,
                hash: hash
                    .as_slice()
                    .try_into()
                    .map_err(|_| StoreError::Hash.to_string())?,
            })),
            Err(SqliteError::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn deposit_state(&self, deposit_id: &[u8]) -> Result<Option<String>, String> {
        let conn = self.lock();
        match conn.query_row(
            "SELECT status FROM deposits WHERE deposit_id = ?1",
            params![deposit_id],
            |row| row.get(0),
        ) {
            Ok(status) => Ok(Some(status)),
            Err(SqliteError::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn pending_txs_until(&self, hash: &[u8; 32]) -> Result<Vec<[u8; 32]>, String> {
        let Some((_, blocks)) = blocks_through(self, hash)? else {
            return Ok(Vec::new());
        };
        let conn = self.lock();
        let mut txs = Vec::new();
        for block in blocks {
            let mut stmt = conn
                .prepare(
                    "SELECT tx_hash FROM deposits WHERE block_hash = ?1 AND status = 'pending'",
                )
                .map_err(|err| err.to_string())?;
            let rows = stmt
                .query_map(params![block.as_slice()], |row| row.get::<_, Vec<u8>>(0))
                .map_err(|err| err.to_string())?;
            for row in rows {
                let bytes = row.map_err(|err| err.to_string())?;
                let tx_hash: [u8; 32] = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| StoreError::Hash.to_string())?;
                if !txs.contains(&tx_hash) {
                    txs.push(tx_hash);
                }
            }
            let mut withdraws = conn
                .prepare(
                    "SELECT tx_hash FROM withdrawals
                     WHERE block_hash = ?1 AND status = 'pending_withdraw' AND tx_hash IS NOT NULL",
                )
                .map_err(|err| err.to_string())?;
            let withdraw_rows = withdraws
                .query_map(params![block.as_slice()], |row| row.get::<_, Vec<u8>>(0))
                .map_err(|err| err.to_string())?;
            for row in withdraw_rows {
                let bytes = row.map_err(|err| err.to_string())?;
                let tx_hash: [u8; 32] = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| StoreError::Hash.to_string())?;
                if !txs.contains(&tx_hash) {
                    txs.push(tx_hash);
                }
            }
        }
        Ok(txs)
    }

    fn record_error(&self, message: &str) -> Result<(), String> {
        error!("{message}");
        self.append_event(&error_body(message))
            .map_err(|err| err.to_string())
    }

    fn pending_withdraw(&self, user_id: &str, asset: &str) -> Result<String, String> {
        read_amount(self, user_id, asset, "pending_withdraw").map_err(|err| err.to_string())
    }

    fn request_withdraw(
        &self,
        user_id: &str,
        asset: &str,
        amount: &str,
        recipient: &str,
    ) -> Result<i64, String> {
        let conn = self.lock();
        let tx = conn
            .unchecked_transaction()
            .map_err(|err| err.to_string())?;
        let mut books = read_books(&tx).map_err(|err| err.to_string())?;
        let id = withdraw::request(&mut books, user_id, asset, amount, recipient)?;
        write_books(&tx, &books).map_err(|err| err.to_string())?;
        tx.commit().map_err(|err| err.to_string())?;
        Ok(id)
    }

    fn abort_withdraw(&self, id: i64) -> Result<(), String> {
        let conn = self.lock();
        let tx = conn
            .unchecked_transaction()
            .map_err(|err| err.to_string())?;
        let mut books = read_books(&tx).map_err(|err| err.to_string())?;
        withdraw::abort_unsent(&mut books, id)?;
        write_books(&tx, &books).map_err(|err| err.to_string())?;
        tx.commit().map_err(|err| err.to_string())?;
        Ok(())
    }

    fn bind_withdraw_tx(&self, id: i64, tx_hash: [u8; 32]) -> Result<(), String> {
        let conn = self.lock();
        let tx = conn
            .unchecked_transaction()
            .map_err(|err| err.to_string())?;
        let mut books = read_books(&tx).map_err(|err| err.to_string())?;
        withdraw::bind_tx(&mut books, id, tx_hash)?;
        write_books(&tx, &books).map_err(|err| err.to_string())?;
        tx.commit().map_err(|err| err.to_string())?;
        Ok(())
    }

    fn plan_withdraw_rewind(
        &self,
        dropped: &[[u8; 32]],
        surviving: &[SurvivingTx],
    ) -> Result<WithdrawRewind, String> {
        let conn = self.lock();
        let books = read_books(&conn).map_err(|err| err.to_string())?;
        withdraw::plan_rewind(&books, dropped, surviving)
    }

    fn apply_withdraw_rewind(&self, plan: &WithdrawRewind) -> Result<(), String> {
        let conn = self.lock();
        let tx = conn
            .unchecked_transaction()
            .map_err(|err| err.to_string())?;
        let mut books = read_books(&tx).map_err(|err| err.to_string())?;
        withdraw::apply_rewind(&mut books, plan)?;
        for line in &books.relay {
            info!("{line}");
        }
        books.relay.clear();
        write_books(&tx, &books).map_err(|err| err.to_string())?;
        tx.commit().map_err(|err| err.to_string())?;
        Ok(())
    }

    fn withdrawals(&self) -> Result<Vec<Withdrawal>, String> {
        let conn = self.lock();
        let books = read_books(&conn).map_err(|err| err.to_string())?;
        Ok(books.rows)
    }
}

impl Ledger for std::sync::Arc<Store> {
    fn tip(&self) -> Result<Option<Tip>, String> {
        Ledger::tip(self.as_ref())
    }

    fn balance(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Ledger::balance(self.as_ref(), user_id, asset)
    }

    fn pending(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Ledger::pending(self.as_ref(), user_id, asset)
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

    fn block_number(&self, hash: &[u8; 32]) -> Result<Option<u64>, String> {
        Ledger::block_number(self.as_ref(), hash)
    }

    fn min_block_number(&self) -> Result<Option<u64>, String> {
        Ledger::min_block_number(self.as_ref())
    }

    fn unwind_to(&self, ancestor: &[u8; 32]) -> Result<(), String> {
        Ledger::unwind_to(self.as_ref(), ancestor)
    }

    fn deposit_count(&self) -> Result<u64, String> {
        Ledger::deposit_count(self.as_ref())
    }

    fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, String> {
        Ledger::scanned_txs(self.as_ref())
    }

    fn finalize_to(&self, hash: &[u8; 32], receipts: &[ReceiptBlock]) -> Result<(), String> {
        Ledger::finalize_to(self.as_ref(), hash, receipts)
    }

    fn finalized_cursor(&self) -> Result<Option<Tip>, String> {
        Ledger::finalized_cursor(self.as_ref())
    }

    fn deposit_state(&self, deposit_id: &[u8]) -> Result<Option<String>, String> {
        Ledger::deposit_state(self.as_ref(), deposit_id)
    }

    fn pending_txs_until(&self, hash: &[u8; 32]) -> Result<Vec<[u8; 32]>, String> {
        Ledger::pending_txs_until(self.as_ref(), hash)
    }

    fn record_error(&self, message: &str) -> Result<(), String> {
        Ledger::record_error(self.as_ref(), message)
    }

    fn pending_withdraw(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Ledger::pending_withdraw(self.as_ref(), user_id, asset)
    }

    fn request_withdraw(
        &self,
        user_id: &str,
        asset: &str,
        amount: &str,
        recipient: &str,
    ) -> Result<i64, String> {
        Ledger::request_withdraw(self.as_ref(), user_id, asset, amount, recipient)
    }

    fn abort_withdraw(&self, id: i64) -> Result<(), String> {
        Ledger::abort_withdraw(self.as_ref(), id)
    }

    fn bind_withdraw_tx(&self, id: i64, tx_hash: [u8; 32]) -> Result<(), String> {
        Ledger::bind_withdraw_tx(self.as_ref(), id, tx_hash)
    }

    fn plan_withdraw_rewind(
        &self,
        dropped: &[[u8; 32]],
        surviving: &[SurvivingTx],
    ) -> Result<WithdrawRewind, String> {
        Ledger::plan_withdraw_rewind(self.as_ref(), dropped, surviving)
    }

    fn apply_withdraw_rewind(&self, plan: &WithdrawRewind) -> Result<(), String> {
        Ledger::apply_withdraw_rewind(self.as_ref(), plan)
    }

    fn withdrawals(&self) -> Result<Vec<Withdrawal>, String> {
        Ledger::withdrawals(self.as_ref())
    }
}

fn read_amount(
    store: &Store,
    user_id: &str,
    asset: &str,
    column: &str,
) -> Result<String, StoreError> {
    let conn = store.lock();
    let mut stmt = conn.prepare(&format!(
        "SELECT {column} FROM balances WHERE user_id = ?1 AND asset = ?2"
    ))?;
    let mut rows = stmt.query(params![user_id, asset])?;
    if let Some(row) = rows.next()? {
        Ok(row.get(0)?)
    } else {
        Ok("0".to_string())
    }
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, StoreError> {
    let found: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |row| row.get(0),
    )?;
    Ok(found != 0)
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, StoreError> {
    if !table_exists(conn, table)? {
        return Ok(false);
    }
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn log_user(tx: &Transaction<'_>, user_id: &str) -> Result<Option<String>, StoreError> {
    match tx.query_row(
        "SELECT external_address, deposit_address FROM users WHERE id = ?1",
        params![user_id],
        |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?)),
    ) {
        Ok((external, deposit)) => Ok(Some(
            external
                .filter(|value| !value.is_empty())
                .unwrap_or(deposit),
        )),
        Err(SqliteError::QueryReturnedNoRows) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn finalized_event(user: &str, asset: &str, amount: &str, deposit_id: &[u8]) -> String {
    let token = if asset == "eth" { "ETH" } else { "TEST" };
    format!(
        r#"{{"kind":"finalized","user":"{user}","token":"{token}","deposit_id":"0x{}","amount":"{amount}"}}"#,
        encode(deposit_id)
    )
}

fn error_body(message: &str) -> String {
    let message = message.replace('\\', "\\\\").replace('"', "\\\"");
    format!(r#"{{"kind":"error","message":"{message}"}}"#)
}

struct PendingDeposit {
    deposit_id: Vec<u8>,
    tx_hash: [u8; 32],
    user_id: String,
    asset: String,
    amount: String,
    block_hash: [u8; 32],
    block_number: u64,
}

fn finalize_deposits(
    store: &Store,
    hash: &[u8; 32],
    receipts: &[ReceiptBlock],
) -> Result<(), StoreError> {
    let Some((number, blocks)) = blocks_through(store, hash).map_err(StoreError::Deposit)? else {
        return Ok(());
    };
    let conn = store.lock();
    let tx = conn.unchecked_transaction()?;
    let mut deposits = Vec::new();
    for block in &blocks {
        let mut stmt = tx.prepare(
            "SELECT deposit_id, tx_hash, user_id, asset, amount, block_hash, block_number
             FROM deposits WHERE block_hash = ?1 AND status = 'pending'",
        )?;
        let rows = stmt
            .query_map(params![block.as_slice()], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Vec<u8>>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for (deposit_id, tx_hash, user_id, asset, amount, block_hash, block_number) in rows {
            deposits.push(PendingDeposit {
                deposit_id,
                tx_hash: tx_hash
                    .as_slice()
                    .try_into()
                    .map_err(|_| StoreError::Hash)?,
                user_id,
                asset,
                amount,
                block_hash: block_hash
                    .as_slice()
                    .try_into()
                    .map_err(|_| StoreError::Hash)?,
                block_number: u64::try_from(block_number).map_err(|_| StoreError::BlockNumber)?,
            });
        }
    }
    let mut buckets: HashMap<(String, String), (String, String)> = HashMap::new();
    let mut states = Vec::new();
    let mut messages = Vec::new();
    let mut finalized_logs = Vec::new();
    for deposit in &deposits {
        let matched = receipts.iter().any(|receipt| {
            receipt.tx_hash == deposit.tx_hash
                && receipt.block_hash == deposit.block_hash
                && receipt.block_number == deposit.block_number
        });
        if !matched {
            states.push((deposit.deposit_id.clone(), "block_mismatch"));
            messages.push(format!(
                "deposit block mismatch: 0x{}",
                encode(deposit.deposit_id.as_slice())
            ));
            continue;
        }
        let key = (deposit.user_id.clone(), deposit.asset.clone());
        if !buckets.contains_key(&key) {
            let pending_amount = match tx.query_row(
                "SELECT pending_amount FROM balances WHERE user_id = ?1 AND asset = ?2",
                params![deposit.user_id, deposit.asset],
                |row| row.get::<_, String>(0),
            ) {
                Ok(amount) => amount,
                Err(SqliteError::QueryReturnedNoRows) => "0".to_string(),
                Err(err) => return Err(err.into()),
            };
            let amount = match tx.query_row(
                "SELECT amount FROM balances WHERE user_id = ?1 AND asset = ?2",
                params![deposit.user_id, deposit.asset],
                |row| row.get::<_, String>(0),
            ) {
                Ok(amount) => amount,
                Err(SqliteError::QueryReturnedNoRows) => "0".to_string(),
                Err(err) => return Err(err.into()),
            };
            buckets.insert(key.clone(), (pending_amount, amount));
        }
        let (pending_amount, amount) = buckets.get_mut(&key).expect("bucket");
        let next = sub_amount(pending_amount, &deposit.amount).map_err(|_| StoreError::Negative)?;
        let sum = add_amount(amount, &deposit.amount).map_err(|_| StoreError::Amount)?;
        *pending_amount = next;
        *amount = sum;
        states.push((deposit.deposit_id.clone(), "finalized"));
        finalized_logs.push((
            deposit.user_id.clone(),
            deposit.asset.clone(),
            deposit.amount.clone(),
            deposit.deposit_id.clone(),
        ));
    }
    for (deposit_id, status) in &states {
        tx.execute(
            "UPDATE deposits SET status = ?1 WHERE deposit_id = ?2",
            params![status, deposit_id],
        )?;
    }
    for ((user_id, asset), (pending_amount, amount)) in &buckets {
        tx.execute(
            "INSERT INTO balances (user_id, asset, amount, pending_amount)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (user_id, asset) DO UPDATE SET
                amount = excluded.amount,
                pending_amount = excluded.pending_amount",
            params![user_id, asset, amount, pending_amount],
        )?;
    }
    for message in &messages {
        error!("{message}");
        insert_event(&tx, &error_body(message))?;
    }
    for (user_id, asset, amount, deposit_id) in &finalized_logs {
        let Some(user) = log_user(&tx, user_id)? else {
            continue;
        };
        insert_event(&tx, &finalized_event(&user, asset, amount, deposit_id))?;
    }
    let mut books = read_books(&tx)?;
    withdraw::settle(&mut books, &blocks, receipts).map_err(StoreError::Deposit)?;
    for line in &books.relay {
        info!("{line}");
    }
    books.relay.clear();
    write_books(&tx, &books)?;
    let number = i64::try_from(number).map_err(|_| StoreError::BlockNumber)?;
    tx.execute(
        "INSERT INTO finalized_cursor (id, block_number, block_hash) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET
            block_number = excluded.block_number,
            block_hash = excluded.block_hash",
        params![number, hash.as_slice()],
    )?;
    tx.commit()?;
    Ok(())
}

/// Load available balances, reserves, and withdrawal rows into one books value.
///
/// `pending_amount` stays in SQLite and is not part of the books.
fn read_books(conn: &Connection) -> Result<WithdrawBooks, StoreError> {
    let mut books = WithdrawBooks::default();
    let mut balances =
        conn.prepare("SELECT user_id, asset, amount, pending_withdraw FROM balances")?;
    let rows = balances.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (user_id, asset, amount, pending_withdraw) = row?;
        books
            .amount
            .insert((user_id.clone(), asset.clone()), amount);
        books
            .pending_withdraw
            .insert((user_id, asset), pending_withdraw);
    }
    drop(balances);
    let mut withdrawals = conn.prepare(
        "SELECT id, user_id, asset, amount, recipient, chain_id, block_hash, block_number, tx_hash, withdraw_id, status
         FROM withdrawals ORDER BY id",
    )?;
    let rows = withdrawals.query_map([], |row| {
        Ok(RawWithdrawal {
            id: row.get(0)?,
            user_id: row.get(1)?,
            asset: row.get(2)?,
            amount: row.get(3)?,
            recipient: row.get(4)?,
            chain_id: row.get(5)?,
            block_hash: row.get(6)?,
            block_number: row.get(7)?,
            tx_hash: row.get(8)?,
            withdraw_id: row.get(9)?,
            status: row.get(10)?,
        })
    })?;
    for row in rows {
        let row = fix_hashes(row?)?;
        books.next_id = books.next_id.max(row.id);
        books.rows.push(row);
    }
    Ok(books)
}

fn fix_hashes(row: RawWithdrawal) -> Result<Withdrawal, StoreError> {
    Ok(Withdrawal {
        id: row.id,
        user_id: row.user_id,
        asset: row.asset,
        amount: row.amount,
        recipient: row.recipient,
        chain_id: row.chain_id.map(|value| u64::try_from(value).unwrap_or(0)),
        block_hash: optional_hash(row.block_hash)?,
        block_number: row
            .block_number
            .map(|value| u64::try_from(value).unwrap_or(0)),
        tx_hash: optional_hash(row.tx_hash)?,
        withdraw_id: optional_hash(row.withdraw_id)?,
        status: row.status,
    })
}

struct RawWithdrawal {
    id: i64,
    user_id: String,
    asset: String,
    amount: String,
    recipient: String,
    chain_id: Option<i64>,
    block_hash: Option<Vec<u8>>,
    block_number: Option<i64>,
    tx_hash: Option<Vec<u8>>,
    withdraw_id: Option<Vec<u8>>,
    status: String,
}

fn optional_hash(bytes: Option<Vec<u8>>) -> Result<Option<[u8; 32]>, StoreError> {
    match bytes {
        None => Ok(None),
        Some(bytes) => bytes
            .as_slice()
            .try_into()
            .map(Some)
            .map_err(|_| StoreError::Hash),
    }
}

/// Write balances, replace every withdrawal row, and append new user-log lines.
///
/// The balance update sets `amount` and `pending_withdraw` only, so a deposit's
/// `pending_amount` on the same row is left as it was. Withdrawal ids are
/// written explicitly; the table is replaced rather than patched.
fn write_books(tx: &Transaction<'_>, books: &WithdrawBooks) -> Result<(), StoreError> {
    let mut keys = books.amount.keys().cloned().collect::<Vec<_>>();
    for key in books.pending_withdraw.keys() {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    for (user_id, asset) in keys {
        let amount = books
            .amount
            .get(&(user_id.clone(), asset.clone()))
            .cloned()
            .unwrap_or_else(|| "0".into());
        let pending_withdraw = books
            .pending_withdraw
            .get(&(user_id.clone(), asset.clone()))
            .cloned()
            .unwrap_or_else(|| "0".into());
        tx.execute(
            "INSERT INTO balances (user_id, asset, amount, pending_amount, pending_withdraw)
             VALUES (?1, ?2, ?3, '0', ?4)
             ON CONFLICT (user_id, asset) DO UPDATE SET
                amount = excluded.amount,
                pending_withdraw = excluded.pending_withdraw",
            params![user_id, asset, amount, pending_withdraw],
        )?;
    }
    tx.execute("DELETE FROM withdrawals", [])?;
    for row in &books.rows {
        tx.execute(
            "INSERT INTO withdrawals (
                id, user_id, asset, amount, recipient, chain_id, block_hash, block_number, tx_hash, withdraw_id, status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.id,
                row.user_id,
                row.asset,
                row.amount,
                row.recipient,
                row.chain_id.map(|value| i64::try_from(value).unwrap_or(0)),
                row.block_hash.map(|hash| hash.to_vec()),
                row.block_number.map(|value| i64::try_from(value).unwrap_or(0)),
                row.tx_hash.map(|hash| hash.to_vec()),
                row.withdraw_id.map(|hash| hash.to_vec()),
                row.status,
            ],
        )?;
    }
    for body in &books.events {
        insert_event(tx, body)?;
    }
    Ok(())
}

fn validate_amount(amount: &str) -> Result<(), StoreError> {
    if !amount.is_empty() && amount.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err(StoreError::Amount)
    }
}
