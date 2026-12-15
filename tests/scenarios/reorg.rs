use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_primitives::{Address, U256, keccak256};

use wallet_learn::{
    chain::{Block, Chain, Log, Tx},
    follow::{FollowError, catch_up},
    ledger::{Ledger, MemoryLedger, ReceiptBlock},
    rpc::Header,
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

fn token_log(index: i64, token: Address, to: Address, amount: u64) -> Log {
    let mut topic_to = [0u8; 32];
    topic_to[12..].copy_from_slice(to.as_slice());
    let mut data = [0u8; 32];
    data[24..].copy_from_slice(&amount.to_be_bytes());
    Log {
        index,
        address: token,
        topics: vec![
            keccak256(b"Transfer(address,address,uint256)").into(),
            [0u8; 32],
            topic_to,
        ],
        data: data.to_vec(),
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

fn chain_with(users: &[(&str, Address)]) -> Chain<MemoryLedger> {
    let ledger = MemoryLedger::new();
    for (id, user) in users {
        ledger.insert_user(id, *user);
    }
    Chain::new(ledger, 31337, address(9))
}

fn header_of(block: &Block) -> Header {
    Header {
        number: block.number,
        hash: block.hash,
        parent_hash: block.parent_hash,
    }
}

fn follow(
    chain: &mut Chain<impl Ledger>,
    head: Block,
    depth: u64,
    canonical: Vec<Block>,
) -> Result<(), FollowError> {
    let blocks = canonical;
    catch_up(
        chain,
        head,
        depth,
        |number| {
            blocks
                .iter()
                .find(|block| block.number == number)
                .cloned()
                .ok_or_else(|| format!("missing block {number}"))
        },
        |hash| {
            blocks
                .iter()
                .find(|block| block.hash == hash)
                .map(header_of)
                .ok_or_else(|| format!("missing header {}", hash[31]))
        },
    )
}

#[test]
fn a_fork_removes_the_dropped_credit_and_keeps_the_ancestor() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 4)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(2, 20, parent.hash, vec![eth(3, user, 6)]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "16");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, hash(20));
}

#[test]
fn the_same_transaction_on_both_branches_is_credited_once() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let shared = eth(7, user, 5);
    let dropped = block(2, 2, parent.hash, vec![shared]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let again = eth(7, user, 5);
    let head = block(2, 20, parent.hash, vec![again]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "15");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
}

#[test]
fn a_different_transaction_replaces_the_dropped_credit() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 5)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(2, 20, parent.hash, vec![eth(3, user, 8)]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "18");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
}

#[test]
fn several_new_transactions_replace_the_dropped_credit() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 5)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(
        2,
        20,
        parent.hash,
        vec![eth(3, user, 1), eth(4, user, 2), eth(5, user, 3)],
    );
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "16");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 4);
}

#[test]
fn credits_on_every_dropped_block_are_removed() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let second = block(2, 2, parent.hash, vec![eth(2, user, 4)]);
    let third = block(3, 3, second.hash, vec![eth(3, user, 6)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&second).unwrap();
    chain.import_block(&third).unwrap();
    let replacement = block(2, 20, parent.hash, vec![eth(4, user, 1)]);
    let head = block(3, 21, replacement.hash, vec![eth(5, user, 2)]);
    follow(&mut chain, head, 64, vec![replacement]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "13");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 3);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, hash(21));
}

#[test]
fn a_gap_rewinds_when_the_next_block_does_not_extend_the_tip() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let first = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let second = block(2, 2, first.hash, vec![eth(2, user, 4)]);
    let third = block(3, 3, second.hash, vec![eth(3, user, 6)]);
    chain.import_block(&first).unwrap();
    chain.import_block(&second).unwrap();
    chain.import_block(&third).unwrap();
    let third_new = block(3, 30, second.hash, vec![]);
    let fourth = block(4, 20, third_new.hash, vec![eth(4, user, 1)]);
    let head = block(5, 21, fourth.hash, vec![eth(5, user, 2)]);
    follow(&mut chain, head, 64, vec![third_new, fourth]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "17");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 4);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 5);
}

#[test]
fn a_saved_shorter_head_rewinds_without_fetching_headers() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let saved = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let tip = block(2, 2, saved.hash, vec![eth(2, user, 4)]);
    chain.import_block(&saved).unwrap();
    chain.import_block(&tip).unwrap();
    catch_up(
        &mut chain,
        saved,
        64,
        |_| panic!("number fetch"),
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, hash(1));
}

