use std::{io::Cursor, net::SocketAddr, sync::Arc, thread};

use alloy_primitives::Address;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Response, Server, StatusCode};

use crate::{
    ledger::Ledger,
    rpc::{self, anvil_panel, format_hash, token_decimals},
    store::Store,
};

pub struct Page {
    pub store: Arc<Store>,
    pub rpc_url: String,
    pub token_asset: String,
    pub accounts: Vec<Address>,
    pub wallet_url: String,
}

const PAGE: &str = include_str!("../web/index.html");

pub fn snapshot(store: &Store, rpc_url: &str, token_asset: &str) -> Result<Value, String> {
    let users = store
        .registered_users()
        .map_err(|err| err.to_string())?
        .into_iter()
        .map(|user| {
            let eth = store
                .balance(&user.id, "eth")
                .unwrap_or_else(|_| "0".to_string());
            let test = store
                .balance(&user.id, token_asset)
                .unwrap_or_else(|_| "0".to_string());
            json!({
                "deposit_address": user.deposit_address,
                "eth": eth,
                "test": test,
            })
        })
        .collect::<Vec<_>>();

    let relayer = match store.tip().map_err(|err| err.to_string())? {
        None => json!({
            "scanning": false,
            "block_number": null,
            "block_hash": null,
            "transactions": [],
        }),
        Some(tip) => {
            let transactions = store
                .scanned_txs()
                .map_err(|err| err.to_string())?
                .iter()
                .map(format_hash)
                .collect::<Vec<_>>();
            json!({
                "scanning": true,
                "block_number": tip.number,
                "block_hash": format_hash(&tip.hash),
                "transactions": transactions,
            })
        }
    };

    let anvil = anvil_json(rpc_url);
    let decimals = token_decimals(&rpc::agent(), rpc_url, token_asset).ok();
    let events = store
        .newest_events(1000)
        .map_err(|err| err.to_string())?
        .into_iter()
        .rev()
        .filter_map(|(_, body)| serde_json::from_str::<Value>(&body).ok())
        .collect::<Vec<_>>();
    Ok(json!({
        "users": users,
        "relayer": relayer,
        "anvil": anvil,
        "test_decimals": decimals,
        "events": events,
    }))
}

fn anvil_json(rpc_url: &str) -> Value {
    let panel = anvil_panel(rpc_url);
    if panel.ok {
        json!({
            "ok": true,
            "block_number": panel.block_number,
            "block_hash": panel.block_hash,
            "transactions": panel.transactions,
        })
    } else {
        json!({
            "ok": false,
            "error": panel.error.unwrap_or_else(|| "anvil unavailable".to_string()),
        })
    }
}

pub fn spawn(addr: &str, page: Page) -> Result<SocketAddr, String> {
    let server = Server::http(addr).map_err(|err| format!("listen {addr}: {err}"))?;
    let bound = server
        .server_addr()
        .to_ip()
        .ok_or_else(|| "status server did not bind a tcp address".to_string())?;
    let page = Arc::new(page);
    thread::spawn(move || {
        for request in server.incoming_requests() {
            let page = Arc::clone(&page);
            thread::spawn(move || dispatch(page, request));
        }
    });
    Ok(bound)
}

fn dispatch(page: Arc<Page>, mut request: tiny_http::Request) {
    let method = request.method().clone();
    let url = request.url().to_string();
    let response = route(&page, &method, &url, &mut request);
    let _ = request.respond(response);
}

fn route(
    page: &Page,
    method: &Method,
    url: &str,
    request: &mut tiny_http::Request,
) -> Response<Cursor<Vec<u8>>> {
    let path = url.split('?').next().unwrap_or(url);
    if method == &Method::Post
        && (path == "/api/register" || path == "/api/deposit" || path == "/api/withdraw")
    {
        return proxy(page, path, request);
    }
    if method != &Method::Get {
        return text(StatusCode(405), "method not allowed");
    }
    match path {
        "/" => html(PAGE),
        "/api/status" => match snapshot(&page.store, &page.rpc_url, &page.token_asset) {
            Ok(body) => json_response(StatusCode(200), &body),
            Err(err) => text(StatusCode(500), &err),
        },
        "/api/accounts" => json_response(StatusCode(200), &accounts_json(page)),
        "/api/account" => match account_json(page, url) {
            Ok(body) => json_response(StatusCode(200), &body),
            Err(err) => text(StatusCode(400), &err),
        },
        _ => text(StatusCode(404), "not found"),
    }
}

