use std::{sync::Arc, thread, time::Duration};

use alloy_consensus::{SignableTransaction, TxEip1559};
use alloy_eips::eip2718::Encodable2718;
use alloy_primitives::{Address, Bytes, TxKind, U256, hex::encode};
use alloy_signer::SignerSync;
use serde_json::{Value, from_slice, json};
use tiny_http::{Header, Method, Response, Server, StatusCode};

use crate::{
    rpc::{self, parse_quantity},
    signer::external_signer,
    store::Store,
};

pub const WALLET_URL: &str = "http://127.0.0.1:4174";

pub fn below_balance(amount: &str, balance: &str) -> bool {
    if amount.is_empty()
        || balance.is_empty()
        || !amount.bytes().all(|byte| byte.is_ascii_digit())
        || !balance.bytes().all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    let left = trim_zeros(amount);
    let right = trim_zeros(balance);
    if left.len() != right.len() {
        return left.len() < right.len();
    }
    left < right
}

fn trim_zeros(raw: &str) -> &str {
    let trimmed = raw.trim_start_matches('0');
    if trimmed.is_empty() { "0" } else { trimmed }
}

pub fn spawn(addr: &str, store: Arc<Store>, rpc_url: String, token: Address) -> Result<(), String> {
    let server = Server::http(addr).map_err(|err| format!("listen {addr}: {err}"))?;
    thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let store = Arc::clone(&store);
            let rpc_url = rpc_url.clone();
            let token = token;
            thread::spawn(move || {
                let response = handle(store, &rpc_url, token, &mut request);
                let _ = request.respond(response);
            });
        }
    });
    Ok(())
}

fn handle(
    store: Arc<Store>,
    rpc_url: &str,
    token: Address,
    request: &mut tiny_http::Request,
) -> Response<std::io::Cursor<Vec<u8>>> {
    if request.method() != &Method::Post {
        return text(StatusCode(405), "method not allowed");
    }
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or(url.as_str()).to_string();
    let mut body = Vec::new();
    if std::io::Read::read_to_end(request.as_reader(), &mut body).is_err() {
        return text(StatusCode(400), "bad body");
    }
    let payload: Value = match from_slice(&body) {
        Ok(value) => value,
        Err(_) => return text(StatusCode(400), "bad json"),
    };
    match path.as_str() {
        "/register" => match register(&store, &payload) {
            Ok(user) => json_body(
                StatusCode(200),
                &json!({
                    "deposit_address": user.deposit_address,
                }),
            ),
            Err(err) => text(StatusCode(400), &err),
        },
        "/deposit" => match deposit(&store, rpc_url, token, &payload) {
            Ok(tx) => json_body(StatusCode(200), &json!({"tx": tx})),
            Err(err) => text(StatusCode(400), &err),
        },
        _ => text(StatusCode(404), "not found"),
    }
}

fn register(store: &Store, payload: &Value) -> Result<crate::store::RegisteredUser, String> {
    let address = payload
        .get("address")
        .and_then(Value::as_str)
        .ok_or("missing address")?;
    store
        .register_external(address)
        .map_err(|err| err.to_string())
}

fn deposit(
    store: &Arc<Store>,
    rpc_url: &str,
    token: Address,
    payload: &Value,
) -> Result<String, String> {
    let address = payload
        .get("address")
        .and_then(Value::as_str)
        .ok_or("missing address")?;
    let asset = payload
        .get("token")
        .and_then(Value::as_str)
        .ok_or("missing token")?;
    let amount = payload
        .get("amount")
        .and_then(Value::as_str)
        .ok_or("missing amount")?;
    if !amount.bytes().all(|byte| byte.is_ascii_digit()) || amount.is_empty() {
        return Err("amount must be an integer string".into());
    }
    let account: Address = address
        .parse()
        .map_err(|_| format!("地址无效: {address}"))?;
    let user = store
        .user_by_external(&account.to_string())
        .map_err(|err| err.to_string())?
        .ok_or("account is not registered")?;
    let signer = external_signer(account).ok_or("unknown external account")?;
    let agent = rpc::agent();
    let balance = match asset {
        "ETH" => rpc::eth_balance(&agent, rpc_url, &account.to_string())?,
        "TEST" => rpc::token_balance(&agent, rpc_url, &token.to_string(), &account.to_string())?,
        _ => return Err("unknown token".into()),
    };
    if !below_balance(amount, &balance) {
        return Err("amount is not below the anvil balance".into());
    }
    let deposit_address: Address = user
        .deposit_address
        .parse()
        .map_err(|_| "stored deposit address is invalid".to_string())?;
    let value: U256 = amount.parse().map_err(|_| "amount is not an integer")?;
    let (to, tx_value, input) = if asset == "ETH" {
        (deposit_address, value, Bytes::new())
    } else {
        (token, U256::ZERO, transfer_input(deposit_address, value))
    };
    let tx_hash = send_raw(&agent, rpc_url, &signer, account, to, tx_value, input)?;
    let head = chain_head(&agent, rpc_url)?;
    store
        .append_event(&format!(
            r#"{{"kind":"pending","user":"{}","token":"{asset}","block":{head},"tx":"{tx_hash}"}}"#,
            account.to_string()
        ))
        .map_err(|err| err.to_string())?;
    watch_receipt(
        Arc::clone(store),
        rpc_url.to_string(),
        account.to_string(),
        asset.to_string(),
        tx_hash.clone(),
    );
    Ok(tx_hash)
}

