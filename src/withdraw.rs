use std::collections::HashMap;

use alloy_primitives::{B256, U256, hex::encode};

use crate::{
    ledger::{NEGATIVE_UNWIND, ReceiptBlock, add_amount, sub_amount},
    withdraw_id::{asset_address, withdraw_id},
};

#[derive(Clone)]
pub struct Withdrawal {
    pub id: i64,
    pub user_id: String,
    pub asset: String,
    pub amount: String,
    pub recipient: String,
    pub chain_id: Option<u64>,
    pub block_hash: Option<[u8; 32]>,
    pub block_number: Option<u64>,
    pub tx_hash: Option<[u8; 32]>,
    pub withdraw_id: Option<[u8; 32]>,
    pub status: String,
}

/// Balances and withdrawal rows shared by the memory ledger and SQLite.
///
/// `amount` is the available balance. `pending_withdraw` is reserved and is not
/// part of `amount`. `events` are new user-log lines; `relay` are process-log lines.
#[derive(Clone, Default)]
pub struct WithdrawBooks {
    pub rows: Vec<Withdrawal>,
    pub amount: HashMap<(String, String), String>,
    pub pending_withdraw: HashMap<(String, String), String>,
    pub next_id: i64,
    pub events: Vec<String>,
    pub relay: Vec<String>,
}

#[derive(Clone)]
pub struct SurvivingTx {
    pub tx_hash: [u8; 32],
    pub block_hash: [u8; 32],
    pub block_number: u64,
    pub succeeded: bool,
}

#[derive(Clone)]
pub struct WithdrawMove {
    pub id: i64,
    pub block_hash: [u8; 32],
    pub block_number: u64,
    pub withdraw_id: [u8; 32],
    pub succeeded: bool,
}

/// What to do with withdrawals after the replacement chain is known.
///
/// Computed before the old blocks are removed, and applied only after the new
/// chain is imported.
#[derive(Clone, Default)]
pub struct WithdrawRewind {
    pub cancel: Vec<i64>,
    pub keep: Vec<WithdrawMove>,
}

/// Reserve `amount` from the available balance.
///
/// Zero and any amount above `amount` are rejected with no row and no balance
/// change. `pending_amount` is not an input. On success the value moves into
/// `pending_withdraw` and a `pending_withdraw` row is inserted.
pub fn request(
    books: &mut WithdrawBooks,
    user_id: &str,
    asset: &str,
    amount: &str,
    recipient: &str,
) -> Result<i64, String> {
    if amount_is_zero(amount)? {
        return Err("amount must be greater than zero".into());
    }
    let available = bucket(&books.amount, user_id, asset);
    if greater(amount, &available)? {
        return Err("amount is above the available balance".into());
    }
    let next_amount = sub_amount(&available, amount)?;
    let reserved = bucket(&books.pending_withdraw, user_id, asset);
    let next_reserved = add_amount(&reserved, amount)?;
    put(&mut books.amount, user_id, asset, next_amount);
    put(&mut books.pending_withdraw, user_id, asset, next_reserved);
    books.next_id += 1;
    let id = books.next_id;
    books.rows.push(Withdrawal {
        id,
        user_id: user_id.to_string(),
        asset: asset.to_string(),
        amount: amount.to_string(),
        recipient: recipient.to_string(),
        chain_id: None,
        block_hash: None,
        block_number: None,
        tx_hash: None,
        withdraw_id: None,
        status: "pending_withdraw".into(),
    });
    Ok(id)
}

/// Undo a reserve that never got a transaction hash, and delete the row.
///
/// A row that already has a hash stays. Broadcast failure uses this so a
/// rejected send leaves no history.
pub fn abort_unsent(books: &mut WithdrawBooks, id: i64) -> Result<(), String> {
    let Some(index) = books.rows.iter().position(|row| row.id == id) else {
        return Err("withdrawal is missing".into());
    };
    let row = books.rows[index].clone();
    if row.tx_hash.is_some() || row.status != "pending_withdraw" {
        return Err("withdrawal already has a transaction".into());
    }
    restore(books, &row)?;
    books.rows.remove(index);
    Ok(())
}

