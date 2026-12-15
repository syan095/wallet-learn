use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_primitives::{Address, U256};

use wallet_learn::{
    chain::{Block, Chain, Tx},
    follow::catch_up,
    ledger::{BlockCommit, Ledger, ReceiptBlock},
    store::Store,
};

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-scan-{}-{nanos}.db", process::id()))
}

fn hash(byte: u8) -> [u8; 32] {
    let mut hash = [0u8; 32];
    hash[31] = byte;
    hash
}

#[test]
fn scanned_window_keeps_newest_twenty_and_balance_stays() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    store.set_balance("0", "eth", "1").unwrap();

    let hashes: Vec<[u8; 32]> = (1..=21).map(hash).collect();
    commit(&store, 3, hash(100), &hashes[..20]);
    commit(&store, 4, hash(101), &[hash(21)]);

    let window = store.scanned_txs().unwrap();
    assert_eq!(window.len(), 20);
    assert_eq!(window[0], hash(21));
    assert!(!window.contains(&hash(1)));
    assert_eq!(store.balance("0", "eth").unwrap(), "1");
    assert_eq!(store.tip().unwrap().unwrap().number, 4);

    let empty = store.scanned_txs().unwrap();
    commit(&store, 5, hash(102), &[]);
    assert_eq!(store.scanned_txs().unwrap(), empty);
    assert_eq!(store.tip().unwrap().unwrap().number, 5);
    assert_eq!(store.balance("0", "eth").unwrap(), "1");

    drop(store);
    let _ = fs::remove_file(format!("{}-wal", path.display()));
    let _ = fs::remove_file(format!("{}-shm", path.display()));
    let _ = fs::remove_file(path);
}

fn commit(store: &Store, number: u64, hash: [u8; 32], txs: &[[u8; 32]]) {
    store
        .commit_block(&BlockCommit {
            number,
            hash,
            parent_hash: [0; 32],
            tx_hashes: txs.to_vec(),
            credits: vec![],
            chain_id: 1,
            included: vec![],
        })
        .unwrap();
}

fn chain_block(number: u64, txs: &[u8]) -> Block {
    Block {
        number,
        hash: hash(200u8.wrapping_add(number as u8)),
        parent_hash: if number == 0 {
            [0; 32]
        } else {
            hash(200u8.wrapping_add((number - 1) as u8))
        },
        transactions: txs
            .iter()
            .copied()
            .map(|byte| Tx {
                hash: hash(byte),
                from: None,
                succeeded: true,
                to: None,
                value: U256::ZERO,
                logs: Vec::new(),
            })
            .collect(),
    }
}

#[test]
fn catch_up_starts_at_head_fills_gaps_and_leaves_a_higher_tip() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let mut chain = Chain::new(store, 31337, Address::ZERO);

    catch_up(
        &mut chain,
        chain_block(5, &[10]),
        64,
        |_| panic!("no history"),
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    let window = chain.ledger.scanned_txs().unwrap();
    assert_eq!(window, vec![hash(10)]);
    assert!(!window.contains(&hash(9)));
    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 5);

    catch_up(
        &mut chain,
        chain_block(7, &[12]),
        64,
        |number| match number {
            6 => Ok(chain_block(6, &[11])),
            other => panic!("unexpected block {other}"),
        },
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    let window = chain.ledger.scanned_txs().unwrap();
    assert_eq!(window[0], hash(12));
    assert_eq!(window[1], hash(11));
    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 7);

    let before = chain.ledger.scanned_txs().unwrap();
    catch_up(
        &mut chain,
        chain_block(8, &[]),
        64,
        |_| panic!("empty head is enough"),
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    assert_eq!(chain.ledger.scanned_txs().unwrap(), before);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 8);

    let before = chain.ledger.scanned_txs().unwrap();
    catch_up(
        &mut chain,
        chain_block(7, &[1]),
        64,
        |_| panic!("do not walk back"),
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 7);
    assert_eq!(chain.ledger.scanned_txs().unwrap(), before);

    drop(chain);
    let _ = fs::remove_file(format!("{}-wal", path.display()));
    let _ = fs::remove_file(format!("{}-shm", path.display()));
    let _ = fs::remove_file(path);
}

#[test]
fn finality_waits_until_the_finalized_block_is_imported() {
    let path = temp_db();
    let user = Address::repeat_byte(1);
    let store = Store::open(&path).unwrap();
    store.insert_user("0", &user.to_string(), 0).unwrap();
    let mut chain = Chain::new(store, 31337, Address::ZERO);
    let first = Block {
        number: 1,
        hash: hash(1),
        parent_hash: [0; 32],
        transactions: vec![Tx {
            hash: hash(10),
            from: None,
            succeeded: true,
            to: Some(user),
            value: U256::from(5u64),
            logs: Vec::new(),
        }],
    };
    catch_up(
        &mut chain,
        first.clone(),
        64,
        |_| panic!("no history"),
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    chain.ledger.finalize_to(&hash(9), &[]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert!(chain.ledger.finalized_cursor().unwrap().is_none());

    let second = Block {
        number: 2,
        hash: hash(2),
        parent_hash: first.hash,
        transactions: vec![Tx {
            hash: hash(11),
            from: None,
            succeeded: true,
            to: Some(user),
            value: U256::from(7u64),
            logs: Vec::new(),
        }],
    };
    catch_up(
        &mut chain,
        second,
        64,
        |_| panic!("no history"),
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    chain
        .ledger
        .finalize_to(
            &first.hash,
            &[ReceiptBlock {
                tx_hash: hash(10),
                block_hash: first.hash,
                block_number: 1,
                succeeded: true,
            }],
        )
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "7");
    assert_eq!(
        chain.ledger.finalized_cursor().unwrap().unwrap().hash,
        first.hash
    );
    drop(chain);
    let _ = fs::remove_file(path);
}
