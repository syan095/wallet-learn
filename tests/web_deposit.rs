use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_primitives::Address;
use rusqlite::Connection;

use wallet_learn::{
    ledger::{BlockCommit, Credit},
    store::Store,
    wallet_api::below_balance,
};

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-web-{}-{nanos}.db", process::id()))
}

fn credit(payer: Address, amount: &str) -> Credit {
    Credit {
        deposit_id: [7; 32],
        chain_id: 1,
        block_hash: [1; 32],
        tx_hash: [2; 32],
        log_index: -1,
        user_id: "0".into(),
        asset: "eth".into(),
        amount: amount.into(),
        block_number: 3,
        payer: Some(payer),
    }
}

#[test]
fn external_register_is_next_index_and_cli_stays_unlinked() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let external = "0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737";
    let first = store.register_external(external).unwrap();
    assert_eq!(first.derivation_index, 0);
    assert!(store.register_external(external).is_err());
    assert_eq!(
        store
            .user_by_external(external)
            .unwrap()
            .unwrap()
            .deposit_address,
        first.deposit_address
    );
    let cli = store.register().unwrap();
    assert_eq!(cli.derivation_index, 1);
    assert!(
        store
            .user_by_external(&cli.deposit_address)
            .unwrap()
            .is_none()
    );
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn opening_an_old_database_adds_the_external_address() {
    let path = temp_db();
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "CREATE TABLE users (
            id TEXT PRIMARY KEY,
            deposit_address TEXT NOT NULL,
            derivation_index INTEGER NOT NULL
        )",
        [],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    let user = store
        .register_external("0x21A673d0232eEf4Aa6A73435985df09651504229")
        .unwrap();
    assert_eq!(
        store
            .user_by_external("0x21A673d0232eEf4Aa6A73435985df09651504229")
            .unwrap()
            .unwrap()
            .deposit_address,
        user.deposit_address
    );
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn a_new_credit_appends_three_raw_events_once() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let payer: Address = "0x21A673d0232eEf4Aa6A73435985df09651504229"
        .parse()
        .unwrap();
    let commit = BlockCommit {
        number: 3,
        hash: [1; 32],
        parent_hash: [0; 32],
        tx_hashes: vec![[2; 32]],
        credits: vec![credit(payer, "1000000000000000000")],
    };
    store.commit_block(&commit).unwrap();
    store.commit_block(&commit).unwrap();
    let events = store.newest_events(10).unwrap();
    assert_eq!(events.len(), 3);
    assert!(events[0].1.contains("\"kind\":\"seen\""));
    assert!(events[1].1.contains("\"kind\":\"succeeded\""));
    assert!(events[1].1.contains("\"amount\":\"1000000000000000000\""));
    assert!(events[2].1.contains("\"kind\":\"credited\""));
    assert!(events[2].1.contains("\"amount\":\"1000000000000000000\""));
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.newest_events(10).unwrap().len(), 3);
    drop(reopened);
    let _ = fs::remove_file(path);
}

#[test]
fn newest_ten_events_keep_order() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    for index in 0..12 {
        store.append_event(&format!("e{index}")).unwrap();
    }
    drop(store);
    let store = Store::open(&path).unwrap();
    let bodies = store
        .newest_events(10)
        .unwrap()
        .into_iter()
        .map(|(_, body)| body)
        .collect::<Vec<_>>();
    assert_eq!(
        bodies,
        (2..12).map(|index| format!("e{index}")).collect::<Vec<_>>()
    );
    drop(store);
    let _ = fs::remove_file(path);
}

#[test]
fn amount_must_be_below_the_anvil_balance() {
    assert!(below_balance("1", "2"));
    assert!(!below_balance("2", "2"));
    assert!(!below_balance("10", "9"));
    assert!(below_balance("9", "10"));
    assert!(!below_balance("0", "0"));
}
