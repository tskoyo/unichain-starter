# unichain-starter

A first look at Unichain from Rust. Read-only: it never sends transactions and needs no private key.

## Run

Needs Rust 1.88+ (edition 2024). Install from https://rustup.rs if needed.

```bash
cargo run -- info                 # is the connection working?
cargo run -- sync                 # store the latest block in SQLite (UNICHAIN_DB, default unichain.db)
cargo run -- blocks               # follow sealed blocks (~1 per second)
cargo run -- blocks --swaps       # ...and decode Uniswap v2/v3/v4 swaps in each block
cargo run -- flashblocks          # follow the ~200 ms Flashblocks stream
cargo run -- flashblocks --swaps  # ...and decode swaps from preconfirmed receipts
cargo test                        # offline tests (event topics, Flashblocks decoding)
```

Defaults are the public endpoints. They are rate-limited, so for anything heavier set your own:

```bash
export UNICHAIN_RPC=https://your-provider-url
export UNICHAIN_FLASHBLOCKS_WS=wss://mainnet-flashblocks.unichain.org/ws
```

Set `RUST_BACKTRACE=0` if errors print long backtraces.

## What to try (and what to notice)

1. **`info`**: chain id should be 130. Note how small the gas price is.
2. **`blocks`**: a new block about every second. The "seen ~N ms after its timestamp" column is your end-to-end delay through the public RPC plus polling.
3. **`blocks --swaps`**: real Uniswap activity. v2/v3 swaps show the pool address; v4 swaps all come from the single PoolManager and show the pool id instead.
4. **`flashblocks`**: up to ~5 messages per block, ~200 ms apart. Index 0 starts each new block.
5. **Run `flashblocks --swaps` and `blocks --swaps` side by side.** You'll see the same swaps in the Flashblocks stream several hundred ms before the sealed block appears over RPC. That gap is why the bot's pending-state layer exists.

## Files

| File | What it shows |
|---|---|
| `src/main.rs` | CLI and endpoints |
| `src/rpc.rs` | Plain JSON-RPC: chain info, polling new blocks, `eth_getLogs` filtered by Swap topic |
| `src/events.rs` | Uniswap v2/v3/v4 `Swap` event definitions (alloy `sol!`) and one decoder for all three |
| `src/flashblocks.rs` | Raw Flashblocks websocket: Brotli decompression, `base`/`diff`/`metadata`, pulling logs out of preconfirmed receipts |

## Unichain facts used here

| | |
|---|---|
| Chain ID | 130 (Sepolia testnet: 1301) |
| Public RPC | `https://mainnet.unichain.org` (rate-limited, HTTP only) |
| Flashblocks stream | `wss://mainnet-flashblocks.unichain.org/ws` (Brotli-compressed JSON) |
| Block time | 1 s; Flashblocks every ~200 ms |
| Uniswap v4 PoolManager | `0x1f98400000000000000000000000000000000004` |
| Explorer | https://uniscan.xyz |

Sources: developers.uniswap.org Unichain docs and v4 deployments page (checked 2026-11-28).

## Caveats

- Amounts are raw integers (no token decimals applied), and v3 vs v4 use opposite sign conventions. See comments in `events.rs`.
- The Flashblocks `metadata` object is documented as unstable, so the code searches it for `logs` arrays rather than relying on its exact shape.
- Polling the public RPC is fine for learning, not for trading. Later steps replace it with your own op-reth node.
