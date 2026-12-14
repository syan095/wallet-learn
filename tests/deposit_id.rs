use alloy_primitives::B256;

use wallet_learn::deposit_id::{ETH_LOG_INDEX, deposit_id};

fn sample() -> (B256, B256) {
    (B256::from([0xAB; 32]), B256::from([0xCD; 32]))
}

#[test]
fn same_inputs_match() {
    let (block, tx) = sample();
    assert_eq!(deposit_id(1, block, tx, 0), deposit_id(1, block, tx, 0));
}

#[test]
fn two_logs_differ() {
    let (block, tx) = sample();
    assert_ne!(deposit_id(1, block, tx, 0), deposit_id(1, block, tx, 1));
}

#[test]
fn another_block_differs() {
    let (_, tx) = sample();
    let block_a = B256::from([0x01; 32]);
    let block_b = B256::from([0x02; 32]);
    assert_ne!(deposit_id(1, block_a, tx, 0), deposit_id(1, block_b, tx, 0));
}

#[test]
fn ether_does_not_share_a_token_log_id() {
    let (block, tx) = sample();
    assert_ne!(
        deposit_id(1, block, tx, ETH_LOG_INDEX),
        deposit_id(1, block, tx, 0)
    );
}
