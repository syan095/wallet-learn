use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use wallet_learn::store::Store;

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
    let _ = fs::remove_file(path);
}
