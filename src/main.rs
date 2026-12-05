//! unichain-starter: a first look at Unichain from Rust.
//!
//!   cargo run -- info                 # is the connection working?
//!   cargo run -- sync                 # store the latest block in SQLite
//!   cargo run -- blocks               # follow sealed blocks (~1 per second)
//!   cargo run -- blocks --swaps       # ...and decode Uniswap v2/v3/v4 swaps
//!   cargo run -- flashblocks          # follow the ~200 ms Flashblocks stream
//!   cargo run -- flashblocks --swaps  # ...and decode swaps from preconfirmations

mod db;
mod events;
mod flashblocks;
mod rpc;

use clap::{Parser, Subcommand};

const DEFAULT_RPC: &str = "https://mainnet.unichain.org";
const DEFAULT_FLASHBLOCKS_WS: &str = "wss://mainnet-flashblocks.unichain.org/ws";

#[derive(Parser)]
#[command(about = "A first look at Unichain from Rust")]
struct Cli {
    /// HTTP JSON-RPC endpoint (the public one is rate-limited).
    #[arg(long, env = "UNICHAIN_RPC", default_value = DEFAULT_RPC, global = true)]
    rpc: String,

    /// SQLite database file.
    #[arg(
        long,
        env = "UNICHAIN_DB",
        default_value = "unichain.db",
        global = true
    )]
    db: String,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print chain id, latest block and gas price.
    Info,
    /// Read the latest block and write it to the SQLite database.
    Sync,
    /// Follow sealed blocks as they arrive.
    Blocks {
        /// Decode Uniswap swaps in each block.
        #[arg(long)]
        swaps: bool,
    },
    /// Follow the Flashblocks preconfirmation stream.
    Flashblocks {
        #[arg(long, env = "UNICHAIN_FLASHBLOCKS_WS", default_value = DEFAULT_FLASHBLOCKS_WS)]
        ws: String,
        /// Decode Uniswap swaps from preconfirmed receipts.
        #[arg(long)]
        swaps: bool,
        /// Stop after this many messages.
        #[arg(long)]
        limit: Option<usize>,
    },
}

#[tokio::main]
async fn main() -> eyre::Result<()> {
    // rustls needs a crypto backend chosen once per process.
    let _ = rustls::crypto::ring::default_provider().install_default();

    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();

    tracing::info!(rpc = %cli.rpc, "using RPC endpoint");
    match cli.cmd {
        Cmd::Info => rpc::info(&cli.rpc).await,
        Cmd::Sync => rpc::sync_latest(&cli.rpc, &cli.db).await,
        Cmd::Blocks { swaps } => rpc::follow(&cli.rpc, swaps).await,
        Cmd::Flashblocks { ws, swaps, limit } => flashblocks::stream(&ws, swaps, limit).await,
    }
}
