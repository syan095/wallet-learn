use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use alloy_primitives::Address;
use serde_json::json;
use tracing::{error, info};
use tracing_subscriber::{EnvFilter, fmt::MakeWriter};

use wallet_learn::{
    chain::Chain,
    config::Config,
    follow::{catch_up_rpc, subscribe_once},
    rpc::{self, parse_quantity},
    signer::{DevSigner, Signer},
    status::{self, Page},
    store::Store,
    wallet_api,
};

static STOP: AtomicBool = AtomicBool::new(false);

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
        "ui" => {
            let config_path = take_config(&mut args)?;
            serve_ui(&config_path)
        }
        "register" => {
            let config_path = take_config(&mut args)?;
            register(&config_path)
        }
        "watch" => {
            let config_path = take_config(&mut args)?;
            watch(&config_path)
        }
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

fn serve_ui(config_path: &str) -> Result<(), String> {
    let config = Config::load(config_path).map_err(|err| err.to_string())?;
    let store =
        Arc::new(Store::open_readonly(&config.database_path).map_err(|err| err.to_string())?);
    let bound = status::spawn(
        "127.0.0.1:4173",
        Page {
            store,
            rpc_url: config.rpc_url.clone(),
            token_asset: config.token_address.to_string(),
            accounts: config.external_accounts.clone(),
            wallet_url: wallet_api::WALLET_URL.to_string(),
        },
    )?;
    println!("http://{bound}/");
    loop {
        thread::park();
    }
}

fn register(config_path: &str) -> Result<(), String> {
    let config = Config::load(config_path).map_err(|err| err.to_string())?;
    let store = Store::open(&config.database_path).map_err(|err| err.to_string())?;
    let user = store.register().map_err(|err| err.to_string())?;
    println!("{} {}", user.id, user.deposit_address);
    Ok(())
}

fn watch(config_path: &str) -> Result<(), String> {
    let config = Config::load(config_path).map_err(|err| err.to_string())?;
    let log_path = Path::new("data/relayer.log");
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|err| err.to_string())?;
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(EnvFilter::new("warn,wallet=info,wallet_learn=info"))
        .with_writer(LogFile(file))
        .init();
    ctrlc::set_handler(|| STOP.store(true, Ordering::SeqCst)).map_err(|err| err.to_string())?;
    info!("started");
    let store = Arc::new(Store::open(&config.database_path).map_err(|err| err.to_string())?);
    if let Err(err) = wallet_api::spawn(
        "127.0.0.1:4174",
        Arc::clone(&store),
        config.rpc_url.clone(),
        config.token_address,
        config.vault_address,
    ) {
        error!("{err}");
    }
    let mut chain = Chain::new(Arc::clone(&store), 0, config.token_address);
    loop {
        if STOP.load(Ordering::SeqCst) {
            info!("stopped");
            break;
        }
        match read_chain_id(&config.rpc_url) {
            Ok(chain_id) => chain.chain_id = chain_id,
            Err(err) => {
                error!("{err}");
                thread::sleep(Duration::from_millis(300));
                continue;
            }
        }
        if let Err(err) = catch_up_rpc(&mut chain, &config.rpc_url, config.max_rewind_depth) {
            if err.is_fatal() {
                error!("{err}");
                return Err(err.to_string());
            }
            error!("{err}");
            thread::sleep(Duration::from_millis(300));
            continue;
        }
        let ws = rpc::ws_url(&config.rpc_url)?;
        if let Err(err) = subscribe_once(&mut chain, &config.rpc_url, &ws, config.max_rewind_depth)
        {
            if err.is_fatal() {
                error!("{err}");
                return Err(err.to_string());
            }
            error!("{err}");
            thread::sleep(Duration::from_millis(300));
        }
    }
    Ok(())
}

fn read_chain_id(rpc_url: &str) -> Result<u64, String> {
    let value = rpc::rpc(&rpc::agent(), rpc_url, "eth_chainId", json!([]))?;
    let text = value.as_str().ok_or("chain id is not a string")?;
    parse_quantity(text)
}

struct LogFile(File);

struct LogWriter(File);

impl<'a> MakeWriter<'a> for LogFile {
    type Writer = LogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LogWriter(self.0.try_clone().expect("relayer log"))
    }
}

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.0.write(buf)?;
        self.0.flush()?;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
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
    "usage:\n  wallet status --config <file>\n  wallet ui --config <file>\n  wallet register --config <file>\n  wallet watch --config <file>\n  wallet balance get --config <file> <address> <asset>\n  wallet balance set --config <file> <address> <asset> <amount>".into()
}
