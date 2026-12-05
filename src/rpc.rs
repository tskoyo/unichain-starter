//! Talking to Unichain over plain JSON-RPC (HTTP).
//!
//! This is the "canonical" view: sealed blocks, roughly one per second.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use alloy::consensus::Transaction as _;
use alloy::eips::BlockNumberOrTag;
use alloy::network::TransactionResponse as _;
use alloy::providers::{Provider, ProviderBuilder};
use alloy::rpc::client::RpcClient;
use alloy::rpc::types::Filter;
use alloy::transports::layers::RetryBackoffLayer;
use eyre::{Result, WrapErr};

use crate::db::{BlockRow, Db, TxRow};
use crate::events::{self, decode_swap};

/// Retries on rate limits / transient errors with exponential backoff.
const MAX_RETRIES: u32 = 10;
const INITIAL_BACKOFF_MS: u64 = 400;
/// Throttle budget in compute units per second (alloy's convention).
const COMPUTE_UNITS_PER_SEC: u64 = 330;

fn connect(rpc_url: &str) -> Result<impl Provider> {
    let url = rpc_url.parse().wrap_err("invalid RPC URL")?;
    let client = RpcClient::builder()
        .layer(RetryBackoffLayer::new(
            MAX_RETRIES,
            INITIAL_BACKOFF_MS,
            COMPUTE_UNITS_PER_SEC,
        ))
        .http(url);
    Ok(ProviderBuilder::new().connect_client(client))
}

/// `sync`: read the latest block (with transactions) and store it in SQLite.
pub async fn sync_latest(rpc_url: &str, db_path: &str) -> Result<()> {
    let p = connect(rpc_url)?;
    let mut db = Db::open(db_path)?;

    let block = p
        .get_block_by_number(BlockNumberOrTag::Latest)
        .full()
        .await?
        .ok_or_else(|| eyre::eyre!("latest block not found"))?;

    let row = BlockRow {
        number: block.number() as i64,
        hash: block.header.hash.to_string(),
        parent_hash: block.header.parent_hash.to_string(),
        timestamp: block.header.timestamp as i64,
        gas_used: block.header.gas_used as i64,
        gas_limit: block.header.gas_limit as i64,
        base_fee: block.header.base_fee_per_gas.map(|f| f as i64),
    };
    let txs: Vec<TxRow> = block
        .transactions
        .txns()
        .enumerate()
        .map(|(i, t)| TxRow {
            hash: t.tx_hash().to_string(),
            index: i as i64,
            from: t.from().to_string(),
            to: t.to().map(|a| a.to_string()),
            value: t.value().to_string(),
            gas_limit: t.gas_limit() as i64,
            nonce: t.nonce() as i64,
        })
        .collect();

    db.insert_block(&row, &txs)?;
    tracing::info!(
        block = row.number,
        txs = txs.len(),
        db_latest = ?db.latest_block_number()?,
        db = db_path,
        "stored block"
    );
    Ok(())
}

/// `info`: one-shot check that the connection works.
pub async fn info(rpc_url: &str) -> Result<()> {
    let p = connect(rpc_url)?;
    let chain_id = p.get_chain_id().await?;
    let gas_price = p.get_gas_price().await?;

    let block = p
        .get_block_by_number(BlockNumberOrTag::Latest)
        .await?
        .ok_or_else(|| eyre::eyre!("block not found!"))?;

    println!(
        "chain id      : {chain_id} {}",
        if chain_id == 130 {
            "(Unichain mainnet)"
        } else {
            ""
        }
    );
    println!("latest block: {}", block.number());
    println!("block time    : {} (unix)", block.header.timestamp);
    println!("txs in block  : {}", block.transactions.len());
    println!("gas used      : {}", block.header.gas_used);
    println!(
        "base fee      : {} wei",
        block.header.base_fee_per_gas.unwrap_or_default()
    );
    println!(
        "gas price     : {gas_price} wei ({:.6} gwei)",
        gas_price as f64 / 1e9
    );
    Ok(())
}

/// `blocks`: follow new blocks as they are sealed. Optionally decode swaps.
///
/// The public endpoint has no websocket, so we poll. Polling every 200 ms is
/// fine for learning; a real bot would use its own node.
pub async fn follow(rpc_url: &str, show_swaps: bool) -> Result<()> {
    let p = connect(rpc_url)?;
    let mut next = p.get_block_number().await?;
    println!("following from block {next} (Ctrl-C to stop)\n");

    loop {
        let head = match p.get_block_number().await {
            Ok(h) => h,
            Err(e) => {
                eprintln!("rpc error: {e}; retrying");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };

        while next <= head {
            print_block(&p, next, show_swaps).await?;
            next += 1;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn print_block(p: &impl Provider, number: u64, show_swaps: bool) -> Result<()> {
    let Some(block) = p
        .get_block_by_number(BlockNumberOrTag::Number(number))
        .await?
    else {
        return Ok(()); // not visible yet on this RPC node; caught next loop
    };

    // How long after the block's timestamp did we see it?
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i64;
    let lag_ms = now - (block.header.timestamp as i64 * 1000);

    println!(
        "block {number}  txs={:<4} gas_used={:<10} seen ~{lag_ms} ms after its timestamp",
        block.transactions.len(),
        block.header.gas_used,
    );

    if show_swaps {
        let filter = Filter::new()
            .from_block(number)
            .to_block(number)
            .event_signature(events::swap_topics());

        for log in p.get_logs(&filter).await? {
            if let Some(swap) = decode_swap(&log.inner) {
                let tx = log
                    .transaction_hash
                    .map(|h| h.to_string())
                    .unwrap_or_default();
                println!("   {swap}   tx {}…", &tx[..tx.len().min(12)]);
            }
        }
    }
    Ok(())
}
