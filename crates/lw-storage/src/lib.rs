//! The daemon is the sole process allowed to construct a Store.
mod attempts;
mod auth;
mod ledger;
mod vault;
pub use attempts::Lease;
pub use ledger::Ledger;
use sqlx::{
    Connection, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};
use thiserror::Error;
use tokio::sync::Mutex;
pub use vault::Vault;

#[derive(Debug, Error)]
pub enum Error {
    #[error("database failure")]
    Sql(#[from] sqlx::Error),
    #[error("filesystem failure")]
    Io(#[from] std::io::Error),
    #[error("credential error")]
    Crypto(#[from] lw_crypto::CryptoError),
    #[error("state or owner changed")]
    Conflict,
    #[error("unsupported or invalid database")]
    Invalid,
}
pub type Result<T> = std::result::Result<T, Error>;
pub struct Store {
    writer: Mutex<SqliteConnection>,
    readers: SqlitePool,
}
impl Store {
    pub async fn open(path: &Path, now: i64) -> Result<Self> {
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        let meta = f.metadata()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.mode() & 0o777 != 0o600
            || meta.uid() != unsafe { libc::geteuid() }
        {
            return Err(Error::Invalid);
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .foreign_keys(true)
            .pragma("recursive_triggers", "ON")
            .busy_timeout(Duration::from_secs(3));
        let mut writer = SqliteConnection::connect_with(
            &options
                .clone()
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Full),
        )
        .await?;
        let mut tx = writer.begin().await?;
        match sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut *tx)
            .await?
        {
            0 => {
                sqlx::raw_sql(include_str!("../migrations/0001_init.sql"))
                    .execute(&mut *tx)
                    .await?;
                ledger::append(
                    &mut tx,
                    now,
                    "schema.created",
                    lw_kernel::sha256(include_bytes!("../migrations/0001_init.sql")),
                )
                .await?;
            }
            1 => (),
            _ => return Err(Error::Invalid),
        }
        tx.commit().await?;
        let readers = SqlitePoolOptions::new()
            .max_connections(3)
            .min_connections(1)
            .connect_with(options.read_only(true).pragma("query_only", "ON"))
            .await?;
        let db = Self {
            writer: Mutex::new(writer),
            readers,
        };
        db.health().await?;
        Ok(db)
    }
    pub async fn health(&self) -> Result<()> {
        let (mode,version,ro):(String,i64,i64)=sqlx::query_as("SELECT journal_mode,user_version,query_only FROM pragma_journal_mode,pragma_user_version,pragma_query_only")
            .fetch_one(&self.readers).await?;
        if mode != "wal" || version != 1 || ro != 1 {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    pub async fn next_hard_deadlines(&self, owner: &str, limit: u32) -> Result<Vec<(String, i64)>> {
        Ok(sqlx::query_as(
            "SELECT d.id,d.due_at FROM deadlines d JOIN legal_matters m ON m.id=d.matter_id
            WHERE m.owner=? AND d.active=1 AND d.kind='hard' ORDER BY d.due_at,d.id LIMIT ?",
        )
        .bind(owner)
        .bind(limit)
        .fetch_all(&self.readers)
        .await?)
    }
}
#[cfg(test)]
mod tests;
