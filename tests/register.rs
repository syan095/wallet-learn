use std::{
    env, fs,
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_primitives::Address;

use wallet_learn::{
    deposit::deposit_address,
    signer::{DevSigner, Signer},
    store::Store,
};

fn temp_db() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("wallet-register-{}-{nanos}.db", process::id()))
}

#[test]
fn deposit_path_and_register_are_separate_from_the_vault_key() {
    let first = deposit_address(0).unwrap();
    assert_eq!(
        first.to_string(),
        "0xdeea2d93EFe8C2A05f1736Dd9362246aD6724390"
    );
    let second = deposit_address(1).unwrap();
    assert_ne!(second, first);
    let source = include_str!("../src/deposit.rs");
    assert!(!source.contains("keen"));
    let owner: Address = "0x36e6c79e20091AFB64E337F0738704f7Fe36327f"
        .parse()
        .unwrap();
    assert_eq!(DevSigner::new().address(), owner);

    let path = temp_db();
    let store = Store::open(&path).unwrap();
    let users = store.registered_users().unwrap();
    for account in [
        "0x36e6c79e20091AFB64E337F0738704f7Fe36327f",
        "0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3",
        "0x21A673d0232eEf4Aa6A73435985df09651504229",
        "0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737",
        "0xF24C59b31340e229f4b8F315Ee5Fa4769873Ba73",
        "0xb139C826fAF2954fF74CF51BC892352666C778D8",
        "0xFE6e71F2EA19DC2382e3774FfAB512a11599a1F1",
    ] {
        assert!(!users.iter().any(|user| user.deposit_address == account));
    }

    let registered = store.register().unwrap();
    assert_eq!(registered.id, "0");
    assert_eq!(registered.derivation_index, 0);
    assert_eq!(registered.deposit_address, first.to_string());
    let next = store.register().unwrap();
    assert_eq!(next.id, "1");
    assert_eq!(next.derivation_index, 1);
    assert_eq!(next.deposit_address, second.to_string());

    let err = store
        .insert_user("9", &registered.deposit_address, 9)
        .unwrap_err();
    assert!(err.to_string().contains("already registered"));
    let users = store.registered_users().unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0].deposit_address, first.to_string());

    drop(store);
    let _ = fs::remove_file(path);
}
