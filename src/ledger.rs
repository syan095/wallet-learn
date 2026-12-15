use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, MutexGuard},
};

use alloy_primitives::{Address, U256, hex::encode};
use tracing::{error, info};

use crate::withdraw::{self, SurvivingTx, WithdrawBooks, WithdrawRewind, Withdrawal};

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

pub struct IncludedTx {
    pub hash: [u8; 32],
    pub succeeded: bool,
}

pub struct BlockCommit {
    pub number: u64,
    pub hash: [u8; 32],
    pub parent_hash: [u8; 32],
    pub chain_id: u64,
    pub tx_hashes: Vec<[u8; 32]>,
    pub included: Vec<IncludedTx>,
    pub credits: Vec<Credit>,
}

pub const NEGATIVE_UNWIND: &str = "unwind would make a balance negative";

pub struct ReceiptBlock {
    pub tx_hash: [u8; 32],
    pub block_hash: [u8; 32],
    pub block_number: u64,
    pub succeeded: bool,
}

pub trait Ledger {
    fn tip(&self) -> Result<Option<Tip>, String>;
    fn balance(&self, user_id: &str, asset: &str) -> Result<String, String>;
    fn pending(&self, user_id: &str, asset: &str) -> Result<String, String>;
    fn accounts(&self) -> Result<Vec<(String, Address)>, String>;
    fn commit_block(&self, commit: &BlockCommit) -> Result<(), String>;
    fn parent_hash(&self, hash: &[u8; 32]) -> Result<Option<[u8; 32]>, String>;
    fn block_number(&self, hash: &[u8; 32]) -> Result<Option<u64>, String>;
    fn min_block_number(&self) -> Result<Option<u64>, String>;
    fn unwind_to(&self, ancestor: &[u8; 32]) -> Result<(), String>;
    fn deposit_count(&self) -> Result<u64, String>;
    fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, String>;
    fn finalize_to(&self, hash: &[u8; 32], receipts: &[ReceiptBlock]) -> Result<(), String>;
    fn finalized_cursor(&self) -> Result<Option<Tip>, String>;
    fn deposit_state(&self, deposit_id: &[u8]) -> Result<Option<String>, String>;
    fn pending_txs_until(&self, hash: &[u8; 32]) -> Result<Vec<[u8; 32]>, String>;
    fn record_error(&self, message: &str) -> Result<(), String>;
    fn pending_withdraw(&self, user_id: &str, asset: &str) -> Result<String, String>;
    fn request_withdraw(
        &self,
        user_id: &str,
        asset: &str,
        amount: &str,
        recipient: &str,
    ) -> Result<i64, String>;
    fn abort_withdraw(&self, id: i64) -> Result<(), String>;
    fn bind_withdraw_tx(&self, id: i64, tx_hash: [u8; 32]) -> Result<(), String>;
    fn plan_withdraw_rewind(
        &self,
        dropped: &[[u8; 32]],
        surviving: &[SurvivingTx],
    ) -> Result<WithdrawRewind, String>;
    fn apply_withdraw_rewind(&self, plan: &WithdrawRewind) -> Result<(), String>;
    fn withdrawals(&self) -> Result<Vec<Withdrawal>, String>;
}

#[derive(Clone)]
struct SavedCredit {
    deposit_id: [u8; 32],
    tx_hash: [u8; 32],
    user_id: String,
    asset: String,
    amount: String,
    block_hash: [u8; 32],
    block_number: u64,
    status: String,
}

struct MemoryState {
    tip: Option<Tip>,
    parents: HashMap<[u8; 32], [u8; 32]>,
    numbers: HashMap<[u8; 32], u64>,
    credits_by_block: HashMap<[u8; 32], Vec<SavedCredit>>,
    balances: HashMap<(String, String), String>,
    pending: HashMap<(String, String), String>,
    deposits: HashMap<[u8; 32], String>,
    accounts: Vec<(String, Address)>,
    txs: VecDeque<[u8; 32]>,
    credit_rows: Vec<(i64, String, String)>,
    finalized: Option<Tip>,
    errors: Vec<String>,
    withdraws: WithdrawBooks,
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
                numbers: HashMap::new(),
                credits_by_block: HashMap::new(),
                balances: HashMap::new(),
                pending: HashMap::new(),
                deposits: HashMap::new(),
                accounts: Vec::new(),
                txs: VecDeque::new(),
                credit_rows: Vec::new(),
                finalized: None,
                errors: Vec::new(),
                withdraws: WithdrawBooks::default(),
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

