//! Reading the raw Flashblocks stream.
//!
//! The builder publishes a message every ~200 ms. Each message is
//! Brotli-compressed JSON:
//!   - index 0 has `base` (block header context) plus the first `diff`
//!   - index 1..N have only the `diff` (the new transactions in that slice)
//!   - `metadata.receipts` holds receipts keyed by tx hash. Flashbots/Base
//!     document `metadata` as unstable, so we read it defensively.

use std::io::Read;
use std::time::Instant;

use alloy::primitives::{Address, B256, Bytes, Log, LogData};
use eyre::{Result, WrapErr};
use futures_util::StreamExt;
use serde_json::Value;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::events::decode_swap;

pub async fn stream(ws_url: &str, show_swaps: bool, limit: Option<usize>) -> Result<()> {
    println!("connecting to {ws_url} …");
    let (mut ws, _) = connect_async(ws_url).await.wrap_err("websocket connect failed")?;
    println!("connected (Ctrl-C to stop)\n");

    let mut block_start: Option<Instant> = None;
    let mut seen = 0usize;

    while let Some(msg) = ws.next().await {
        let bytes = match msg? {
            Message::Binary(b) => b.to_vec(),
            Message::Text(t) => t.as_bytes().to_vec(),
            Message::Close(_) => break,
            _ => continue, // ping/pong handled by tungstenite
        };

        let json = decode_message(&bytes)?;
        let index = json["index"].as_u64().unwrap_or(0);
        let block_number = json["metadata"]["block_number"].as_u64().or_else(|| {
            json["base"]["block_number"]
                .as_str()
                .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        });
        let txs = json["diff"]["transactions"].as_array().map_or(0, |a| a.len());

        if index == 0 {
            block_start = Some(Instant::now());
            println!("── block {} ──", block_number.map_or("?".into(), |n| n.to_string()));
        }
        let since_start = block_start.map_or(0, |t| t.elapsed().as_millis());
        println!("  flashblock {index:>2}  +{since_start:>4} ms  new txs={txs}");

        if show_swaps {
            for log in receipt_logs(&json["metadata"]["receipts"]) {
                if let Some(swap) = decode_swap(&log) {
                    println!("     {swap}");
                }
            }
        }

        seen += 1;
        if limit.is_some_and(|l| seen >= l) {
            break;
        }
    }
    Ok(())
}

/// Messages are Brotli-compressed; fall back to plain JSON in case a relay
/// sends them uncompressed.
fn decode_message(bytes: &[u8]) -> Result<Value> {
    let mut out = Vec::new();
    if brotli::Decompressor::new(bytes, 4096).read_to_end(&mut out).is_ok()
        && let Ok(v) = serde_json::from_slice(&out)
    {
        return Ok(v);
    }
    serde_json::from_slice(bytes).wrap_err("message is neither Brotli JSON nor plain JSON")
}

/// Pull every log out of `metadata.receipts`. Receipts are wrapped by type
/// (e.g. `{"Eip1559": {...}}`), so we search for any `logs` array instead of
/// depending on the exact shape.
fn receipt_logs(receipts: &Value) -> Vec<Log> {
    let mut out = Vec::new();
    collect_logs(receipts, &mut out);
    out
}

fn collect_logs(v: &Value, out: &mut Vec<Log>) {
    match v {
        Value::Object(map) => {
            if let Some(Value::Array(logs)) = map.get("logs") {
                out.extend(logs.iter().filter_map(parse_log));
            }
            for child in map.values() {
                collect_logs(child, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|i| collect_logs(i, out)),
        _ => {}
    }
}

fn parse_log(v: &Value) -> Option<Log> {
    let address: Address = v["address"].as_str()?.parse().ok()?;
    let topics: Vec<B256> = v["topics"]
        .as_array()?
        .iter()
        .filter_map(|t| t.as_str()?.parse().ok())
        .collect();
    let data: Bytes = v["data"].as_str()?.parse().ok()?;
    Some(Log { address, data: LogData::new_unchecked(topics, data) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Swap, v3};
    use alloy::primitives::{I256, Uint, aliases::I24};
    use alloy::sol_types::SolEvent;
    use std::io::Write;

    /// Build a fake flashblock message shaped like the real stream, with one
    /// receipt containing a v3 Swap log, compress it, and decode it back.
    #[test]
    fn decodes_brotli_flashblock_with_swap() {
        let pool: Address = "0x1111111111111111111111111111111111111111".parse().unwrap();
        let ev = v3::Swap {
            sender: Address::repeat_byte(2),
            recipient: Address::repeat_byte(3),
            amount0: I256::try_from(1_000_000i64).unwrap(),
            amount1: I256::try_from(-500i64).unwrap(),
            sqrtPriceX96: Uint::from(1u64 << 60),
            liquidity: 12345,
            tick: I24::try_from(-200).unwrap(),
        };
        let data = ev.encode_log_data();
        let topics: Vec<String> = data.topics().iter().map(|t| t.to_string()).collect();

        let msg = serde_json::json!({
            "payload_id": "0x01",
            "index": 0,
            "base": { "block_number": "0x10" },
            "diff": { "transactions": ["0x02f8", "0x02f9"] },
            "metadata": {
                "block_number": 16,
                "receipts": {
                    "0xabc": { "Eip1559": { "status": "0x1", "logs": [{
                        "address": pool.to_string(),
                        "topics": topics,
                        "data": data.data.to_string()
                    }]}}
                }
            }
        });

        let mut compressed = Vec::new();
        {
            let mut w = brotli::CompressorWriter::new(&mut compressed, 4096, 5, 22);
            w.write_all(msg.to_string().as_bytes()).unwrap();
        }

        let json = decode_message(&compressed).unwrap();
        assert_eq!(json["metadata"]["block_number"], 16);
        assert_eq!(json["diff"]["transactions"].as_array().unwrap().len(), 2);

        let logs = receipt_logs(&json["metadata"]["receipts"]);
        assert_eq!(logs.len(), 1);
        match decode_swap(&logs[0]).expect("should decode as a swap") {
            Swap::V3 { pool: p, ev: got } => {
                assert_eq!(p, pool);
                assert_eq!(got.amount1, I256::try_from(-500i64).unwrap());
                assert_eq!(got.liquidity, 12345);
            }
            other => panic!("expected v3 swap, got {other:?}"),
        }
    }

    #[test]
    fn plain_json_fallback() {
        let json = decode_message(br#"{"index":3,"diff":{"transactions":[]}}"#).unwrap();
        assert_eq!(json["index"], 3);
    }
}
