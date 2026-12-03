//! SQLite storage for everything the indexer collects.

use std::path::Path;

use eyre::{Result, WrapErr};
use rusqlite::{Connection, params};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS pools (
    address     TEXT PRIMARY KEY,
    protocol    TEXT NOT NULL,
    token0      TEXT,
    token1      TEXT,
    fee         INTEGER,
    created_block INTEGER
);
CREATE TABLE IF NOT EXISTS blocks (
    number      INTEGER PRIMARY KEY,
    hash        TEXT NOT NULL,
    parent_hash TEXT NOT NULL,
    timestamp   INTEGER NOT NULL,
    gas_used    INTEGER NOT NULL,
    gas_limit   INTEGER NOT NULL,
    base_fee    INTEGER,
    tx_count    INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS transactions (
    hash        TEXT PRIMARY KEY,
    block_number INTEGER NOT NULL REFERENCES blocks(number),
    tx_index    INTEGER NOT NULL,
    from_addr   TEXT NOT NULL,
    to_addr     TEXT,
    value       TEXT NOT NULL,
    gas_limit   INTEGER NOT NULL,
    nonce       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_transactions_block ON transactions(block_number);
CREATE TABLE IF NOT EXISTS swaps (
    tx_hash     TEXT NOT NULL,
    log_index   INTEGER NOT NULL,
    block_number INTEGER NOT NULL,
    pool        TEXT NOT NULL,
    protocol    TEXT NOT NULL,
    sender      TEXT,
    recipient   TEXT,
    amount0     TEXT,
    amount1     TEXT,
    PRIMARY KEY (tx_hash, log_index)
);
CREATE INDEX IF NOT EXISTS idx_swaps_block ON swaps(block_number);
CREATE TABLE IF NOT EXISTS transfers (
    tx_hash     TEXT NOT NULL,
    log_index   INTEGER NOT NULL,
    block_number INTEGER NOT NULL,
    token       TEXT NOT NULL,
    from_addr   TEXT NOT NULL,
    to_addr     TEXT NOT NULL,
    value       TEXT NOT NULL,
    PRIMARY KEY (tx_hash, log_index)
);
CREATE INDEX IF NOT EXISTS idx_transfers_block ON transfers(block_number);
CREATE TABLE IF NOT EXISTS flashblocks (
    block_number INTEGER NOT NULL,
    idx         INTEGER NOT NULL,
    payload_id  TEXT,
    received_at_ms INTEGER NOT NULL,
    tx_count    INTEGER NOT NULL,
    PRIMARY KEY (block_number, idx)
);
";

pub struct BlockRow {
    pub number: i64,
    pub hash: String,
    pub parent_hash: String,
    pub timestamp: i64,
    pub gas_used: i64,
    pub gas_limit: i64,
    pub base_fee: Option<i64>,
}

pub struct TxRow {
    pub hash: String,
    pub index: i64,
    pub from: String,
    pub to: Option<String>,
    pub value: String,
    pub gas_limit: i64,
    pub nonce: i64,
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path).wrap_err("failed to open database")?;
        Self::init(conn)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// Insert (or replace, e.g. after a reorg) a block and its transactions atomically.
    pub fn insert_block(&mut self, block: &BlockRow, txs: &[TxRow]) -> Result<()> {
        let db = self.conn.transaction()?;
        db.execute(
            "DELETE FROM transactions WHERE block_number = ?1",
            params![block.number],
        )?;
        db.execute(
            "INSERT OR REPLACE INTO blocks
             (number, hash, parent_hash, timestamp, gas_used, gas_limit, base_fee, tx_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                block.number,
                block.hash,
                block.parent_hash,
                block.timestamp,
                block.gas_used,
                block.gas_limit,
                block.base_fee,
                txs.len() as i64
            ],
        )?;
        {
            let mut stmt = db.prepare(
                "INSERT OR REPLACE INTO transactions
                 (hash, block_number, tx_index, from_addr, to_addr, value, gas_limit, nonce)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for t in txs {
                stmt.execute(params![
                    t.hash,
                    block.number,
                    t.index,
                    t.from,
                    t.to,
                    t.value,
                    t.gas_limit,
                    t.nonce
                ])?;
            }
        }
        db.commit()?;
        Ok(())
    }

    pub fn latest_block_number(&self) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row("SELECT MAX(number) FROM blocks", [], |r| r.get(0))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_read_back() {
        let mut db = Db::open_in_memory().unwrap();
        assert_eq!(db.latest_block_number().unwrap(), None);
        let block = BlockRow {
            number: 42,
            hash: "0xaa".into(),
            parent_hash: "0xbb".into(),
            timestamp: 1,
            gas_used: 2,
            gas_limit: 3,
            base_fee: Some(4),
        };
        let tx = TxRow {
            hash: "0x01".into(),
            index: 0,
            from: "0xfrom".into(),
            to: None,
            value: "0".into(),
            gas_limit: 21000,
            nonce: 0,
        };
        db.insert_block(&block, &[tx]).unwrap();
        // re-inserting the same block is idempotent
        db.insert_block(&block, &[]).unwrap();
        assert_eq!(db.latest_block_number().unwrap(), Some(42));
    }
}
