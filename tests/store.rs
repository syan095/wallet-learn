use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::Connection;

use wallet_learn::{
    chain::{Block, Chain, Tx},
    ledger::{Ledger, MemoryLedger},
    store::Store,
};

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-store-{}-{nanos}.db", process::id()))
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
    assert_eq!(reopened.pending("alice", "eth").unwrap(), "0");
    let _ = fs::remove_file(path);
}

#[test]
fn memory_and_sqlite_pending_read_zero_without_a_row() {
    let memory = MemoryLedger::new();
    assert_eq!(memory.pending("alice", "eth").unwrap(), "0");
    assert_eq!(memory.balance("alice", "eth").unwrap(), "0");

    let path = temp_db();
    let store = Store::open(&path).unwrap();
    store.set_balance("alice", "eth", "1000").unwrap();
    assert_eq!(store.balance("alice", "eth").unwrap(), "1000");
    assert_eq!(store.pending("alice", "eth").unwrap(), "0");
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn an_old_ledger_marks_deposits_finalized_and_copies_the_tip() {
    let path = temp_db();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "
        CREATE TABLE balances (
            user_id TEXT NOT NULL,
            asset TEXT NOT NULL,
            amount TEXT NOT NULL,
            PRIMARY KEY (user_id, asset)
        );
        CREATE TABLE deposits (
            deposit_id BLOB PRIMARY KEY,
            chain_id INTEGER NOT NULL,
            block_hash BLOB NOT NULL,
            tx_hash BLOB NOT NULL,
            log_index INTEGER NOT NULL,
            user_id TEXT NOT NULL,
            asset TEXT NOT NULL,
            amount TEXT NOT NULL,
            block_number INTEGER NOT NULL
        );
        CREATE TABLE blocks (
            hash BLOB PRIMARY KEY,
            number INTEGER NOT NULL,
            parent_hash BLOB NOT NULL
        );
        CREATE TABLE chain_cursor (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            block_number INTEGER NOT NULL,
            block_hash BLOB NOT NULL
        );
        ",
    )
    .unwrap();
    let hash = [4u8; 32];
    conn.execute(
        "INSERT INTO balances (user_id, asset, amount) VALUES ('0', 'eth', '1000')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO deposits (
            deposit_id, chain_id, block_hash, tx_hash, log_index, user_id, asset, amount, block_number
        ) VALUES (?1, 1, ?2, ?2, -1, '0', 'eth', '1000', 4)",
        rusqlite::params![vec![9u8; 32], hash.as_slice()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO blocks (hash, number, parent_hash) VALUES (?1, 4, ?2)",
        rusqlite::params![hash.as_slice(), [0u8; 32].as_slice()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO chain_cursor (id, block_number, block_hash) VALUES (1, 4, ?1)",
        rusqlite::params![hash.as_slice()],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.balance("0", "eth").unwrap(), "1000");
    assert_eq!(store.pending("0", "eth").unwrap(), "0");
    assert_eq!(
        store.deposit_state(&[9u8; 32]).unwrap().as_deref(),
        Some("finalized")
    );
    let cursor = store.finalized_cursor().unwrap().unwrap();
    assert_eq!(cursor.number, 4);
    assert_eq!(cursor.hash, hash);
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn an_old_ledger_without_a_tip_gets_no_cursor() {
    let path = temp_db();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "
        CREATE TABLE balances (
            user_id TEXT NOT NULL,
            asset TEXT NOT NULL,
            amount TEXT NOT NULL,
            PRIMARY KEY (user_id, asset)
        );
        CREATE TABLE deposits (
            deposit_id BLOB PRIMARY KEY,
            chain_id INTEGER NOT NULL,
            block_hash BLOB NOT NULL,
            tx_hash BLOB NOT NULL,
            log_index INTEGER NOT NULL,
            user_id TEXT NOT NULL,
            asset TEXT NOT NULL,
            amount TEXT NOT NULL,
            block_number INTEGER NOT NULL
        );
        ",
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert!(store.finalized_cursor().unwrap().is_none());
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn opening_again_leaves_a_new_deposit_pending() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let user = alloy_primitives::Address::repeat_byte(1);
    store.insert_user("0", &user.to_string(), 0).unwrap();
    let mut chain = Chain::new(store, 31337, alloy_primitives::Address::ZERO);
    chain
        .import_block(&Block {
            number: 1,
            hash: [1; 32],
            parent_hash: [0; 32],
            transactions: vec![Tx {
                hash: [2; 32],
                from: None,
                succeeded: true,
                to: Some(user),
                value: alloy_primitives::U256::from(5u64),
                logs: Vec::new(),
            }],
        })
        .unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    drop(chain);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.pending("0", "eth").unwrap(), "5");
    assert_eq!(store.balance("0", "eth").unwrap(), "0");
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn a_new_ledger_has_pending_withdraw_and_an_old_one_keeps_amount() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let columns = column_names(&path, "balances");
    assert!(columns.contains(&"pending_withdraw".to_string()));
    assert!(column_names(&path, "withdrawals").contains(&"status".to_string()));
    store.set_balance("0", "eth", "1000").unwrap();
    assert_eq!(store.pending_withdraw("0", "eth").unwrap(), "0");
    drop(store);

    let old = temp_db();
    let conn = Connection::open(&old).unwrap();
    conn.execute_batch(
        "
        CREATE TABLE balances (
            user_id TEXT NOT NULL,
            asset TEXT NOT NULL,
            amount TEXT NOT NULL,
            pending_amount TEXT NOT NULL DEFAULT '0',
            PRIMARY KEY (user_id, asset)
        );
        CREATE TABLE deposits (
            deposit_id BLOB PRIMARY KEY,
            chain_id INTEGER NOT NULL,
            block_hash BLOB NOT NULL,
            tx_hash BLOB NOT NULL,
            log_index INTEGER NOT NULL,
            user_id TEXT NOT NULL,
            asset TEXT NOT NULL,
            amount TEXT NOT NULL,
            block_number INTEGER NOT NULL,
            status TEXT NOT NULL
        );
        CREATE TABLE blocks (
            hash BLOB PRIMARY KEY,
            number INTEGER NOT NULL,
            parent_hash BLOB NOT NULL
        );
        CREATE TABLE chain_cursor (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            block_number INTEGER NOT NULL,
            block_hash BLOB NOT NULL
        );
        ",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO balances (user_id, asset, amount, pending_amount) VALUES ('0', 'eth', '1000', '4')",
        [],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&old).unwrap();
    assert_eq!(store.balance("0", "eth").unwrap(), "1000");
    assert_eq!(store.pending("0", "eth").unwrap(), "4");
    assert_eq!(store.pending_withdraw("0", "eth").unwrap(), "0");
    assert!(store.withdrawals().unwrap().is_empty());
    drop(store);
    let reopened = Store::open(&old).unwrap();
    assert_eq!(reopened.balance("0", "eth").unwrap(), "1000");
    assert_eq!(reopened.pending_withdraw("0", "eth").unwrap(), "0");
    drop(reopened);
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(old);
}

fn column_names(path: &std::path::Path, table: &str) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    let rows = stmt.query_map([], |row| row.get::<_, String>(1)).unwrap();
    rows.map(|row| row.unwrap()).collect()
}