/// Store the owner transaction hash and append one `withdraw_requested` line.
pub fn bind_tx(books: &mut WithdrawBooks, id: i64, tx_hash: [u8; 32]) -> Result<(), String> {
    let Some(row) = books.rows.iter_mut().find(|row| row.id == id) else {
        return Err("withdrawal is missing".into());
    };
    if row.status != "pending_withdraw" || row.tx_hash.is_some() {
        return Err("withdrawal already has a transaction".into());
    }
    let recipient = row.recipient.clone();
    let asset = row.asset.clone();
    let amount = row.amount.clone();
    row.tx_hash = Some(tx_hash);
    books.events.push(event(
        "withdraw_requested",
        &recipient,
        &asset,
        &amount,
        Some(&format!("0x{}", encode(tx_hash))),
        None,
    ));
    Ok(())
}

/// Record inclusion for a pending row that matches the transaction hash.
///
/// Success and failure both store `chain_id`, the block, and `withdraw_id`, and
/// leave the status at `pending_withdraw`. A waiting line is written only when
/// the receipt succeeded, and only the first time that id is assigned.
/// `reorg_cancel` rows are not matched, so a later inclusion does not reopen them.
pub fn note_included(
    books: &mut WithdrawBooks,
    chain_id: u64,
    block_hash: [u8; 32],
    block_number: u64,
    txs: &[([u8; 32], bool)],
) -> Result<(), String> {
    for (tx_hash, succeeded) in txs {
        let Some(row) = books.rows.iter_mut().find(|row| {
            row.status == "pending_withdraw"
                && row.tx_hash == Some(*tx_hash)
                && row.withdraw_id.is_none()
        }) else {
            continue;
        };
        let id = identity(row, chain_id, block_hash, *tx_hash)?;
        let recipient = row.recipient.clone();
        let asset = row.asset.clone();
        let amount = row.amount.clone();
        row.chain_id = Some(chain_id);
        row.block_hash = Some(block_hash);
        row.block_number = Some(block_number);
        row.withdraw_id = Some(id);
        let waiting = *succeeded;
        if waiting {
            books.events.push(event(
                "withdraw_waiting",
                &recipient,
                &asset,
                &amount,
                None,
                Some(&format!("0x{}", encode(id))),
            ));
        }
    }
    Ok(())
}

/// Settle withdrawals whose blocks are in this finalized range.
///
/// The books are copied and assigned only after every row succeeds. A matching
/// successful receipt subtracts `pending_withdraw` and marks `finalized` without
/// returning the value to `amount`. A failed receipt takes the cancel path and
/// scanning continues. A reserve smaller than the amount returns an error and
/// leaves the caller's books unchanged. Rows already `finalized` or
/// `failed_cancel` are skipped.
pub fn settle(
    books: &mut WithdrawBooks,
    blocks: &[[u8; 32]],
    receipts: &[ReceiptBlock],
) -> Result<(), String> {
    let mut next = books.clone();
    for row in next.rows.clone() {
        if row.status != "pending_withdraw" {
            continue;
        }
        let Some(block_hash) = row.block_hash else {
            continue;
        };
        if !blocks.contains(&block_hash) {
            continue;
        }
        let Some(tx_hash) = row.tx_hash else {
            continue;
        };
        let Some(block_number) = row.block_number else {
            continue;
        };
        let Some(receipt) = receipts.iter().find(|receipt| {
            receipt.tx_hash == tx_hash
                && receipt.block_hash == block_hash
                && receipt.block_number == block_number
        }) else {
            continue;
        };
        if !receipt.succeeded {
            fail_cancel(&mut next, &row)?;
            continue;
        }
        let reserved = bucket(&next.pending_withdraw, &row.user_id, &row.asset);
        if greater(&row.amount, &reserved)? {
            return Err(format!(
                "withdraw reserve short: tx 0x{} user {} amount {}",
                encode(tx_hash),
                row.user_id,
                row.amount
            ));
        }
        let reduced = sub_amount(&reserved, &row.amount)?;
        put(
            &mut next.pending_withdraw,
            &row.user_id,
            &row.asset,
            reduced,
        );
        let id_text = row.withdraw_id.map(|id| format!("0x{}", encode(id)));
        let stored = next
            .rows
            .iter_mut()
            .find(|item| item.id == row.id)
            .expect("row");
        stored.status = "finalized".into();
        let recipient = row.recipient.clone();
        let asset = row.asset.clone();
        let amount = row.amount.clone();
        next.events.push(event(
            "withdraw_finalized",
            &recipient,
            &asset,
            &amount,
            None,
            id_text.as_deref(),
        ));
        next.relay.push(relay_line("finalized", &row));
    }
    *books = next;
    Ok(())
}

