use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use wallet_learn::follow::{ChainBlock, catch_up};
use wallet_learn::store::Store;

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("wallet-scan-{}-{nanos}.db", std::process::id()))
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
    store.apply_block(3, &hash(100), &hashes[..20]).unwrap();
    store.apply_block(4, &hash(101), &[hash(21)]).unwrap();

    let window = store.scanned_txs().unwrap();
    assert_eq!(window.len(), 20);
    assert_eq!(window[0], hash(21));
    assert!(!window.contains(&hash(1)));
    assert_eq!(store.balance("0", "eth").unwrap(), "1");
    assert_eq!(store.tip().unwrap().unwrap().number, 4);

    let empty = store.scanned_txs().unwrap();
    store.apply_block(5, &hash(102), &[]).unwrap();
    assert_eq!(store.scanned_txs().unwrap(), empty);
    assert_eq!(store.tip().unwrap().unwrap().number, 5);
    assert_eq!(store.balance("0", "eth").unwrap(), "1");

    drop(store);
    let _ = fs::remove_file(format!("{}-wal", path.display()));
    let _ = fs::remove_file(format!("{}-shm", path.display()));
    let _ = fs::remove_file(path);
}

fn chain_block(number: u64, txs: &[u8]) -> ChainBlock {
    ChainBlock {
        number,
        hash: hash(200u8.wrapping_add(number as u8)),
        transactions: txs.iter().copied().map(hash).collect(),
    }
}

#[test]
fn catch_up_starts_at_head_fills_gaps_and_leaves_a_higher_tip() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();

    catch_up(&store, chain_block(5, &[10]), |_| panic!("no history")).unwrap();
    let window = store.scanned_txs().unwrap();
    assert_eq!(window, vec![hash(10)]);
    assert!(!window.contains(&hash(9)));
    assert_eq!(store.tip().unwrap().unwrap().number, 5);

    catch_up(&store, chain_block(7, &[12]), |number| match number {
        6 => Ok(chain_block(6, &[11])),
        other => panic!("unexpected block {other}"),
    })
    .unwrap();
    let window = store.scanned_txs().unwrap();
    assert_eq!(window[0], hash(12));
    assert_eq!(window[1], hash(11));
    assert_eq!(store.tip().unwrap().unwrap().number, 7);

    let before = store.scanned_txs().unwrap();
    catch_up(&store, chain_block(8, &[]), |_| {
        panic!("empty head is enough")
    })
    .unwrap();
    assert_eq!(store.scanned_txs().unwrap(), before);
    assert_eq!(store.tip().unwrap().unwrap().number, 8);

    store.apply_block(9, &hash(209), &[]).unwrap();
    let before = store.scanned_txs().unwrap();
    catch_up(&store, chain_block(7, &[1]), |_| panic!("do not walk back")).unwrap();
    assert_eq!(store.tip().unwrap().unwrap().number, 9);
    assert_eq!(store.scanned_txs().unwrap(), before);

    drop(store);
    let _ = fs::remove_file(format!("{}-wal", path.display()));
    let _ = fs::remove_file(format!("{}-shm", path.display()));
    let _ = fs::remove_file(path);
}
