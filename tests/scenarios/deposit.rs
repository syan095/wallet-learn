use alloy_primitives::{Address, U256, keccak256};

use wallet_learn::{
    chain::{Block, Chain, Log, Tx},
    ledger::{Ledger, MemoryLedger, ReceiptBlock},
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

fn chain_with(users: &[(&str, Address)]) -> Chain<MemoryLedger> {
    let ledger = MemoryLedger::new();
    for (id, user) in users {
        ledger.insert_user(id, *user);
    }
    Chain::new(ledger, 31337, address(9))
}

fn block(number: u64, parent: [u8; 32], txs: Vec<Tx>) -> Block {
    Block {
        number,
        hash: hash(number as u8),
        parent_hash: parent,
        transactions: txs,
    }
}

fn finalize_tip(chain: &mut Chain<MemoryLedger>, tip: &Block, blocks: &[&Block]) {
    let mut receipts = Vec::new();
    for block in blocks {
        for tx in &block.transactions {
            receipts.push(ReceiptBlock {
                tx_hash: tx.hash,
                block_hash: block.hash,
                block_number: block.number,
                succeeded: tx.succeeded,
            });
        }
    }
    chain.ledger.finalize_to(&tip.hash, &receipts).unwrap();
}

fn eth_tx(byte: u8, to: Option<Address>, value: u64, succeeded: bool) -> Tx {
    Tx {
        hash: hash(byte),
        from: None,
        succeeded,
        to,
        value: U256::from(value),
        logs: Vec::new(),
    }
}

#[test]
fn import_credits_only_direct_ether_and_the_test_token() {
    let user = address(1);
    let stranger = address(2);
    let token = address(9);
    let other = address(8);
    let mut chain = chain_with(&[("0", user)]);

    let failed = block(1, hash(0), vec![eth_tx(1, Some(user), 5, false)]);
    chain.import_block(&failed).unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 0);

    let mut ignored = eth_tx(2, Some(stranger), 4, true);
    ignored.logs.push(token_log(0, other, user, 7));
    ignored.logs.push(token_log(1, token, user, 0));
    let ignored_block = block(2, failed.hash, vec![ignored]);
    chain.import_block(&ignored_block).unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.balance("0", &token.to_string()).unwrap(), "0");

    let mut paid = eth_tx(3, Some(user), 5, true);
    paid.logs.push(token_log(0, token, user, 7));
    paid.logs.push(token_log(1, token, user, 2));
    let paid_block = block(3, hash(2), vec![paid]);
    chain.import_block(&paid_block).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", &token.to_string()).unwrap(), "9");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.balance("0", &token.to_string()).unwrap(), "0");
    finalize_tip(
        &mut chain,
        &paid_block,
        &[&failed, &ignored_block, &paid_block],
    );
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", &token.to_string()).unwrap(), "9");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending("0", &token.to_string()).unwrap(), "0");
    assert!(
        chain
            .ledger
            .credit_rows()
            .iter()
            .any(|(index, asset, amount)| *index == -1 && asset == "eth" && amount == "5")
    );
    assert!(
        chain
            .ledger
            .credit_rows()
            .iter()
            .any(|(index, asset, amount)| {
                *index == 0 && asset == &token.to_string() && amount == "7"
            })
    );
    assert_eq!(chain.ledger.deposit_count().unwrap(), 3);

    chain.import_block(&paid_block).unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", &token.to_string()).unwrap(), "9");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 3);
    assert_eq!(chain.ledger.scanned_txs().unwrap()[0], hash(3));
}

#[test]
fn consecutive_blocks_credit_several_accounts() {
    let first = address(1);
    let second = address(2);
    let mut chain = chain_with(&[("0", first), ("1", second)]);
    let one = block(1, hash(0), vec![eth_tx(10, Some(first), 5, true)]);
    let two = block(
        2,
        one.hash,
        vec![
            eth_tx(11, Some(second), 3, true),
            eth_tx(12, Some(first), 2, true),
        ],
    );
    chain.import_block(&one).unwrap();
    chain.import_block(&two).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "7");
    assert_eq!(chain.ledger.pending("1", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.balance("1", "eth").unwrap(), "0");
    finalize_tip(&mut chain, &two, &[&one, &two]);
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "7");
    assert_eq!(chain.ledger.balance("1", "eth").unwrap(), "3");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.pending("1", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 3);
    assert_eq!(
        chain.ledger.scanned_txs().unwrap(),
        vec![hash(12), hash(11), hash(10)]
    );
}

#[test]
fn one_block_credits_the_same_account_more_than_once() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let paid = block(
        1,
        hash(0),
        vec![
            eth_tx(10, Some(user), 5, true),
            eth_tx(11, Some(user), 7, true),
        ],
    );
    chain.import_block(&paid).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "12");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    finalize_tip(&mut chain, &paid, &[&paid]);
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "12");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
    assert_eq!(
        chain.ledger.scanned_txs().unwrap(),
        vec![hash(11), hash(10)]
    );
}

#[test]
fn one_block_records_a_repeated_transaction_once() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    chain
        .import_block(&block(
            1,
            hash(0),
            vec![
                eth_tx(10, Some(user), 5, true),
                eth_tx(10, Some(user), 5, true),
            ],
        ))
        .unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    let paid = block(
        1,
        hash(0),
        vec![
            eth_tx(10, Some(user), 5, true),
            eth_tx(10, Some(user), 5, true),
        ],
    );
    finalize_tip(&mut chain, &paid, &[&paid]);
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "5");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 1);
    assert_eq!(
        chain.ledger.scanned_txs().unwrap(),
        vec![hash(10), hash(10)]
    );
}

#[test]
fn two_blocks_credit_the_same_transaction_hash_separately() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    let first = block(1, hash(0), vec![eth_tx(10, Some(user), 5, true)]);
    let second = block(2, first.hash, vec![eth_tx(10, Some(user), 5, true)]);
    chain.import_block(&first).unwrap();
    chain.import_block(&second).unwrap();
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    finalize_tip(&mut chain, &second, &[&first, &second]);
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "10");
    assert_eq!(chain.ledger.pending("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 2);
    assert_eq!(
        chain.ledger.scanned_txs().unwrap(),
        vec![hash(10), hash(10)]
    );
}

#[test]
fn a_zero_amount_is_recorded_and_not_credited() {
    let user = address(1);
    let mut chain = chain_with(&[("0", user)]);
    chain
        .import_block(&block(1, hash(0), vec![eth_tx(10, Some(user), 0, true)]))
        .unwrap();
    assert_eq!(chain.ledger.balance("0", "eth").unwrap(), "0");
    assert_eq!(chain.ledger.deposit_count().unwrap(), 0);
    assert_eq!(chain.ledger.scanned_txs().unwrap(), vec![hash(10)]);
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
