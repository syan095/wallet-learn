use alloy_primitives::B256;
use alloy_signer::SignerSync;

use wallet_learn::{
    config::Config,
    signer::{self, DevSigner, Signer},
};

#[test]
fn signature_recovers_to_signer_and_example_owner() {
    let signer = DevSigner::new();
    let config = Config::load("config/devnet.toml.example").unwrap();
    let digest = B256::from([0x11; 32]);
    let signature = signer.sign_digest(digest);
    let recovered = signature
        .recover_address_from_prehash(&digest)
        .expect("recover");
    assert_eq!(recovered, signer.address());
    assert_eq!(signer.address(), config.vault_owner);

    let external = signer::external_signer(config.external_accounts[0]).unwrap();
    let signature = external.sign_hash_sync(&digest).unwrap();
    let recovered = signature
        .recover_address_from_prehash(&digest)
        .expect("recover");
    assert_eq!(recovered, config.external_accounts[0]);
    assert!(signer::external_signer(config.vault_owner).is_none());
}
