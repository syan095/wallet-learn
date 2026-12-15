use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_primitives::{Address, U256};

use wallet_learn::{
    chain::{Block, Chain, ChainError, Tx},
    ledger::{Ledger, MemoryLedger},
    store::Store,
};

fn hash(byte: u8) -> [u8; 32] {
    let mut hash = [0u8; 32];
    hash[31] = byte;
    hash
}

fn address(byte: u8) -> Address {
    let mut raw = [0u8; 20];
    raw[19] = byte;
    Address::from(raw)
}

fn eth(byte: u8, to: Address, value: u64) -> Tx {
    Tx {
        hash: hash(byte),
        from: None,
        succeeded: true,
        to: Some(to),
        value: U256::from(value),
        logs: Vec::new(),
    }
}

fn block(number: u64, byte: u8, parent: [u8; 32], txs: Vec<Tx>) -> Block {
    Block {
        number,
        hash: hash(byte),
        parent_hash: parent,
        transactions: txs,
    }
}

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-unwind-{}-{nanos}.db", process::id()))
}

fn assert_child_credit_is_removed(chain: &mut Chain<impl Ledger>, user: Address) {
    let parent = block(1, 1, [0; 32], vec![eth(10, user, 5)]);
    let child = block(2, 2, parent.hash, vec![eth(11, user, 7)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&child).unwrap();
    chain.unwind(&parent.hash).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, parent.hash);

    chain.unwind(&parent.hash).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);

    let err = chain.unwind(&hash(9)).unwrap_err();
    assert!(matches!(err, ChainError::Ledger(_)));
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, parent.hash);
}

#[test]
fn memory_unwind_drops_the_child_and_keeps_the_parent() {
    let user = address(1);
    let ledger = MemoryLedger::new();
    ledger.insert_user("0", user);
    let mut chain = Chain::new(ledger, 31337, Address::ZERO);
    assert_child_credit_is_removed(&mut chain, user);
}

#[test]
fn sqlite_unwind_drops_the_child_and_rolls_back_a_negative_balance() {
    let path = temp_db();
    let user = address(1);
    let store = Store::open(&path).unwrap();
    store.insert_user("0", &user.to_string(), 0).unwrap();
    let mut chain = Chain::new(store, 31337, Address::ZERO);
    assert_child_credit_is_removed(&mut chain, user);

    let parent = chain.ledger.tip().unwrap().unwrap();
    let child = block(2, 3, parent.hash, vec![eth(12, user, 4)]);
    chain.import_block(&child).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "9");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    chain.ledger.set_pending("0", "eth", "1").unwrap();
    let err = chain.unwind(&parent.hash).unwrap_err();
    assert!(matches!(err, ChainError::Negative));
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "1");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, child.hash);

    drop(chain);
    let _ = fs::remove_file(format!("{}-wal", path.display()));
    let _ = fs::remove_file(format!("{}-shm", path.display()));
    let _ = fs::remove_file(path);
}