#[test]
fn removing_exactly_the_configured_number_of_blocks_succeeds() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let second = block(2, 2, parent.hash, vec![eth(2, user, 4)]);
    let third = block(3, 3, second.hash, vec![eth(3, user, 6)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&second).unwrap();
    chain.import_block(&third).unwrap();
    let middle = block(2, 20, parent.hash, vec![eth(4, user, 1)]);
    let head = block(3, 21, middle.hash, vec![eth(5, user, 2)]);
    follow(&mut chain, head, 2, vec![middle]).unwrap();
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, hash(21));
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "13");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
}

#[test]
fn a_long_new_branch_does_not_count_toward_the_rewind_limit() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 4)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let second = block(2, 20, parent.hash, vec![eth(3, user, 1)]);
    let third = block(3, 21, second.hash, vec![]);
    let fourth = block(4, 22, third.hash, vec![]);
    let head = block(5, 23, fourth.hash, vec![eth(4, user, 2)]);
    follow(&mut chain, head, 2, vec![second, third, fourth]).unwrap();
    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 5);
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "13");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
}

#[test]
fn submitting_the_new_head_again_does_not_credit_twice() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 4)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(2, 20, parent.hash, vec![eth(3, user, 6)]);
    follow(&mut chain, head.clone(), 64, vec![]).unwrap();
    let pending = chain.ledger.pending("0", "eth").unwrap();
    let balance = chain.ledger.balance("0", "eth").unwrap();
    let count = chain.ledger.deposit_count().unwrap();
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), pending);
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), balance);
    assert_eq!(chain.ledger.deposit_count().unwrap(), count);
}

#[test]
fn ether_and_the_test_token_on_a_dropped_block_are_both_removed() {
    let user = address(1);
    let token = address(9);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let mut paid = eth(2, user, 5);
    paid.logs.push(token_log(0, token, user, 7));
    let dropped = block(2, 2, parent.hash, vec![paid]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(2, 20, parent.hash, vec![]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending("0", &token.to_string()).unwrap(), "0");
    assert_eq!(chain.ledger.balance("0", &token.to_string()).unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);
}

#[test]
fn only_the_user_on_the_dropped_block_loses_that_amount() {
    let first = address(1);
    let second = address(2);
    let mut chain = chain_with(&[("0", first), ("1", second)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, first, 10)]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, second, 4)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(2, 20, parent.hash, vec![]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending("1", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.balance("1", "eth").unwrap(), "0");
}

#[test]
fn direct_import_of_a_disconnected_block_leaves_the_ledger() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    chain.import_block(&parent).unwrap();
    let other = block(2, 2, hash(9), vec![eth(2, user, 4)]);
    assert!(chain.import_block(&other).is_err());
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, parent.hash);
}

#[test]
fn a_rewind_that_would_make_a_balance_negative_exits_without_writes() {
    let path = temp_db();
    let user = address(1);
    let store = Store::open(&path).unwrap();
    store.insert_user("0", &user.to_string(), 0).unwrap();
    let mut chain = Chain::new(store, 31337, Address::ZERO);
    let parent = block(1, 1, [0; 32], vec![]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 5)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    chain.ledger.set_pending("0", "eth", "1").unwrap();
    let head = block(2, 20, parent.hash, vec![eth(3, user, 8)]);
    let err = follow(&mut chain, head, 64, vec![]).unwrap_err();
    assert!(err.is_fatal());
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "1");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert!(
        chain
            .ledger
            .newest_events(10)
            .unwrap()
            .iter()
            .any(|(_, body)| body.contains("\"kind\":\"error\""))
    );
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, dropped.hash);
    drop(chain);
    let _ = fs::remove_file(format!("{}-wal", path.display()));
    let _ = fs::remove_file(format!("{}-shm", path.display()));
    let _ = fs::remove_file(path);
}

#[test]
fn one_block_past_the_limit_leaves_the_ledger() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let mut parent = [0; 32];
    let mut tip = [0; 32];
    for number in 1..=4 {
        let next = block(
            number,
            number as u8,
            parent,
            vec![eth(number as u8, user, 1)],
        );
        chain.import_block(&next).unwrap();
        tip = next.hash;
        parent = next.hash;
    }
    let head = block(2, 20, hash(1), vec![eth(9, user, 3)]);
    let err = follow(&mut chain, head, 2, vec![]).unwrap_err();
    assert!(err.is_fatal());
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "4");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, tip);
}

