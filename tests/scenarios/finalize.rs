use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_primitives::{Address, B256, U256};

use wallet_learn::{
    chain::{Block, Chain, Tx},
    deposit_id::{ETH_LOG_INDEX, deposit_id},
    ledger::{Ledger, MemoryLedger, ReceiptBlock},
    store::Store,
};

fn hash_number(number: u64) -> [u8; 32] {
    let mut hash = [0u8; 32];
    hash[..8].copy_from_slice(&number.to_be_bytes());
    hash
}

fn address(byte: u8) -> Address {
    let mut raw = [0u8; 20];
    raw[19] = byte;
    Address::from(raw)
}

fn eth(number: u64, to: Address, value: u64) -> Tx {
    Tx {
        hash: hash_number(number.wrapping_add(1000)),
        from: None,
        succeeded: true,
        to: Some(to),
        value: U256::from(value),
        logs: Vec::new(),
    }
}

fn chain_with(user: Address) -> Chain<MemoryLedger> {
    let ledger = MemoryLedger::new();
    ledger.insert_user("0", user);
    Chain::new(ledger, 31337, Address::ZERO)
}

fn receipt(tx: &Tx, block: &Block) -> ReceiptBlock {
    ReceiptBlock {
        tx_hash: tx.hash,
        block_hash: block.hash,
        block_number: block.number,
        succeeded: tx.succeeded,
    }
}

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-finalize-{}-{nanos}.db", process::id()))
}

#[test]
fn a_mismatched_receipt_keeps_the_amount_and_finalizes_the_sibling() {
    let path = temp_db();
    let user = address(1);
    let store = Store::open(&path).unwrap();
    store.insert_user("0", &user.to_string(), 0).unwrap();
    let mut chain = Chain::new(store, 31337, Address::ZERO);
    let good = eth(1, user, 5);
    let bad = eth(2, user, 7);
    let paid = Block {
        number: 1,
        hash: hash_number(1),
        parent_hash: [0; 32],
        transactions: vec![good.clone(), bad.clone()],
    };
    chain.import_block(&paid).unwrap();
    let wrong = ReceiptBlock {
        tx_hash: bad.hash,
        block_hash: hash_number(99),
        block_number: 99,
        succeeded: true,
    };
    chain
        .ledger
        .finalize_to(&paid.hash, &[receipt(&good, &paid), wrong])
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "7");
    let good_id = deposit_id(
        31337,
        B256::from(paid.hash),
        B256::from(good.hash),
        ETH_LOG_INDEX,
    );
    let bad_id = deposit_id(
        31337,
        B256::from(paid.hash),
        B256::from(bad.hash),
        ETH_LOG_INDEX,
    );
    assert_eq!(
        chain
            .ledger
            .deposit_state(good_id.as_slice())
            .unwrap()
            .as_deref(),
        Some("finalized")
    );
    assert_eq!(
        chain
            .ledger
            .deposit_state(bad_id.as_slice())
            .unwrap()
            .as_deref(),
        Some("block_mismatch")
    );
    let events = chain.ledger.newest_events(20).unwrap();
    assert!(
        events
            .iter()
            .any(|(_, body)| body.contains("\"kind\":\"error\"") && body.contains("block mismatch"))
    );
    assert_eq!(
        events
            .iter()
            .filter(|(_, body)| body.contains("\"kind\":\"finalized\"")
                && body.contains("\"amount\":\"5\""))
            .count(),
        1
    );
    chain
        .ledger
        .finalize_to(&paid.hash, &[receipt(&good, &paid)])
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "7");
    assert_eq!(
        chain
            .ledger
            .deposit_state(bad_id.as_slice())
            .unwrap()
            .as_deref(),
        Some("block_mismatch")
    );
    assert_eq!(
        chain
            .ledger
            .newest_events(20)
            .unwrap()
            .iter()
            .filter(|(_, body)| body.contains("\"kind\":\"finalized\""))
            .count(),
        1
    );
    drop(chain);
    let _ = fs::remove_file(path);
}

#[test]
fn a_deposit_stays_pending_until_the_finalized_block_is_stored() {
    let user = address(1);
    let mut chain = chain_with(user);
    let first = Block {
        number: 800,
        hash: hash_number(800),
        parent_hash: hash_number(799),
        transactions: vec![eth(800, user, 5)],
    };
    chain.import_block(&first).unwrap();
    chain.ledger.finalize_to(&hash_number(990), &[]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert!(chain.ledger.finalized_cursor().unwrap().is_none());

    let mut parent = first.hash;
    let mut tip = first.clone();
    for number in 801..=1000 {
        let txs = if number == 991 {
            vec![eth(991, user, 7)]
        } else {
            Vec::new()
        };
        let block = Block {
            number,
            hash: hash_number(number),
            parent_hash: parent,
            transactions: txs,
        };
        chain.import_block(&block).unwrap();
        parent = block.hash;
        tip = block;
    }
    let _ = tip;
    chain
        .ledger
        .finalize_to(
            &hash_number(990),
            &[ReceiptBlock {
                tx_hash: hash_number(1800),
                block_hash: hash_number(800),
                block_number: 800,
                succeeded: true,
            }],
        )
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "7");
    assert_eq!(
        chain.ledger.finalized_cursor().unwrap().unwrap().number,
        990
    );
}

#[test]
fn an_empty_block_advances_the_cursor() {
    let user = address(1);
    let mut chain = chain_with(user);
    let empty = Block {
        number: 1,
        hash: hash_number(1),
        parent_hash: [0; 32],
        transactions: Vec::new(),
    };
    chain.import_block(&empty).unwrap();
    chain.ledger.finalize_to(&empty.hash, &[]).unwrap();
    assert_eq!(
        chain.ledger.finalized_cursor().unwrap().unwrap().hash,
        empty.hash
    );
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
}

#[test]
fn finalizing_the_same_block_twice_does_not_credit_twice() {
    let user = address(1);
    let mut chain = chain_with(user);
    let tx = eth(1, user, 5);
    let paid = Block {
        number: 1,
        hash: hash_number(1),
        parent_hash: [0; 32],
        transactions: vec![tx.clone()],
    };
    chain.import_block(&paid).unwrap();
    chain
        .ledger
        .finalize_to(&paid.hash, &[receipt(&tx, &paid)])
        .unwrap();
    chain
        .ledger
        .finalize_to(&paid.hash, &[receipt(&tx, &paid)])
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
}

#[test]
fn a_pending_deposit_survives_reopen() {
    let path = temp_db();
    let user = address(1);
    let store = Store::open(&path).unwrap();
    store.insert_user("0", &user.to_string(), 0).unwrap();
    let mut chain = Chain::new(store, 31337, Address::ZERO);
    let paid = Block {
        number: 1,
        hash: hash_number(1),
        parent_hash: [0; 32],
        transactions: vec![eth(1, user, 5)],
    };
    chain.import_block(&paid).unwrap();
    drop(chain);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.pending("0", "eth").unwrap(), "5");
    assert_eq!(store.balance("0", "eth").unwrap(), "0");
    assert!(store.finalized_cursor().unwrap().is_none());
    drop(store);
    let _ = fs::remove_file(path);
}
