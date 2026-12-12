use alloy_primitives::{Address, B256, Signature};
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;

/// Signing boundary. The wallet service asks for an address or a signature.
pub trait Signer {
    fn address(&self) -> Address;
    fn sign_digest(&self, digest: B256) -> Signature;
}

/// Dev implementation. The key is the fixed vault account in docs/devnet-accounts.md.
/// This phase signs only for the vault owner. Deposit HD keys are a later change.
pub struct DevSigner {
    inner: PrivateKeySigner,
}

impl DevSigner {
    pub fn new() -> Self {
        // Fixed exercise key, not an Anvil preset account. See docs/devnet-accounts.md.
        let inner: PrivateKeySigner =
            "0xaa31172c25679c8969a8959257ab1ba3f03f847ffe664ddde5c8e07f24b9f488"
                .parse()
                .expect("dev signer key");
        Self { inner }
    }
}

impl Default for DevSigner {
    fn default() -> Self {
        Self::new()
    }
}

impl Signer for DevSigner {
    fn address(&self) -> Address {
        self.inner.address()
    }

    fn sign_digest(&self, digest: B256) -> Signature {
        self.inner
            .sign_hash_sync(&digest)
            .expect("local dev key can sign")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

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
    }
}