    pub fn set_balance(&self, user_id: &str, asset: &str, amount: &str) {
        self.lock()
            .balances
            .insert((user_id.to_string(), asset.to_string()), amount.to_string());
    }

    pub fn set_pending(&self, user_id: &str, asset: &str, amount: &str) {
        self.lock()
            .pending
            .insert((user_id.to_string(), asset.to_string()), amount.to_string());
    }

    pub fn withdraw_events(&self) -> Vec<String> {
        self.lock().withdraws.events.clone()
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

    fn pending(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Ok(self
            .lock()
            .pending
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
            if state.deposits.contains_key(&credit.deposit_id) {
                continue;
            }
            state
                .deposits
                .insert(credit.deposit_id, "pending".to_string());
            state.credit_rows.push((
                credit.log_index,
                credit.asset.clone(),
                credit.amount.clone(),
            ));
            let key = (credit.user_id.clone(), credit.asset.clone());
            let current = state
                .pending
                .get(&key)
                .cloned()
                .unwrap_or_else(|| "0".to_string());
            let sum = add_amount(&current, &credit.amount)?;
            state.pending.insert(key, sum);
            state
                .credits_by_block
                .entry(commit.hash)
                .or_default()
                .push(SavedCredit {
                    deposit_id: credit.deposit_id,
                    tx_hash: credit.tx_hash,
                    user_id: credit.user_id.clone(),
                    asset: credit.asset.clone(),
                    amount: credit.amount.clone(),
                    block_hash: credit.block_hash,
                    block_number: credit.block_number,
                    status: "pending".to_string(),
                });
        }
        for hash in &commit.tx_hashes {
            state.txs.push_back(*hash);
        }
        while state.txs.len() > 20 {
            state.txs.pop_front();
        }
        state.numbers.insert(commit.hash, commit.number);
        state.tip = Some(Tip {
            number: commit.number,
            hash: commit.hash,
        });
        let included: Vec<([u8; 32], bool)> = commit
            .included
            .iter()
            .map(|tx| (tx.hash, tx.succeeded))
            .collect();
        withdraw::note_included(
            &mut state.withdraws,
            commit.chain_id,
            commit.hash,
            commit.number,
            &included,
        )?;
        Ok(())
    }

    fn parent_hash(&self, hash: &[u8; 32]) -> Result<Option<[u8; 32]>, String> {
        Ok(self.lock().parents.get(hash).copied())
    }

    fn block_number(&self, hash: &[u8; 32]) -> Result<Option<u64>, String> {
        Ok(self.lock().numbers.get(hash).copied())
    }

    fn min_block_number(&self) -> Result<Option<u64>, String> {
        Ok(self.lock().numbers.values().min().copied())
    }

    fn unwind_to(&self, ancestor: &[u8; 32]) -> Result<(), String> {
        let mut state = self.lock();
        let Some(tip) = state.tip.as_ref().map(|tip| Tip {
            number: tip.number,
            hash: tip.hash,
        }) else {
            return Err("ancestor is not on the saved chain".to_string());
        };
        if tip.hash == *ancestor {
            return Ok(());
        }
        if !state.numbers.contains_key(ancestor) {
            return Err("ancestor is not on the saved chain".to_string());
        }
        let mut hash = tip.hash;
        let mut dropped = Vec::new();
        while hash != *ancestor {
            let Some(parent) = state.parents.get(&hash).copied() else {
                return Err("ancestor is not on the saved chain".to_string());
            };
            dropped.push(hash);
            hash = parent;
        }
        for hash in &dropped {
            if state
                .credits_by_block
                .get(hash)
                .is_some_and(|credits| credits.iter().any(|credit| credit.status == "finalized"))
            {
                state
                    .errors
                    .push("dropped block has a finalized deposit".to_string());
                return Err(NEGATIVE_UNWIND.to_string());
            }
        }
        let mut pending = state.pending.clone();
        for hash in &dropped {
            let Some(credits) = state.credits_by_block.get(hash) else {
                continue;
            };
            for credit in credits {
                if credit.status != "pending" {
                    continue;
                }
                let key = (credit.user_id.clone(), credit.asset.clone());
                let current = pending
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                let next = match sub_amount(&current, &credit.amount) {
                    Ok(next) => next,
                    Err(err) => {
                        state.errors.push(err);
                        return Err(NEGATIVE_UNWIND.to_string());
                    }
                };
                pending.insert(key, next);
            }
        }
        state.pending = pending;
        for hash in &dropped {
            if let Some(credits) = state.credits_by_block.remove(hash) {
                for credit in credits {
                    state.deposits.remove(&credit.deposit_id);
                }
            }
            state.parents.remove(hash);
            state.numbers.remove(hash);
        }
        let number = state.numbers[ancestor];
        state.tip = Some(Tip {
            number,
            hash: *ancestor,
        });
        Ok(())
    }

    fn deposit_count(&self) -> Result<u64, String> {
        Ok(u64::try_from(self.lock().deposits.len()).unwrap_or(u64::MAX))
    }

    fn scanned_txs(&self) -> Result<Vec<[u8; 32]>, String> {
        Ok(self.lock().txs.iter().rev().copied().collect())
    }

    fn finalize_to(&self, hash: &[u8; 32], receipts: &[ReceiptBlock]) -> Result<(), String> {
        let Some((number, blocks)) = blocks_through(self, hash)? else {
            return Ok(());
        };
        let mut state = self.lock();
        let mut pending = state.pending.clone();
        let mut balances = state.balances.clone();
        let mut credits_by_block = state.credits_by_block.clone();
        let mut deposits = state.deposits.clone();
        let mut errors = Vec::new();
        for block in &blocks {
            let Some(credits) = credits_by_block.get_mut(block) else {
                continue;
            };
            for credit in credits.iter_mut() {
                if credit.status != "pending" {
                    continue;
                }
                let matched = receipts.iter().any(|receipt| {
                    receipt.tx_hash == credit.tx_hash
                        && receipt.block_hash == credit.block_hash
                        && receipt.block_number == credit.block_number
                });
                if !matched {
                    credit.status = "block_mismatch".to_string();
                    deposits.insert(credit.deposit_id, "block_mismatch".to_string());
                    let message =
                        format!("deposit block mismatch: 0x{}", encode(credit.deposit_id));
                    error!("{message}");
                    errors.push(message);
                    continue;
                }
                let key = (credit.user_id.clone(), credit.asset.clone());
                let current = pending
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                let next = match sub_amount(&current, &credit.amount) {
                    Ok(next) => next,
                    Err(err) => {
                        state.errors.push(err);
                        return Err(NEGATIVE_UNWIND.to_string());
                    }
                };
                pending.insert(key.clone(), next);
                let current = balances
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| "0".to_string());
                let sum = add_amount(&current, &credit.amount)?;
                balances.insert(key, sum);
                credit.status = "finalized".to_string();
                deposits.insert(credit.deposit_id, "finalized".to_string());
            }
        }
        let mut books = state.withdraws.clone();
        books.amount = balances.clone();
        withdraw::settle(&mut books, &blocks, receipts)?;
        for line in &books.relay {
            info!("{line}");
        }
        books.relay.clear();
        balances = books.amount.clone();
        state.pending = pending;
        state.balances = balances;
        state.credits_by_block = credits_by_block;
        state.deposits = deposits;
        state.errors.extend(errors);
        state.withdraws = books;
        state.finalized = Some(Tip {
            number,
            hash: *hash,
        });
        Ok(())
    }

