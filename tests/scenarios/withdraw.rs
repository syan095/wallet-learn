use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_primitives::{Address, B256, U256};

use wallet_learn::{
    chain::{Block, Chain, Tx},
    ledger::{BlockCommit, IncludedTx, Ledger, MemoryLedger, ReceiptBlock},
    store::Store,
    withdraw_id::withdraw_id,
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

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-withdraw-{}-{nanos}.db", process::id()))
}

fn chain_with(amount: &str, pending: &str) -> Chain<MemoryLedger> {
    let ledger = MemoryLedger::new();
    ledger.set_balance("0", "eth", amount);
    ledger.set_pending("0", "eth", pending);
    Chain::new(ledger, 31337, address(9))
}

fn tx(byte: u8, succeeded: bool) -> Tx {
    Tx {
        hash: hash(byte),
        from: None,
        succeeded,
        to: Some(address(8)),
        value: U256::ZERO,
        logs: Vec::new(),
    }
}

fn block(number: u64, parent: [u8; 32], txs: Vec<Tx>) -> Block {
    Block {
        number,
        hash: hash(number as u8),
        parent_hash: parent,
        transactions: txs,
    }
}

fn receipt(tx: &Tx, block: &Block) -> ReceiptBlock {
    ReceiptBlock {
        tx_hash: tx.hash,
        block_hash: block.hash,
        block_number: block.number,
        succeeded: tx.succeeded,
    }
}

fn kinds(events: &[String], kind: &str) -> usize {
    events
        .iter()
        .filter(|event| event.contains(&format!("\"kind\":\"{kind}\"")))
        .count()
}

#[test]
fn the_same_inputs_keep_one_id_and_a_different_chain_or_block_changes_it() {
    let asset = Address::ZERO;
    let amount = U256::from(5u64);
    let block_hash = B256::from(hash(1));
    let tx_hash = B256::from(hash(2));
    let first = withdraw_id(31337, 0, asset, amount, block_hash, tx_hash);
    let second = withdraw_id(31337, 0, asset, amount, block_hash, tx_hash);
    assert_eq!(first, second);
    assert_ne!(first, withdraw_id(1, 0, asset, amount, block_hash, tx_hash));
    assert_ne!(
        first,
        withdraw_id(31337, 0, asset, amount, B256::from(hash(9)), tx_hash)
    );
    assert_eq!(
        withdraw_id(31337, 0, Address::ZERO, amount, block_hash, tx_hash),
        first
    );
}

#[test]
fn only_the_available_balance_can_be_reserved() {
    let cases: Vec<Box<dyn Ledger>> = vec![
        {
            let ledger = MemoryLedger::new();
            ledger.set_balance("0", "eth", "5");
            ledger.set_pending("0", "eth", "10");
            Box::new(ledger)
        },
        {
            let path = temp_db();
            let store = Store::open(&path).unwrap();
            store.set_balance("0", "eth", "5").unwrap();
            store.set_pending("0", "eth", "10").unwrap();
            Box::new(store)
        },
    ];
    for ledger in cases {
        assert!(ledger.request_withdraw("0", "eth", "6", "0xabc").is_err());
        assert!(ledger.withdrawals().unwrap().is_empty());
        assert_eq!(ledger.balance("0", "eth").unwrap(), "5");
        assert_eq!(ledger.pending("0", "eth").unwrap(), "10");
        assert_eq!(ledger.pending_withdraw("0", "eth").unwrap(), "0");

        assert!(ledger.request_withdraw("0", "eth", "0", "0xabc").is_err());
        assert!(ledger.withdrawals().unwrap().is_empty());

        let id = ledger.request_withdraw("0", "eth", "5", "0xabc").unwrap();
        assert_eq!(ledger.balance("0", "eth").unwrap(), "0");
        assert_eq!(ledger.pending("0", "eth").unwrap(), "10");
        assert_eq!(ledger.pending_withdraw("0", "eth").unwrap(), "5");
        let row = &ledger.withdrawals().unwrap()[0];
        assert_eq!(row.id, id);
        assert_eq!(row.status, "pending_withdraw");
        assert_eq!(row.amount, "5");
        assert_eq!(row.recipient, "0xabc");
        assert!(row.tx_hash.is_none());
        assert!(row.withdraw_id.is_none());
    }
}

