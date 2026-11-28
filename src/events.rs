//! Uniswap Swap events (v2, v3, v4) and a shared decoder.
//!
//! All three versions emit an event called `Swap`, but with different fields,
//! so each has a different topic0 (the keccak hash of the event signature).
//! Each lives in its own module so all three can keep the real name `Swap`.

use alloy::primitives::{Address, Log, address};
use alloy::sol_types::SolEvent;

/// Uniswap v4 PoolManager on Unichain (chain 130). Every v4 pool lives in this
/// one contract, so v4 swaps are identified by pool id, not by pool address.
/// Source: developers.uniswap.org/docs/protocols/v4/deployments
pub const V4_POOL_MANAGER: Address = address!("0x1f98400000000000000000000000000000000004");

pub mod v2 {
    alloy::sol! {
        /// Uniswap v2 pair (and forks).
        #[derive(Debug)]
        event Swap(
            address indexed sender,
            uint256 amount0In,
            uint256 amount1In,
            uint256 amount0Out,
            uint256 amount1Out,
            address indexed to
        );
    }
}

pub mod v3 {
    alloy::sol! {
        /// Uniswap v3 pool. Signed amounts from the pool's view:
        /// positive = into the pool, negative = out of the pool.
        #[derive(Debug)]
        event Swap(
            address indexed sender,
            address indexed recipient,
            int256 amount0,
            int256 amount1,
            uint160 sqrtPriceX96,
            uint128 liquidity,
            int24 tick
        );
    }
}

pub mod v4 {
    alloy::sol! {
        /// Uniswap v4 PoolManager. Opposite sign convention to v3: amounts are
        /// from the swapper's view (negative = paid into the pool).
        #[derive(Debug)]
        event Swap(
            bytes32 indexed id,
            address indexed sender,
            int128 amount0,
            int128 amount1,
            uint160 sqrtPriceX96,
            uint128 liquidity,
            int24 tick,
            uint24 fee
        );
    }
}

/// topic0 values to ask the RPC for.
pub fn swap_topics() -> Vec<alloy::primitives::B256> {
    vec![v2::Swap::SIGNATURE_HASH, v3::Swap::SIGNATURE_HASH, v4::Swap::SIGNATURE_HASH]
}

/// A decoded swap, in a version-independent shape for printing.
#[derive(Debug)]
pub enum Swap {
    V2 { pair: Address, ev: v2::Swap },
    V3 { pool: Address, ev: v3::Swap },
    V4 { ev: v4::Swap },
}

/// Try to decode a raw log as a Uniswap swap. Returns None for any other log.
pub fn decode_swap(log: &Log) -> Option<Swap> {
    let topic0 = *log.topics().first()?;
    if topic0 == v4::Swap::SIGNATURE_HASH && log.address == V4_POOL_MANAGER {
        Some(Swap::V4 { ev: v4::Swap::decode_log_data(&log.data).ok()? })
    } else if topic0 == v3::Swap::SIGNATURE_HASH {
        Some(Swap::V3 { pool: log.address, ev: v3::Swap::decode_log_data(&log.data).ok()? })
    } else if topic0 == v2::Swap::SIGNATURE_HASH {
        Some(Swap::V2 { pair: log.address, ev: v2::Swap::decode_log_data(&log.data).ok()? })
    } else {
        None
    }
}

impl std::fmt::Display for Swap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Swap::V2 { pair, ev } => write!(
                f,
                "v2  pair {pair}  in0={} in1={} out0={} out1={}",
                ev.amount0In, ev.amount1In, ev.amount0Out, ev.amount1Out
            ),
            Swap::V3 { pool, ev } => write!(
                f,
                "v3  pool {pool}  amount0={} amount1={} tick={}",
                ev.amount0, ev.amount1, ev.tick
            ),
            Swap::V4 { ev } => write!(
                f,
                "v4  pool {}…  amount0={} amount1={} tick={} fee={}",
                &ev.id.to_string()[..18],
                ev.amount0,
                ev.amount1,
                ev.tick,
                ev.fee
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::primitives::{b256, keccak256};

    #[test]
    fn topics_match_onchain_signatures() {
        assert_eq!(v2::Swap::SIGNATURE_HASH, keccak256("Swap(address,uint256,uint256,uint256,uint256,address)"));
        // Well-known v2 and v3 Swap topic0 values.
        assert_eq!(
            v2::Swap::SIGNATURE_HASH,
            b256!("0xd78ad95fa46c994b6551d0da85fc275fe613ce37657fb8d5e3d130840159d822")
        );
        assert_eq!(
            v3::Swap::SIGNATURE_HASH,
            b256!("0xc42079f94a6350d7e6235f29174924f928cc2ac818eb64fed8004e115fbcca67")
        );
        assert_eq!(
            v4::Swap::SIGNATURE_HASH,
            keccak256("Swap(bytes32,address,int128,int128,uint160,uint128,int24,uint24)")
        );
    }
}
