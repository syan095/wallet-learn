use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_sol_types::SolValue;

/// Identity of one vault payout.
///
/// The encoding is the ABI encoding of
/// `(uint256 chain_id, uint256 user_id, address asset, uint256 amount,
/// bytes32 block_hash, bytes32 tx_hash)`.
pub fn withdraw_id(
    chain_id: u64,
    user_id: u64,
    asset: Address,
    amount: U256,
    block_hash: B256,
    tx_hash: B256,
) -> B256 {
    let encoded = (
        U256::from(chain_id),
        U256::from(user_id),
        asset,
        amount,
        block_hash,
        tx_hash,
    )
        .abi_encode();
    keccak256(encoded)
}

/// Ledger asset key as the address used in [`withdraw_id`].
///
/// `"eth"` is the zero address. Any other key is the token contract address.
pub fn asset_address(asset: &str) -> Result<Address, String> {
    if asset == "eth" {
        Ok(Address::ZERO)
    } else {
        asset
            .parse()
            .map_err(|_| format!("asset is not an address: {asset}"))
    }
}