#[test]
fn pending_amount_is_not_withdrawable_and_a_failed_broadcast_restores() {
    let memory = MemoryLedger::new();
    memory.set_balance("0", "eth", "0");
    memory.set_pending("0", "eth", "5");
    assert!(memory.request_withdraw("0", "eth", "5", "0xabc").is_err());
    assert_eq!(memory.balance("0", "eth").unwrap(), "0");
    assert_eq!(memory.pending("0", "eth").unwrap(), "5");
    assert_eq!(memory.pending_withdraw("0", "eth").unwrap(), "0");

    let path = temp_db();
    let store = Store::open(&path).unwrap();
    store.set_balance("0", "eth", "5").unwrap();
    let id = store.request_withdraw("0", "eth", "2", "0xabc").unwrap();
    store.abort_withdraw(id).unwrap();
    assert_eq!(store.balance("0", "eth").unwrap(), "5");
    assert_eq!(store.pending_withdraw("0", "eth").unwrap(), "0");
    assert!(store.withdrawals().unwrap().is_empty());
    drop(store);
    let _ = fs::remove_file(path);

    let memory = MemoryLedger::new();
    memory.set_balance("0", "eth", "5");
    let id = memory.request_withdraw("0", "eth", "2", "0xabc").unwrap();
    memory.abort_withdraw(id).unwrap();
    assert_eq!(memory.balance("0", "eth").unwrap(), "5");
    assert_eq!(memory.pending_withdraw("0", "eth").unwrap(), "0");
    assert!(memory.withdrawals().unwrap().is_empty());
}

#[test]
fn inclusion_records_the_id_and_waits_only_when_the_receipt_succeeds() {
    let user = address(1);
    let mut chain = chain_with("5", "10");
    let id = chain
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let paid = tx(4, true);
    chain.ledger.bind_withdraw_tx(id, paid.hash).unwrap();
    let paid_block = block(1, [0; 32], vec![paid.clone()]);
    chain.import_block(&paid_block).unwrap();
    let row = chain.ledger.withdrawals().unwrap().remove(0);
    assert_eq!(row.status, "pending_withdraw");
    assert_eq!(row.chain_id, Some(31337));
    assert_eq!(row.block_hash, Some(paid_block.hash));
    let expected = withdraw_id(
        31337,
        0,
        Address::ZERO,
        U256::from(2u64),
        B256::from(paid_block.hash),
        B256::from(paid.hash),
    );
    assert_eq!(row.withdraw_id, Some(expected.into()));
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "2");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "3");
    assert_eq!(
        kinds(&chain.ledger.withdraw_events(), "withdraw_waiting"),
        1
    );
    chain
        .ledger
        .commit_block(&BlockCommit {
            number: paid_block.number,
            hash: paid_block.hash,
            parent_hash: paid_block.parent_hash,
            chain_id: 31337,
            tx_hashes: vec![paid.hash],
            included: vec![IncludedTx {
                hash: paid.hash,
                succeeded: true,
            }],
            credits: vec![],
        })
        .unwrap();
    assert_eq!(
        kinds(&chain.ledger.withdraw_events(), "withdraw_waiting"),
        1
    );
    assert_eq!(
        kinds(&chain.ledger.withdraw_events(), "withdraw_requested"),
        1
    );

    let mut failed = chain_with("5", "0");
    let id = failed
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let bad = tx(6, false);
    failed.ledger.bind_withdraw_tx(id, bad.hash).unwrap();
    let bad_block = block(1, [0; 32], vec![bad]);
    failed.import_block(&bad_block).unwrap();
    let row = failed.ledger.withdrawals().unwrap().remove(0);
    assert_eq!(row.status, "pending_withdraw");
    assert!(row.withdraw_id.is_some());
    assert_eq!(row.block_hash, Some(bad_block.hash));
    assert_eq!(failed.ledger.pending_withdraw("0", "eth").unwrap(), "2");
    assert_eq!(
        kinds(&failed.ledger.withdraw_events(), "withdraw_waiting"),
        0
    );
}