fn transfer_input(to: Address, amount: U256) -> Bytes {
    let mut data = Vec::with_capacity(68);
    data.extend_from_slice(&[0xa9, 0x05, 0x9c, 0xbb]);
    let mut word = [0u8; 32];
    word[12..].copy_from_slice(to.as_slice());
    data.extend_from_slice(&word);
    data.extend_from_slice(&amount.to_be_bytes::<32>());
    Bytes::from(data)
}

fn chain_head(agent: &ureq::Agent, rpc_url: &str) -> Result<u64, String> {
    let value = rpc::rpc(agent, rpc_url, "eth_blockNumber", json!([]))?;
    let text = value.as_str().ok_or("block number is not a string")?;
    parse_quantity(text)
}

fn send_raw(
    agent: &ureq::Agent,
    rpc_url: &str,
    signer: &alloy_signer_local::PrivateKeySigner,
    _from: Address,
    to: Address,
    value: U256,
    input: Bytes,
) -> Result<String, String> {
    let chain_id = chain_head_id(agent, rpc_url)?;
    let nonce_hex = rpc::rpc(
        agent,
        rpc_url,
        "eth_getTransactionCount",
        json!([signer.address().to_string(), "pending"]),
    )?;
    let nonce = parse_quantity(nonce_hex.as_str().ok_or("nonce is not a string")?)?;
    let gas_hex = rpc::rpc(agent, rpc_url, "eth_gasPrice", json!([]))?;
    let gas_price = u128::from(parse_quantity(
        gas_hex.as_str().ok_or("gas price is not a string")?,
    )?);
    let gas_limit = if input.is_empty() { 21_000 } else { 100_000 };
    let tx = TxEip1559 {
        chain_id,
        nonce,
        gas_limit,
        max_fee_per_gas: gas_price,
        max_priority_fee_per_gas: gas_price,
        to: TxKind::Call(to),
        value,
        access_list: Default::default(),
        input,
    };
    let signature = signer
        .sign_hash_sync(&tx.signature_hash())
        .map_err(|err| err.to_string())?;
    let signed = tx.into_signed(signature);
    let raw = signed.encoded_2718();
    let sent = rpc::rpc(
        agent,
        rpc_url,
        "eth_sendRawTransaction",
        json!([format!("0x{}", encode(raw))]),
    )?;
    sent.as_str()
        .map(str::to_string)
        .ok_or_else(|| "transaction hash is not a string".to_string())
}

fn chain_head_id(agent: &ureq::Agent, rpc_url: &str) -> Result<u64, String> {
    let value = rpc::rpc(agent, rpc_url, "eth_chainId", json!([]))?;
    let text = value.as_str().ok_or("chain id is not a string")?;
    parse_quantity(text)
}

pub fn watch_receipt(
    store: Arc<Store>,
    rpc_url: String,
    user: String,
    asset: String,
    tx_hash: String,
) {
    thread::spawn(move || {
        let agent = rpc::agent();
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(300));
            let receipt = rpc::rpc(
                &agent,
                &rpc_url,
                "eth_getTransactionReceipt",
                json!([tx_hash]),
            );
            let Ok(receipt) = receipt else {
                continue;
            };
            if receipt.is_null() {
                continue;
            }
            let Some(block) = receipt.get("blockNumber").and_then(Value::as_str) else {
                continue;
            };
            let Ok(number) = parse_quantity(block) else {
                continue;
            };
            let body = format!(
                r#"{{"kind":"onchain","user":"{user}","token":"{asset}","block":{number}}}"#
            );
            let _ = store.append_event(&body);
            break;
        }
    });
}

fn json_body(status: StatusCode, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(body.to_string().into_bytes())
        .with_status_code(status)
        .with_header(Header::from_bytes("Content-Type", "application/json").expect("header"))
}

fn text(status: StatusCode, body: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(body.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(
            Header::from_bytes("Content-Type", "text/plain; charset=utf-8").expect("header"),
        )
}
