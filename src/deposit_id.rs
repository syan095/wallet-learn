use alloy_primitives::{keccak256, B256, I256, U256};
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (B256, B256) {
        (B256::from([0xAB; 32]), B256::from([0xCD; 32]))
    }

    #[test]
    fn same_inputs_match() {
        let (block, tx) = sample();
        assert_eq!(
            deposit_id(1, block, tx, 0),
            deposit_id(1, block, tx, 0)
        );
    }

    #[test]
    fn two_logs_differ() {
        let (block, tx) = sample();
        assert_ne!(deposit_id(1, block, tx, 0), deposit_id(1, block, tx, 1));
    }

    #[test]
    fn another_block_differs() {
        let (_, tx) = sample();
        let block_a = B256::from([0x01; 32]);
        let block_b = B256::from([0x02; 32]);
        assert_ne!(
            deposit_id(1, block_a, tx, 0),
            deposit_id(1, block_b, tx, 0)
        );
    }

    #[test]
    fn ether_does_not_share_a_token_log_id() {
        let (block, tx) = sample();
        assert_ne!(
            deposit_id(1, block, tx, ETH_LOG_INDEX),
            deposit_id(1, block, tx, 0)
        );
    }
}