#[test]
fn finality_settles_a_success_cancels_a_failure_and_stops_on_a_short_reserve() {
    let user = address(1);
    let mut chain = chain_with("5", "0");
    let id = chain
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let paid = tx(4, true);
    chain.ledger.bind_withdraw_tx(id, paid.hash).unwrap();
    let paid_block = block(1, [0; 32], vec![paid.clone()]);
    chain.import_block(&paid_block).unwrap();
    chain
        .ledger
        .finalize_to(&paid_block.hash, &[receipt(&paid, &paid_block)])
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.withdrawals().unwrap()[0].status, "finalized");
    chain
        .ledger
        .finalize_to(&paid_block.hash, &[receipt(&paid, &paid_block)])
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "0");
    let events = chain.ledger.withdraw_events();
    assert_eq!(kinds(&events, "withdraw_requested"), 1);
    assert_eq!(kinds(&events, "withdraw_waiting"), 1);
    assert_eq!(kinds(&events, "withdraw_finalized"), 1);

    let mut failed = chain_with("5", "0");
    let id = failed
        .ledger
        .request_withdraw("0", "eth", "2", &user.to_string())
        .unwrap();
    let bad = tx(6, false);
    failed.ledger.bind_withdraw_tx(id, bad.hash).unwrap();
    let bad_block = block(1, [0; 32], vec![bad.clone()]);
    failed.import_block(&bad_block).unwrap();
    failed
        .ledger
        .finalize_to(&bad_block.hash, &[receipt(&bad, &bad_block)])
        .unwrap();
    assert_eq!(failed.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(failed.ledger.pending_withdraw("0", "eth").unwrap(), "0");
    assert_eq!(
        failed.ledger.withdrawals().unwrap()[0].status,
        "failed_cancel"
    );
    failed
        .ledger
        .finalize_to(&bad_block.hash, &[receipt(&bad, &bad_block)])
        .unwrap();
    assert_eq!(failed.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(
        failed.ledger.withdrawals().unwrap()[0].status,
        "failed_cancel"
    );
    assert_eq!(
        kinds(&failed.ledger.withdraw_events(), "withdraw_failed"),
        1
    );

    let path = temp_db();
    let store = Store::open(&path).unwrap();
    store.set_balance("0", "eth", "5").unwrap();
    let id = store
        .request_withdraw("0", "eth", "5", &user.to_string())
        .unwrap();
    let short = tx(8, true);
    store.bind_withdraw_tx(id, short.hash).unwrap();
    let short_block = block(1, [0; 32], vec![short.clone()]);
    let mut chain = Chain::new(store, 31337, address(9));
    chain.import_block(&short_block).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE balances SET pending_withdraw = '1'", [])
        .unwrap();
    let err = chain
        .ledger
        .finalize_to(&short_block.hash, &[receipt(&short, &short_block)])
        .unwrap_err();
    assert!(
        err.contains("unwind would make a balance negative")
            || err.contains("withdraw reserve short")
    );
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "1");
    assert_eq!(
        chain.ledger.withdrawals().unwrap()[0].status,
        "pending_withdraw"
    );
    drop(chain);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.pending_withdraw("0", "eth").unwrap(), "1");
    assert_eq!(reopened.balance("0", "eth").unwrap(), "0");
    assert_eq!(
        reopened.withdrawals().unwrap()[0].status,
        "pending_withdraw"
    );
    drop(reopened);
    let _ = fs::remove_file(path);
}

#[test]
fn a_reserved_withdrawal_survives_reopen() {
    let path = temp_db();
    let store = Store::open(&path).unwrap();
    store.set_balance("0", "eth", "5").unwrap();
    let id = store.request_withdraw("0", "eth", "2", "0xabc").unwrap();
    store.bind_withdraw_tx(id, hash(4)).unwrap();
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.balance("0", "eth").unwrap(), "3");
    assert_eq!(reopened.pending_withdraw("0", "eth").unwrap(), "2");
    let row = reopened.withdrawals().unwrap().remove(0);
    assert_eq!(row.status, "pending_withdraw");
    assert_eq!(row.tx_hash, Some(hash(4)));
    assert!(row.withdraw_id.is_none());
    drop(reopened);
    let _ = fs::remove_file(path);
}

#[test]
fn a_reorg_cancel_is_not_retried_when_the_same_transaction_is_mined_later() {
    let user = address(1);
    let mut chain = chain_with("10", "0");
    let id = chain
        .ledger
        .request_withdraw("0", "eth", "4", &user.to_string())
        .unwrap();
    let paid = tx(4, true);
    chain.ledger.bind_withdraw_tx(id, paid.hash).unwrap();
    let parent = block(1, [0; 32], vec![]);
    let dropped = block(2, parent.hash, vec![paid.clone()]);
    chain.import_block(&parent).unwrap();
    chain.import_block(&dropped).unwrap();
    let mut replacement = block(2, parent.hash, vec![]);
    replacement.hash = hash(20);
    wallet_learn::follow::catch_up(
        &mut chain,
        replacement.clone(),
        64,
        |_| Err("missing".into()),
        |_| Err("missing".into()),
    )
    .unwrap();
    assert_eq!(
        chain.ledger.withdrawals().unwrap()[0].status,
        "reorg_cancel"
    );
    let kept_id = chain.ledger.withdrawals().unwrap()[0].withdraw_id;
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "0");
    let later = block(3, replacement.hash, vec![paid]);
    chain.import_block(&later).unwrap();
    assert_eq!(chain.ledger.withdrawals().unwrap().len(), 1);
    assert_eq!(
        chain.ledger.withdrawals().unwrap()[0].status,
        "reorg_cancel"
    );
    assert_eq!(chain.ledger.withdrawals().unwrap()[0].withdraw_id, kept_id);
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.pending_withdraw("0", "eth").unwrap(), "0");
}
