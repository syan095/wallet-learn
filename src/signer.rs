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
    pub(crate) inner: PrivateKeySigner,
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

const EXTERNAL_KEYS: [&str; 5] = [
    "0x8c0b40c5747191c0f8247b1705621255137bbce869deaad53930d0060e18561e",
    "0x4fa90df830f1b2780b68ee8a378dec32082717ce885af4a40ba475a651faeb6a",
    "0x196202c267ed02569c1f23dcd316a8e250e33dc47c74258194e2ebc3cf3759fd",
    "0x28af2ce2d011e95480512e3cb6ae2fd50774824882728dd9c97b08cbc16fb1a4",
    "0xf5c9c1968c5bf793f8bb914320bbe40e2d25746f185f8d20cc2259ee114c36e9",
];

pub fn external_signer(address: Address) -> Option<PrivateKeySigner> {
    EXTERNAL_KEYS.iter().find_map(|key| {
        let signer: PrivateKeySigner = key.parse().expect("external exercise key");
        (signer.address() == address).then_some(signer)
    })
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