/// Decide cancel or retarget for withdrawals on blocks that are about to drop.
///
/// A `finalized` row on a dropped block, or a cancel that would make
/// `pending_withdraw` negative, returns [`NEGATIVE_UNWIND`] and no plan. A
/// transaction present in `surviving` keeps its reserve and gets a new id for
/// that block. An absent transaction is cancelled. Rows with no transaction
/// hash are left out of the plan.
pub fn plan_rewind(
    books: &WithdrawBooks,
    dropped: &[[u8; 32]],
    surviving: &[SurvivingTx],
) -> Result<WithdrawRewind, String> {
    if books.rows.iter().any(|row| {
        row.status == "finalized" && row.block_hash.is_some_and(|hash| dropped.contains(&hash))
    }) {
        return Err(NEGATIVE_UNWIND.to_string());
    }
    let mut plan = WithdrawRewind::default();
    let mut giving_back: HashMap<(String, String), String> = HashMap::new();
    for row in &books.rows {
        if row.status != "pending_withdraw" {
            continue;
        }
        let Some(block_hash) = row.block_hash else {
            continue;
        };
        if !dropped.contains(&block_hash) {
            continue;
        }
        let Some(tx_hash) = row.tx_hash else {
            continue;
        };
        if let Some(found) = surviving.iter().find(|tx| tx.tx_hash == tx_hash) {
            let id = identity(row, row.chain_id.unwrap_or(0), found.block_hash, tx_hash)?;
            plan.keep.push(WithdrawMove {
                id: row.id,
                block_hash: found.block_hash,
                block_number: found.block_number,
                withdraw_id: id,
                succeeded: found.succeeded,
            });
        } else {
            let key = (row.user_id.clone(), row.asset.clone());
            let current = giving_back.get(&key).cloned().unwrap_or_else(|| "0".into());
            giving_back.insert(key, add_amount(&current, &row.amount)?);
            plan.cancel.push(row.id);
        }
    }
    for ((user_id, asset), back) in giving_back {
        let reserved = bucket(&books.pending_withdraw, &user_id, &asset);
        if greater(&back, &reserved)? {
            return Err(NEGATIVE_UNWIND.to_string());
        }
    }
    Ok(plan)
}

/// Apply a plan from [`plan_rewind`].
///
/// Cancelled rows stay in history as `reorg_cancel` and the reserve returns to
/// `amount`. Kept rows stay `pending_withdraw`, take the new block and id, and
/// write another waiting line when that inclusion succeeded.
pub fn apply_rewind(books: &mut WithdrawBooks, plan: &WithdrawRewind) -> Result<(), String> {
    for id in &plan.cancel {
        let Some(row) = books.rows.iter().find(|row| row.id == *id).cloned() else {
            continue;
        };
        if row.status != "pending_withdraw" {
            continue;
        }
        let tx_text = row.tx_hash.map(|tx| format!("0x{}", encode(tx)));
        restore(books, &row)?;
        let stored = books
            .rows
            .iter_mut()
            .find(|item| item.id == *id)
            .expect("row");
        stored.status = "reorg_cancel".into();
        let recipient = row.recipient.clone();
        let asset = row.asset.clone();
        let amount = row.amount.clone();
        books.events.push(event(
            "withdraw_reorg_cancel",
            &recipient,
            &asset,
            &amount,
            tx_text.as_deref(),
            None,
        ));
        books.relay.push(relay_line("reorg_cancel", &row));
    }
    for kept in &plan.keep {
        let Some(index) = books.rows.iter().position(|row| row.id == kept.id) else {
            continue;
        };
        if books.rows[index].status != "pending_withdraw" {
            continue;
        }
        let recipient = books.rows[index].recipient.clone();
        let asset = books.rows[index].asset.clone();
        let amount = books.rows[index].amount.clone();
        books.rows[index].block_hash = Some(kept.block_hash);
        books.rows[index].block_number = Some(kept.block_number);
        books.rows[index].withdraw_id = Some(kept.withdraw_id);
        if kept.succeeded {
            books.events.push(event(
                "withdraw_waiting",
                &recipient,
                &asset,
                &amount,
                None,
                Some(&format!("0x{}", encode(kept.withdraw_id))),
            ));
        }
    }
    Ok(())
}