    fn finalized_cursor(&self) -> Result<Option<Tip>, String> {
        Ok(self.lock().finalized.as_ref().map(|tip| Tip {
            number: tip.number,
            hash: tip.hash,
        }))
    }

    fn deposit_state(&self, deposit_id: &[u8]) -> Result<Option<String>, String> {
        let id: [u8; 32] = deposit_id
            .try_into()
            .map_err(|_| "deposit id is not 32 bytes".to_string())?;
        Ok(self.lock().deposits.get(&id).cloned())
    }

    fn pending_txs_until(&self, hash: &[u8; 32]) -> Result<Vec<[u8; 32]>, String> {
        let Some((_, blocks)) = blocks_through(self, hash)? else {
            return Ok(Vec::new());
        };
        let state = self.lock();
        let mut txs = Vec::new();
        for block in &blocks {
            let Some(credits) = state.credits_by_block.get(block) else {
                continue;
            };
            for credit in credits {
                if credit.status == "pending" && !txs.contains(&credit.tx_hash) {
                    txs.push(credit.tx_hash);
                }
            }
        }
        for row in &state.withdraws.rows {
            if row.status == "pending_withdraw"
                && row.block_hash.is_some_and(|hash| blocks.contains(&hash))
                && let Some(tx_hash) = row.tx_hash
                && !txs.contains(&tx_hash)
            {
                txs.push(tx_hash);
            }
        }
        Ok(txs)
    }

