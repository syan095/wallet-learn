use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Mutex, MutexGuard},
};

use alloy_primitives::{Address, U256};

pub struct Tip {
    pub number: u64,
    pub hash: [u8; 32],
}

pub struct Credit {
    pub deposit_id: [u8; 32],
    pub chain_id: u64,
    pub block_hash: [u8; 32],
    pub tx_hash: [u8; 32],
    pub log_index: i64,
    pub user_id: String,
    pub asset: String,
    pub amount: String,
    pub block_number: u64,
    pub payer: Option<Address>,
}

pub struct BlockCommit {
    pub number: u64,
    pub hash: [u8; 32],
    pub parent_hash: [u8; 32],
    pub tx_hashes: Vec<[u8; 32]>,
    pub credits: Vec<Credit>,
}

pub trait Ledger {
    fn tip(&self) -> Result<Option<Tip>, String>;
    fn balance(&self, user_id: &str, asset: &str) -> Result<String, String>;
    fn accounts(&self) -> Result<Vec<(String, Address)>, String>;
    fn commit_block(&self, commit: &BlockCommit) -> Result<(), String>;
    fn parent_hash(&self, hash: &[u8; 32]) -> Result<Option<[u8; 32]>, String>;
    fn deposit_count(&self) -> Result<u64, String>;
    fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, String>;
}

struct MemoryState {
    tip: Option<Tip>,
    parents: HashMap<[u8; 32], [u8; 32]>,
    balances: HashMap<(String, String), String>,
    deposits: HashSet<[u8; 32]>,
    accounts: Vec<(String, Address)>,
    txs: VecDeque<[u8; 32]>,
    credit_rows: Vec<(i64, String, String)>,
}

pub struct MemoryLedger {
    inner: Mutex<MemoryState>,
}

impl MemoryLedger {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(MemoryState {
                tip: None,
                parents: HashMap::new(),
                balances: HashMap::new(),
                deposits: HashSet::new(),
                accounts: Vec::new(),
                txs: VecDeque::new(),
                credit_rows: Vec::new(),
            }),
        }
    }

    pub fn insert_user(&self, id: &str, address: Address) {
        let mut state = self.lock();
        state.accounts.push((id.to_string(), address));
    }

    pub fn credit_rows(&self) -> Vec<(i64, String, String)> {
        self.lock().credit_rows.clone()
    }

    fn lock(&self) -> MutexGuard<'_, MemoryState> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }
}

impl Ledger for MemoryLedger {
    fn tip(&self) -> Result<Option<Tip>, String> {
        Ok(self.lock().tip.as_ref().map(|tip| Tip {
            number: tip.number,
            hash: tip.hash,
        }))
    }

    fn balance(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Ok(self
            .lock()
            .balances
            .get(&(user_id.to_string(), asset.to_string()))
            .cloned()
            .unwrap_or_else(|| "0".to_string()))
    }

    fn accounts(&self) -> Result<Vec<(String, Address)>, String> {
        Ok(self.lock().accounts.clone())
    }

    fn commit_block(&self, commit: &BlockCommit) -> Result<(), String> {
        let mut state = self.lock();
        state.parents.insert(commit.hash, commit.parent_hash);
        for credit in &commit.credits {
            if !state.deposits.insert(credit.deposit_id) {
                continue;
            }
            state.credit_rows.push((
                credit.log_index,
                credit.asset.clone(),
                credit.amount.clone(),
            ));
            let key = (credit.user_id.clone(), credit.asset.clone());
            let current = state
                .balances
                .get(&key)
                .cloned()
                .unwrap_or_else(|| "0".to_string());
            let sum = add_amount(&current, &credit.amount)?;
            state.balances.insert(key, sum);
        }
        for hash in &commit.tx_hashes {
            state.txs.push_back(*hash);
        }
        while state.txs.len() > 20 {
            state.txs.pop_front();
        }
        state.tip = Some(Tip {
            number: commit.number,
            hash: commit.hash,
        });
        Ok(())
    }

    fn parent_hash(&self, hash: &[u8; 32]) -> Result<Option<[u8; 32]>, String> {
        Ok(self.lock().parents.get(hash).copied())
    }

    fn deposit_count(&self) -> Result<u64, String> {
        Ok(u64::try_from(self.lock().deposits.len()).unwrap_or(u64::MAX))
    }

    fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, String> {
        Ok(self.lock().txs.iter().rev().copied().collect())
    }
}

pub(crate) fn add_amount(current: &str, add: &str) -> Result<String, String> {
    let left: U256 = current
        .parse()
        .map_err(|_| "balance is not an integer".to_string())?;
    let right: U256 = add
        .parse()
        .map_err(|_| "amount is not an integer".to_string())?;
    let sum = left
        .checked_add(right)
        .ok_or_else(|| "amount overflow".to_string())?;
    Ok(sum.to_string())
}