#[test]
fn a_fork_older_than_the_first_saved_block_leaves_the_ledger() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let saved = block(5, 5, hash(4), vec![eth(1, user, 10)]);
    chain.import_block(&saved).unwrap();
    let parent = block(4, 40, hash(3), vec![]);
    let head = block(6, 60, parent.hash, vec![eth(2, user, 4)]);
    let err = follow(&mut chain, head, 64, vec![parent]).unwrap_err();
    assert!(err.is_fatal());
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, saved.hash);
}

#[test]
fn a_shorter_unknown_head_drops_the_blocks_above_the_ancestor() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let first = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let second = block(2, 2, first.hash, vec![eth(2, user, 4)]);
    let third = block(3, 3, second.hash, vec![eth(3, user, 6)]);
    chain.import_block(&first).unwrap();
    chain.import_block(&second).unwrap();
    chain.import_block(&third).unwrap();
    let head = block(2, 20, first.hash, vec![eth(4, user, 1)]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "11");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, hash(20));
}

#[test]
fn a_connected_gap_longer_than_the_rewind_limit_still_imports() {
    let mut chain = chain_with(&[]);
    let first = block(1, 1, [0; 32], vec![]);
    chain.import_block(&first).unwrap();
    let head = block(4, 4, hash(3), vec![]);
    catch_up(
        &mut chain,
        head,
        2,
        |number| match number {
            2 => Ok(block(2, 2, hash(1), vec![])),
            3 => Ok(block(3, 3, hash(2), vec![])),
            other => panic!("unexpected block {other}"),
        },
        |_: [u8; 32]| panic!("header walk"),
    )
    .unwrap();
    assert_eq!(chain.ledger.tip().unwrap().unwrap().number, 4);
}

#[test]
fn a_finalized_ancestor_stays_in_the_available_balance() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![eth(1, user, 10)]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 4)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    chain
        .ledger
        .finalize_to(
            &parent.hash,
            &[ReceiptBlock {
                tx_hash: hash(1),
                block_hash: parent.hash,
                block_number: 1,
                succeeded: true,
            }],
        )
        .unwrap();
    let head = block(2, 20, parent.hash, vec![eth(3, user, 6)]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "6");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
}

#[test]
fn a_finalized_deposit_on_a_dropped_block_stops_the_rewind() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let parent = block(1, 1, [0; 32], vec![]);
    let dropped = block(2, 2, parent.hash, vec![eth(2, user, 5)]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    chain
        .ledger
        .finalize_to(
            &dropped.hash,
            &[ReceiptBlock {
                tx_hash: hash(2),
                block_hash: dropped.hash,
                block_number: 2,
                succeeded: true,
            }],
        )
        .unwrap();
    let head = block(2, 20, parent.hash, vec![eth(3, user, 8)]);
    let err = follow(&mut chain, head, 64, vec![]).unwrap_err();
    assert!(err.is_fatal());
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, dropped.hash);
}

fn payout(byte: u8, succeeded: bool) -> Tx {
    Tx {
        hash: hash(byte),
        from: None,
        succeeded,
        to: Some(address(8)),
        value: U256::ZERO,
        logs: Vec::new(),
    }
}

fn waiting_count(chain: &Chain<MemoryLedger>) -> usize {
    chain
        .ledger
        .withdraw_events()
        .iter()
        .filter(|event| event.contains("\"kind\":\"withdraw_waiting\""))
        .count()
}

#[test]
fn a_missing_withdraw_transaction_is_cancelled_after_the_new_chain_is_imported() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    chain.ledger.set_balance("0", "eth", "5");
    let id = chain
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let paid = payout(4, true);
    chain.ledger.bind_withdraw_tx(id, paid.hash).unwrap();
    let parent = block(1, 1, [0; 32], vec![]);
    let dropped = block(2, 2, parent.hash, vec![paid]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(2, 20, parent.hash, vec![payout(5, true)]);
    follow(&mut chain, head.clone(), 64, vec![]).unwrap();
    let row = chain.ledger.withdrawals().unwrap().remove(0);
    assert_eq!(row.status, "reorg_cancel");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, head.hash);
}

