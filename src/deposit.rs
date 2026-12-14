use std::str::FromStr;

use alloy_primitives::{Address, keccak256};
use bip32::{ChildNumber, XPub};

/// Account-level extended public key at m/44'/60'/0'.
/// The deposit mnemonic stays in docs/devnet-accounts.md.
const ACCOUNT_XPUB: &str = "xpub6BwtDGshThraExUh2Nqw8pLDwgfZHmFYck25pmvJJw4whpBBCpJLxuvmgHUFyuL5eeNbE8DqJfK4jGDsGEZJUCDYTEkejyuXFtdbhjpKKHg";

pub fn deposit_address(index: u32) -> Result<Address, String> {
    let account = XPub::from_str(ACCOUNT_XPUB).map_err(|err| err.to_string())?;
    let external = ChildNumber::new(0, false).map_err(|err| err.to_string())?;
    let child = ChildNumber::new(index, false).map_err(|err| err.to_string())?;
    let derived = account
        .derive_child(external)
        .and_then(|key| key.derive_child(child))
        .map_err(|err| err.to_string())?;
    let point = derived.public_key().to_sec1_point(false);
    let hash = keccak256(&point.as_bytes()[1..]);
    Ok(Address::from_slice(&hash[12..]))
}
