use alloy_primitives::{B256, I256, U256, keccak256};
use alloy_sol_types::SolValue;

/// Identity of one credit. Native ETH uses `log_index = -1`.
///
/// The encoding is the ABI encoding of `(uint256 chain_id, bytes32 block_hash,
/// bytes32 tx_hash, int256 log_index)`, which is 128 fixed-width bytes.
pub fn deposit_id(chain_id: u64, block_hash: B256, tx_hash: B256, log_index: i64) -> B256 {
    let encoded = (
        U256::from(chain_id),
        block_hash,
        tx_hash,
        I256::try_from(log_index).expect("log index fits int256"),
    )
        .abi_encode();
    keccak256(encoded)
}

pub const ETH_LOG_INDEX: i64 = -1;
