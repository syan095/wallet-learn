use std::io::Cursor;
use std::net::SocketAddr;
use std::sync::Arc;
use std::thread;

use serde_json::{Value, json};
use tiny_http::{Header, Method, Response, Server, StatusCode};

use crate::rpc::{anvil_panel, format_hash};
use crate::store::Store;

const PAGE: &str = include_str!("../web/index.html");

pub fn format_units(raw: &str) -> String {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return "0".to_string();
    }
    let digits = raw.trim_start_matches('0');
    if digits.is_empty() {
        return "0".to_string();
    }
    const SCALE: usize = 18;
    if digits.len() <= SCALE {
        let frac = format!("{digits:0>SCALE$}");
        format!("0.{}", frac.trim_end_matches('0'))
    } else {
        let split = digits.len() - SCALE;
        let whole = &digits[..split];
        let frac = digits[split..].trim_end_matches('0');
        if frac.is_empty() {
            whole.to_string()
        } else {
            format!("{whole}.{frac}")
        }
    }
}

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
                "eth": format_units(&eth),
                "test": format_units(&test),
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
    Ok(json!({
        "users": users,
        "relayer": relayer,
        "anvil": anvil,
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

pub fn spawn(
    addr: &str,
    store: Arc<Store>,
    rpc_url: String,
    token_asset: String,
) -> Result<SocketAddr, String> {
    let server = Server::http(addr).map_err(|err| format!("listen {addr}: {err}"))?;
    let bound = server
        .server_addr()
        .to_ip()
        .ok_or_else(|| "status server did not bind a tcp address".to_string())?;
    thread::spawn(move || {
        for request in server.incoming_requests() {
            let response = route(
                &store,
                &rpc_url,
                &token_asset,
                request.method(),
                request.url(),
            );
            let _ = request.respond(response);
        }
    });
    Ok(bound)
}

fn route(
    store: &Store,
    rpc_url: &str,
    token_asset: &str,
    method: &Method,
    url: &str,
) -> Response<Cursor<Vec<u8>>> {
    if method != &Method::Get {
        return text(StatusCode(405), "method not allowed");
    }
    let path = url.split('?').next().unwrap_or(url);
    match path {
        "/" => html(PAGE),
        "/api/status" => match snapshot(store, rpc_url, token_asset) {
            Ok(body) => json_response(StatusCode(200), &body),
            Err(err) => text(StatusCode(500), &err),
        },
        _ => text(StatusCode(404), "not found"),
    }
}

fn html(body: &str) -> Response<Cursor<Vec<u8>>> {
    Response::from_data(body.as_bytes().to_vec())
        .with_status_code(StatusCode(200))
        .with_header(header("Content-Type", "text/html; charset=utf-8"))
}

fn json_response(status: StatusCode, body: &Value) -> Response<Cursor<Vec<u8>>> {
    Response::from_data(body.to_string().into_bytes())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json"))
}

fn text(status: StatusCode, body: &str) -> Response<Cursor<Vec<u8>>> {
    Response::from_data(body.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(header("Content-Type", "text/plain; charset=utf-8"))
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("header is valid")
}
