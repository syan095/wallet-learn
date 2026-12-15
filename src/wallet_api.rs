use std::{sync::Arc, thread, time::Duration};

use alloy_consensus::{SignableTransaction, TxEip1559};
use alloy_eips::eip2718::Encodable2718;
use alloy_primitives::{Address, Bytes, TxKind, U256, hex::encode};
use alloy_signer::SignerSync;
use serde_json::{Value, from_slice, json};
use tiny_http::{Header, Method, Response, Server, StatusCode};

use crate::{
    ledger::Ledger,
    rpc::{self, parse_quantity},
    signer::{DevSigner, external_signer},
    store::Store,
    withdraw,
};

pub const WALLET_URL: &str = "http://127.0.0.1:4174";

const ETH_TRANSFER_GAS: u64 = 21_000;
const TOKEN_TRANSFER_GAS: u64 = 100_000;
const VAULT_WITHDRAW_GAS: u64 = 300_000;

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

pub fn spawn(
    addr: &str,
    store: Arc<Store>,
    rpc_url: String,
    token: Address,
    vault: Address,
) -> Result<std::net::SocketAddr, String> {
    let server = Server::http(addr).map_err(|err| format!("listen {addr}: {err}"))?;
    let bound = server
        .server_addr()
        .to_ip()
        .ok_or_else(|| format!("listen {addr}: address is not ip"))?;
    thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let store = Arc::clone(&store);
            let rpc_url = rpc_url.clone();
            let token = token;
            thread::spawn(move || {
                let response = handle(store, &rpc_url, token, vault, &mut request);
                let _ = request.respond(response);
            });
        }
    });
    Ok(bound)
}

fn handle(
    store: Arc<Store>,
    rpc_url: &str,
    token: Address,
    vault: Address,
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
        "/withdraw" => match withdraw(&store, rpc_url, token, vault, &payload) {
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
    let gas_limit = if input.is_empty() {
        ETH_TRANSFER_GAS
    } else {
        TOKEN_TRANSFER_GAS
    };
    let tx_hash = send_raw(
        &agent, rpc_url, &signer, account, to, tx_value, input, gas_limit,
    )?;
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

/// Reserve the available balance, then broadcast one owner call to the vault.
///
/// The recipient is the external account. ETH calls `withdrawEth`; TEST calls
/// `withdrawErc20`. The reserve is stored before broadcast. If broadcast fails
/// before a hash exists, the reserve is returned and the row is deleted.
fn withdraw(
    store: &Arc<Store>,
    rpc_url: &str,
    token: Address,
    vault: Address,
    payload: &Value,
) -> Result<String, String> {
    let address = payload
        .get("address")
        .and_then(Value::as_str)
        .ok_or("missing address")?;
    let asset_name = payload
        .get("token")
        .and_then(Value::as_str)
        .ok_or("missing token")?;
    let amount = payload
        .get("amount")
        .and_then(Value::as_str)
        .ok_or("missing amount")?;
    let account: Address = address
        .parse()
        .map_err(|_| format!("地址无效: {address}"))?;
    let user = store
        .user_by_external(&account.to_string())
        .map_err(|err| err.to_string())?
        .ok_or("account is not registered")?;
    let asset = match asset_name {
        "ETH" => "eth".to_string(),
        "TEST" => token.to_string(),
        _ => return Err("unknown token".into()),
    };
    let value = withdraw::parse_amount(amount)?;
    if value.is_zero() {
        return Err("amount must be greater than zero".into());
    }
    let available = store
        .balance(&user.id, &asset)
        .map_err(|err| err.to_string())?;
    let have = withdraw::parse_amount(&available)?;
    if value > have {
        return Err("amount is above the available balance".into());
    }
    let id = store
        .request_withdraw(&user.id, &asset, amount, &account.to_string())
        .map_err(|err| err.to_string())?;
    let owner = DevSigner::new();
    let input = if asset_name == "ETH" {
        vault_input("withdrawEth(address,uint256)", &[account], value)
    } else {
        vault_input(
            "withdrawErc20(address,address,uint256)",
            &[token, account],
            value,
        )
    };
    let agent = rpc::agent();
    match send_raw(
        &agent,
        rpc_url,
        &owner.inner,
        owner.inner.address(),
        vault,
        U256::ZERO,
        input,
        VAULT_WITHDRAW_GAS,
    ) {
        Ok(tx_hash) => {
            let raw = tx_hash.trim_start_matches("0x");
            let bytes = alloy_primitives::hex::decode(raw).map_err(|err| err.to_string())?;
            let hash: [u8; 32] = bytes
                .as_slice()
                .try_into()
                .map_err(|_| "transaction hash is not 32 bytes".to_string())?;
            if let Err(err) = store.bind_withdraw_tx(id, hash) {
                return Err(err);
            }
            Ok(tx_hash)
        }
        Err(err) => {
            let _ = store.abort_withdraw(id);
            Err(err)
        }
    }
}

fn vault_input(signature: &str, addresses: &[Address], amount: U256) -> Bytes {
    let mut data = Vec::new();
    data.extend_from_slice(&alloy_primitives::keccak256(signature.as_bytes())[..4]);
    for address in addresses {
        let mut word = [0u8; 32];
        word[12..].copy_from_slice(address.as_slice());
        data.extend_from_slice(&word);
    }
    data.extend_from_slice(&amount.to_be_bytes::<32>());
    Bytes::from(data)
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
    gas_limit: u64,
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