fn accounts_json(page: &Page) -> Value {
    let accounts = page
        .accounts
        .iter()
        .enumerate()
        .map(|(index, address)| {
            json!({
                "label": format!("外部用户 {}", index + 1),
                "address": address.to_string(),
            })
        })
        .collect::<Vec<_>>();
    json!({ "accounts": accounts })
}

fn account_json(page: &Page, url: &str) -> Result<Value, String> {
    let query = url.split_once('?').map(|(_, query)| query).unwrap_or("");
    let address = query
        .split('&')
        .find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == "address").then_some(value)
        })
        .ok_or("missing address")?;
    let account: Address = address
        .parse()
        .map_err(|_| format!("地址无效: {address}"))?;
    let account = account.to_string();
    let user = page
        .store
        .user_by_external(&account)
        .map_err(|err| err.to_string())?;
    let (registered, deposit_address, user_id) = match user {
        Some(user) => (true, Some(user.deposit_address), Some(user.id)),
        None => (false, None, None),
    };
    let ledger_eth = match &user_id {
        Some(id) => page.store.balance(id, "eth").unwrap_or_else(|_| "0".into()),
        None => "0".into(),
    };
    let ledger_test = match &user_id {
        Some(id) => page
            .store
            .balance(id, &page.token_asset)
            .unwrap_or_else(|_| "0".into()),
        None => "0".into(),
    };
    let pending_eth = match &user_id {
        Some(id) => page.store.pending(id, "eth").unwrap_or_else(|_| "0".into()),
        None => "0".into(),
    };
    let pending_test = match &user_id {
        Some(id) => page
            .store
            .pending(id, &page.token_asset)
            .unwrap_or_else(|_| "0".into()),
        None => "0".into(),
    };
    let pending_withdraw_eth = match &user_id {
        Some(id) => page
            .store
            .pending_withdraw(id, "eth")
            .unwrap_or_else(|_| "0".into()),
        None => "0".into(),
    };
    let pending_withdraw_test = match &user_id {
        Some(id) => page
            .store
            .pending_withdraw(id, &page.token_asset)
            .unwrap_or_else(|_| "0".into()),
        None => "0".into(),
    };
    let agent = rpc::agent();
    let anvil_eth = rpc::eth_balance(&agent, &page.rpc_url, &account).ok();
    let anvil_test = rpc::token_balance(&agent, &page.rpc_url, &page.token_asset, &account).ok();
    let decimals = token_decimals(&agent, &page.rpc_url, &page.token_asset).ok();
    Ok(json!({
        "registered": registered,
        "deposit_address": deposit_address,
        "ledger_eth": ledger_eth,
        "ledger_test": ledger_test,
        "pending_eth": pending_eth,
        "pending_test": pending_test,
        "pending_withdraw_eth": pending_withdraw_eth,
        "pending_withdraw_test": pending_withdraw_test,
        "anvil_eth": anvil_eth,
        "anvil_test": anvil_test,
        "test_decimals": decimals,
    }))
}

fn proxy(page: &Page, path: &str, request: &mut tiny_http::Request) -> Response<Cursor<Vec<u8>>> {
    let mut body = Vec::new();
    if request.as_reader().read_to_end(&mut body).is_err() {
        return text(StatusCode(400), "bad body");
    }
    let url = format!(
        "{}{}",
        page.wallet_url.trim_end_matches('/'),
        path.trim_start_matches("/api")
    );
    let agent = rpc::agent();
    match agent
        .post(&url)
        .content_type("application/json")
        .send(&body)
    {
        Ok(mut response) => {
            let text_body = response.body_mut().read_to_string().unwrap_or_default();
            let status = StatusCode(u16::try_from(response.status().as_u16()).unwrap_or(502));
            text(status, &text_body)
        }
        Err(err) => text(StatusCode(502), &err.to_string()),
    }
}

fn html(body: &str) -> Response<Cursor<Vec<u8>>> {
    Response::from_data(body.as_bytes().to_vec())
        .with_status_code(StatusCode(200))
        .with_header(
            Header::from_bytes("Content-Type", "text/html; charset=utf-8").expect("header"),
        )
}

fn json_response(status: StatusCode, body: &Value) -> Response<Cursor<Vec<u8>>> {
    Response::from_data(body.to_string().into_bytes())
        .with_status_code(status)
        .with_header(Header::from_bytes("Content-Type", "application/json").expect("header"))
}

fn text(status: StatusCode, body: &str) -> Response<Cursor<Vec<u8>>> {
    Response::from_data(body.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(
            Header::from_bytes("Content-Type", "text/plain; charset=utf-8").expect("header"),
        )
}