    fn record_error(&self, message: &str) -> Result<(), String> {
        error!("{message}");
        let mut state = self.lock();
        state.errors.push(message.to_string());
        state
            .withdraws
            .events
            .push(format!(r#"{{"kind":"error","message":"{message}"}}"#));
        Ok(())
    }

    fn pending_withdraw(&self, user_id: &str, asset: &str) -> Result<String, String> {
        Ok(self
            .lock()
            .withdraws
            .pending_withdraw
            .get(&(user_id.to_string(), asset.to_string()))
            .cloned()
            .unwrap_or_else(|| "0".to_string()))
    }

    fn request_withdraw(
        &self,
        user_id: &str,
        asset: &str,
        amount: &str,
        recipient: &str,
    ) -> Result<i64, String> {
        let mut state = self.lock();
        state.withdraws.amount = state.balances.clone();
        let id = withdraw::request(&mut state.withdraws, user_id, asset, amount, recipient)?;
        state.balances = state.withdraws.amount.clone();
        Ok(id)
    }

    fn abort_withdraw(&self, id: i64) -> Result<(), String> {
        let mut state = self.lock();
        state.withdraws.amount = state.balances.clone();
        withdraw::abort_unsent(&mut state.withdraws, id)?;
        state.balances = state.withdraws.amount.clone();
        Ok(())
    }

    fn bind_withdraw_tx(&self, id: i64, tx_hash: [u8; 32]) -> Result<(), String> {
        let mut state = self.lock();
        withdraw::bind_tx(&mut state.withdraws, id, tx_hash)
    }

    fn plan_withdraw_rewind(
        &self,
        dropped: &[[u8; 32]],
        surviving: &[SurvivingTx],
    ) -> Result<WithdrawRewind, String> {
        withdraw::plan_rewind(&self.lock().withdraws, dropped, surviving)
    }

    fn apply_withdraw_rewind(&self, plan: &WithdrawRewind) -> Result<(), String> {
        let mut state = self.lock();
        state.withdraws.amount = state.balances.clone();
        withdraw::apply_rewind(&mut state.withdraws, plan)?;
        for line in &state.withdraws.relay {
            info!("{line}");
        }
        state.withdraws.relay.clear();
        state.balances = state.withdraws.amount.clone();
        Ok(())
    }

    fn withdrawals(&self) -> Result<Vec<Withdrawal>, String> {
        Ok(self.lock().withdraws.rows.clone())
    }
}

pub(crate) fn blocks_through(
    ledger: &impl Ledger,
    finalized: &[u8; 32],
) -> Result<Option<(u64, Vec<[u8; 32]>)>, String> {
    let Some(number) = ledger.block_number(finalized)? else {
        return Ok(None);
    };
    let cursor = ledger.finalized_cursor()?;
    if let Some(cursor) = &cursor {
        if cursor.hash == *finalized || cursor.number > number {
            return Ok(None);
        }
    }
    let mut reversed = Vec::new();
    let mut current = *finalized;
    loop {
        reversed.push(current);
        let Some(parent) = ledger.parent_hash(&current)? else {
            return Ok(None);
        };
        if let Some(cursor) = &cursor {
            if parent == cursor.hash {
                break;
            }
            match ledger.block_number(&parent)? {
                Some(parent_number) if parent_number >= cursor.number => {}
                _ => return Ok(None),
            }
        } else if ledger.block_number(&parent)?.is_none() {
            break;
        }
        current = parent;
        if reversed.len() > 1_000_000 {
            return Err("finalized walk is too long".to_string());
        }
    }
    reversed.reverse();
    Ok(Some((number, reversed)))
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

pub(crate) fn sub_amount(current: &str, sub: &str) -> Result<String, String> {
    let left: U256 = current
        .parse()
        .map_err(|_| "balance is not an integer".to_string())?;
    let right: U256 = sub
        .parse()
        .map_err(|_| "amount is not an integer".to_string())?;
    let next = left
        .checked_sub(right)
        .ok_or_else(|| NEGATIVE_UNWIND.to_string())?;
    Ok(next.to_string())
}
