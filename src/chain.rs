use std::fmt::{Display, Formatter, Result as FmtResult};

use alloy_primitives::{Address, B256, U256, hex::encode, keccak256};
use tracing::info;

use crate::{
    deposit_id::{ETH_LOG_INDEX, deposit_id},
    ledger::{BlockCommit, Credit, IncludedTx, Ledger, NEGATIVE_UNWIND},
};

#[derive(Clone)]
pub struct Block {
    pub number: u64,
    pub hash: [u8; 32],
    pub parent_hash: [u8; 32],
    pub transactions: Vec<Tx>,
}

#[derive(Clone)]
pub struct Tx {
    pub hash: [u8; 32],
    pub from: Option<Address>,
    pub succeeded: bool,
    pub to: Option<Address>,
    pub value: U256,
    pub logs: Vec<Log>,
}

#[derive(Clone)]
pub struct Log {
    pub index: i64,
    pub address: Address,
    pub topics: Vec<[u8; 32]>,
    pub data: Vec<u8>,
}

pub struct Chain<S> {
    pub ledger: S,
    pub chain_id: u64,
    token: Address,
}

#[derive(Debug)]
pub enum ChainError {
    Disconnected,
    Negative,
    Ledger(String),
}

impl Display for ChainError {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Self::Disconnected => write!(f, "block does not extend the tip"),
            Self::Negative => write!(f, "{NEGATIVE_UNWIND}"),
            Self::Ledger(err) => write!(f, "{err}"),
        }
    }
}

impl<S: Ledger> Chain<S> {
    pub fn new(ledger: S, chain_id: u64, token: Address) -> Self {
        Self {
            ledger,
            chain_id,
            token,
        }
    }

    pub fn import_block(&mut self, block: &Block) -> Result<(), ChainError> {
        let tip = self.ledger.tip().map_err(ChainError::Ledger)?;
        if let Some(tip) = tip {
            if tip.hash == block.hash && tip.number == block.number {
                return Ok(());
            }
            if block.parent_hash != tip.hash {
                return Err(ChainError::Disconnected);
            }
        }
        let accounts = self.ledger.accounts().map_err(ChainError::Ledger)?;
        let credits = credits_in(block, self.chain_id, self.token, &accounts);
        let commit = BlockCommit {
            number: block.number,
            hash: block.hash,
            parent_hash: block.parent_hash,
            chain_id: self.chain_id,
            tx_hashes: block.transactions.iter().map(|tx| tx.hash).collect(),
            included: block
                .transactions
                .iter()
                .map(|tx| IncludedTx {
                    hash: tx.hash,
                    succeeded: tx.succeeded,
                })
                .collect(),
            credits,
        };
        self.ledger
            .commit_block(&commit)
            .map_err(ChainError::Ledger)?;
        info!(
            block = block.number,
            hash = %format!("0x{}", encode(block.hash)),
            credits = commit.credits.len(),
            "imported block"
        );
        for credit in &commit.credits {
            info!(
                tx = %format!("0x{}", encode(credit.tx_hash)),
                user = %credit.user_id,
                asset = %credit.asset,
                amount = %credit.amount,
                "credited"
            );
        }
        Ok(())
    }

    pub fn unwind(&mut self, to: &[u8; 32]) -> Result<(), ChainError> {
        match self.ledger.unwind_to(to) {
            Ok(()) => Ok(()),
            Err(err) if err == NEGATIVE_UNWIND => Err(ChainError::Negative),
            Err(err) => Err(ChainError::Ledger(err)),
        }
    }
}

fn credits_in(
    block: &Block,
    chain_id: u64,
    token: Address,
    accounts: &[(String, Address)],
) -> Vec<Credit> {
    let mut credits = Vec::new();
    for tx in &block.transactions {
        if !tx.succeeded {
            continue;
        }
        if let Some(to) = tx.to {
            if tx.value > U256::ZERO {
                push_credit(
                    &mut credits,
                    accounts,
                    chain_id,
                    block,
                    tx.hash,
                    tx.from,
                    ETH_LOG_INDEX,
                    to,
                    "eth",
                    tx.value,
                );
            }
        }
        for log in &tx.logs {
            if log.address != token {
                continue;
            }
            let Some(to) = transfer_to(log) else {
                continue;
            };
            let Some(amount) = transfer_amount(log) else {
                continue;
            };
            if amount.is_zero() {
                continue;
            }
            push_credit(
                &mut credits,
                accounts,
                chain_id,
                block,
                tx.hash,
                tx.from,
                log.index,
                to,
                &token.to_string(),
                amount,
            );
        }
    }
    credits
}

fn push_credit(
    credits: &mut Vec<Credit>,
    accounts: &[(String, Address)],
    chain_id: u64,
    block: &Block,
    tx_hash: [u8; 32],
    payer: Option<Address>,
    log_index: i64,
    to: Address,
    asset: &str,
    amount: U256,
) {
    let Some(user_id) = accounts
        .iter()
        .find(|(_, address)| *address == to)
        .map(|(id, _)| id.clone())
    else {
        return;
    };
    let id = deposit_id(
        chain_id,
        B256::from(block.hash),
        B256::from(tx_hash),
        log_index,
    );
    credits.push(Credit {
        deposit_id: id.into(),
        chain_id,
        block_hash: block.hash,
        tx_hash,
        log_index,
        user_id,
        asset: asset.to_string(),
        amount: amount.to_string(),
        block_number: block.number,
        payer,
    });
}

fn transfer_to(log: &Log) -> Option<Address> {
    let topic: [u8; 32] = keccak256(b"Transfer(address,address,uint256)").into();
    if log.topics.first() != Some(&topic) || log.topics.len() < 3 {
        return None;
    }
    Some(Address::from_slice(&log.topics[2][12..]))
}

fn transfer_amount(log: &Log) -> Option<U256> {
    if log.data.len() < 32 {
        return None;
    }
    Some(U256::from_be_slice(&log.data[..32]))
}