#[test]
fn the_same_withdraw_transaction_keeps_its_reserve_on_the_new_chain() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    chain.ledger.set_balance("0", "eth", "5");
    let id = chain
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let paid = payout(4, true);
    chain.ledger.bind_withdraw_tx(id, paid.hash).unwrap();
    let parent = block(1, 1, [0; 32], vec![]);
    let dropped = block(2, 2, parent.hash, vec![paid.clone()]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let old_id = chain.ledger.withdrawals().unwrap()[0].withdraw_id;
    let waiting = waiting_count(&chain);
    let head = block(2, 20, parent.hash, vec![paid]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    let row = chain.ledger.withdrawals().unwrap().remove(0);
    assert_eq!(row.status, "pending_withdraw");
    assert_ne!(row.withdraw_id, old_id);
    assert_eq!(row.block_hash, Some(hash(20)));
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "2");
    assert_eq!(waiting_count(&chain), waiting + 1);
}

#[test]
fn a_withdraw_without_a_transaction_hash_is_left_alone_by_reorg() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    chain.ledger.set_balance("0", "eth", "5");
    chain
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let parent = block(1, 1, [0; 32], vec![]);
    let dropped = block(2, 2, parent.hash, vec![]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let head = block(2, 20, parent.hash, vec![]);
    follow(&mut chain, head, 64, vec![]).unwrap();
    let row = chain.ledger.withdrawals().unwrap().remove(0);
    assert_eq!(row.status, "pending_withdraw");
    assert!(row.tx_hash.is_none());
    assert!(row.withdraw_id.is_none());
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "2");
}

#[test]
fn a_finalized_withdraw_on_a_dropped_block_stops_the_rewind() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    chain.ledger.set_balance("0", "eth", "5");
    let id = chain
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let paid = payout(4, true);
    chain.ledger.bind_withdraw_tx(id, paid.hash).unwrap();
    let parent = block(1, 1, [0; 32], vec![]);
    let dropped = block(2, 2, parent.hash, vec![paid.clone()]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    chain
        .ledger
        .finalize_to(
            &dropped.hash,
            &[ReceiptBlock {
                tx_hash: paid.hash,
                block_hash: dropped.hash,
                block_number: 2,
                succeeded: true,
            }],
        )
        .unwrap();
    let tip = chain.ledger.tip().unwrap().unwrap().hash;
    let head = block(2, 20, parent.hash, vec![]);
    let err = follow(&mut chain, head, 64, vec![]).unwrap_err();
    assert!(err.is_fatal());
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, tip);
    assert_eq!(chain.ledger.withdrawals().unwrap()[0].status, "finalized");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "0");
}

#[test]
fn a_withdraw_cancel_that_would_make_pending_withdraw_negative_writes_nothing() {
    let path = temp_db();
    let user = address(1);
    let store = Store::open(&path).unwrap();
    store.insert_user("0", &user.to_string(), 0).unwrap();
    store.set_balance("0", "eth", "5").unwrap();
    let id = store
        .request_withdraw("0", "eth", "5", &user.to_string())
        .unwrap();
    let paid = payout(4, true);
    store.bind_withdraw_tx(id, paid.hash).unwrap();
    let mut chain = Chain::new(store, 31337, address(9));
    let parent = block(1, 1, [0; 32], vec![]);
    let dropped = block(2, 2, parent.hash, vec![paid]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE balances SET pending_withdraw = '0'", [])
        .unwrap();
    let tip = chain.ledger.tip().unwrap().unwrap().hash;
    let head = block(2, 20, parent.hash, vec![]);
    let err = follow(&mut chain, head, 64, vec![]).unwrap_err();
    assert!(err.is_fatal());
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, tip);
    assert_eq!(
        chain.ledger.withdrawals().unwrap()[0].status,
        "pending_withdraw"
    );
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "0");
    drop(chain);
    let _ = fs::remove_file(path);
}

#[test]
fn direct_import_of_a_disconnected_block_leaves_withdrawals() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    chain.ledger.set_balance("0", "eth", "5");
    chain
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let parent = block(1, 1, [0; 32], vec![]);
    chain.import_block(&parent).unwrap();
    let other = block(2, 2, hash(9), vec![payout(4, true)]);
    assert!(chain.import_block(&other).is_err());
    assert_eq!(chain.ledger.tip().unwrap().unwrap().hash, parent.hash);
    assert_eq!(
        chain.ledger.withdrawals().unwrap()[0].status,
        "pending_withdraw"
    );
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "2");
}

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-reorg-{}-{nanos}.db", process::id()))
}
