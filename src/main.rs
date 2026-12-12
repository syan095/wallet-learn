use std::env;
use std::process::ExitCode;

use alloy_primitives::Address;

use wallet_learn::config::Config;
use wallet_learn::signer::{DevSigner, Signer};
use wallet_learn::store::Store;

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    let mut args = args.into_iter();
    let command = args.next().ok_or_else(usage)?;
    match command.as_str() {
        "status" => {
            let config_path = take_config(&mut args)?;
            status(&config_path)
        }
        "balance" => {
            let action = args.next().ok_or_else(usage)?;
            let config_path = take_config(&mut args)?;
            let user = require_address(&args.next().ok_or_else(usage)?)?;
            let asset = args.next().ok_or_else(usage)?;
            match action.as_str() {
                "get" => balance_get(&config_path, &user, &asset),
                "set" => {
                    let amount = args.next().ok_or_else(usage)?;
                    balance_set(&config_path, &user, &asset, &amount)
                }
                _ => Err(usage()),
            }
        }
        _ => Err(usage()),
    }
}

fn take_config(args: &mut impl Iterator<Item = String>) -> Result<String, String> {
    match (args.next().as_deref(), args.next()) {
        (Some("--config"), Some(path)) => Ok(path),
        _ => Err(usage()),
    }
}

fn status(config_path: &str) -> Result<(), String> {
    let config = Config::load(config_path).map_err(|err| err.to_string())?;
    let signer = DevSigner::new();
    if signer.address() != config.vault_owner {
        return Err(format!(
            "signer address {} does not match vault_owner {}",
            signer.address(),
            config.vault_owner
        ));
    }
    println!("signer: {}", signer.address());
    println!("vault_owner: {}", config.vault_owner);
    Ok(())
}

fn balance_get(config_path: &str, user: &str, asset: &str) -> Result<(), String> {
    let config = Config::load(config_path).map_err(|err| err.to_string())?;
    let store = Store::open(&config.database_path).map_err(|err| err.to_string())?;
    let amount = store.balance(user, asset).map_err(|err| err.to_string())?;
    println!("{amount}");
    Ok(())
}

fn balance_set(config_path: &str, user: &str, asset: &str, amount: &str) -> Result<(), String> {
    let config = Config::load(config_path).map_err(|err| err.to_string())?;
    let store = Store::open(&config.database_path).map_err(|err| err.to_string())?;
    store
        .set_balance(user, asset, amount)
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn require_address(raw: &str) -> Result<String, String> {
    let address: Address = raw
        .parse()
        .map_err(|_| format!("只接受以太坊地址，收到了 {raw}"))?;
    Ok(address.to_string())
}

fn usage() -> String {
    "usage:\n  wallet status --config <file>\n  wallet balance get --config <file> <address> <asset>\n  wallet balance set --config <file> <address> <asset> <amount>".into()
}