/// Return a reserve after a finalized failed receipt and keep the row as `failed_cancel`.
fn fail_cancel(books: &mut WithdrawBooks, row: &Withdrawal) -> Result<(), String> {
    let tx_text = row.tx_hash.map(|tx| format!("0x{}", encode(tx)));
    restore(books, row)?;
    let stored = books
        .rows
        .iter_mut()
        .find(|item| item.id == row.id)
        .expect("row");
    stored.status = "failed_cancel".into();
    let recipient = row.recipient.clone();
    let asset = row.asset.clone();
    let amount = row.amount.clone();
    books.events.push(event(
        "withdraw_failed",
        &recipient,
        &asset,
        &amount,
        tx_text.as_deref(),
        None,
    ));
    books.relay.push(relay_line("failed_cancel", row));
    Ok(())
}

/// Move one row's amount from `pending_withdraw` back to `amount`.
fn restore(books: &mut WithdrawBooks, row: &Withdrawal) -> Result<(), String> {
    let reserved = bucket(&books.pending_withdraw, &row.user_id, &row.asset);
    let next_reserved = sub_amount(&reserved, &row.amount)?;
    let available = bucket(&books.amount, &row.user_id, &row.asset);
    let next_amount = add_amount(&available, &row.amount)?;
    put(
        &mut books.pending_withdraw,
        &row.user_id,
        &row.asset,
        next_reserved,
    );
    put(&mut books.amount, &row.user_id, &row.asset, next_amount);
    Ok(())
}

/// `withdraw_id` for this row at one inclusion.
///
/// ETH uses the zero address. The user id is the integer stored on the row.
fn identity(
    row: &Withdrawal,
    chain_id: u64,
    block_hash: [u8; 32],
    tx_hash: [u8; 32],
) -> Result<[u8; 32], String> {
    let user_id: u64 = row
        .user_id
        .parse()
        .map_err(|_| format!("user id is not an integer: {}", row.user_id))?;
    let amount: U256 = row
        .amount
        .parse()
        .map_err(|_| "amount is not an integer".to_string())?;
    let asset = asset_address(&row.asset)?;
    Ok(withdraw_id(
        chain_id,
        user_id,
        asset,
        amount,
        B256::from(block_hash),
        B256::from(tx_hash),
    )
    .into())
}

fn relay_line(kind: &str, row: &Withdrawal) -> String {
    let tx = row
        .tx_hash
        .map(|tx| format!("0x{}", encode(tx)))
        .unwrap_or_default();
    format!(
        "withdraw {kind}: tx {tx} user {} amount {}",
        row.user_id, row.amount
    )
}

fn event(
    kind: &str,
    user: &str,
    asset: &str,
    amount: &str,
    tx: Option<&str>,
    withdraw_id: Option<&str>,
) -> String {
    let token = if asset == "eth" { "ETH" } else { "TEST" };
    let mut body =
        format!(r#"{{"kind":"{kind}","user":"{user}","token":"{token}","amount":"{amount}""#);
    if let Some(tx) = tx {
        body.push_str(&format!(r#","tx":"{tx}""#));
    }
    if let Some(id) = withdraw_id {
        body.push_str(&format!(r#","withdraw_id":"{id}""#));
    }
    body.push('}');
    body
}

fn bucket(map: &HashMap<(String, String), String>, user_id: &str, asset: &str) -> String {
    map.get(&(user_id.to_string(), asset.to_string()))
        .cloned()
        .unwrap_or_else(|| "0".into())
}

fn put(map: &mut HashMap<(String, String), String>, user_id: &str, asset: &str, amount: String) {
    map.insert((user_id.to_string(), asset.to_string()), amount);
}

fn amount_is_zero(amount: &str) -> Result<bool, String> {
    let value: U256 = amount
        .parse()
        .map_err(|_| "amount is not an integer".to_string())?;
    Ok(value.is_zero())
}

fn greater(left: &str, right: &str) -> Result<bool, String> {
    let left: U256 = left
        .parse()
        .map_err(|_| "amount is not an integer".to_string())?;
    let right: U256 = right
        .parse()
        .map_err(|_| "amount is not an integer".to_string())?;
    Ok(left > right)
}

pub fn parse_amount(amount: &str) -> Result<U256, String> {
    if amount.is_empty() || !amount.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("amount is not an integer".into());
    }
    amount
        .parse()
        .map_err(|_| "amount is not an integer".into())
}
