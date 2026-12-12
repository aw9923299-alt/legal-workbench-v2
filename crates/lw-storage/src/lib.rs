//! The daemon is the sole process allowed to construct a Store.
mod access;
mod cases;
const M5: &[&str] = &[
    include_str!("../migrations/0006_m5_local_cases_and_files.sql"),
    include_str!("../migrations/0007_m5_manifest_coverage_and_consistency.sql"),
    include_str!("../migrations/0008_m5_deadlines_and_case_lifecycle.sql"),
    include_str!("../migrations/0009_m5_deliverables_and_handoff.sql"),
    include_str!("../migrations/0010_m5_search_pagination_and_register.sql"),
    include_str!("../migrations/0011_m5b_redline_drafts_diff_and_structured_advice.sql"),
    include_str!("../migrations/0012_m5b_fast_intake_async_jobs_and_continuations.sql"),
    include_str!("../migrations/0013_m5b_global_search_and_reporting.sql"),
];
pub const SCHEMA: u32 = 5 + M5.len() as u32;
mod backup;
mod checkpoint;
mod dispatch;
mod global;
mod redline;
mod register;
mod work;
pub use dispatch::Dispatch;
mod deadlines;
mod jobs;
pub use jobs::Job;
mod sync;
pub use sync::SyncLease;
mod attempts;
mod knowledge;
mod opinion;
mod search;
pub mod zh;
pub use opinion::Prepared;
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
    #[error("RollbackDetected")]
    RollbackDetected,
    #[error("LedgerDiverged")]
    LedgerDiverged,
    #[error("invalid checkpoint or key")]
    CheckpointInvalid,
    #[error("invalid backup or passphrase")]
    BadBackup,
    #[error("restore target must be empty")]
    NonEmpty,
    #[error("cursor cycle or page bound")]
    Cursor,
    #[error("database failure")]
    Sql(#[from] sqlx::Error),
    #[error("filesystem failure")]
    Io(#[from] std::io::Error),
    #[error("credential error")]
    Crypto(#[from] lw_crypto::CryptoError),
    #[error("state or owner changed")]
    Conflict,
    #[error("choose a case by id")]
    Ambiguous(Vec<(String, String)>),
    #[error("parse failure: {0}")]
    Parse(#[from] lw_parser::ParseError),
    #[error("unverified citation")]
    Ungrounded,
    #[error("no current evidence")]
    NoEvidence,
    #[error("old message needs verification")]
    SpotRequired,
    #[error("invalid input")]
    Input,
    #[error("access denied")]
    Denied,
    #[error("malformed data")]
    Json(#[from] serde_json::Error),
    #[error("unsupported or invalid database")]
    Invalid,
}
pub type Result<T> = std::result::Result<T, Error>;
pub struct Store {
    preservation: Mutex<()>,
    proofs: Mutex<()>,
    delivery: Mutex<()>,
    writer: Mutex<SqliteConnection>,
    readers: SqlitePool,
}
impl Store {
    pub async fn open(path: &Path, now: i64) -> Result<Self> {
        Self::open_through(path, now, SCHEMA).await
    }
    async fn open_through(path: &Path, now: i64, target: u32) -> Result<Self> {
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
        zh::register(&mut writer).await?;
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
            n if (2..=i64::from(SCHEMA)).contains(&n) => (),
            _ => return Err(Error::Invalid),
        }
        if sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut *tx)
            .await?
            == 1
        {
            let sql = include_str!("../migrations/0002_m1_knowledge_and_runtime.sql");
            sqlx::raw_sql(sql).execute(&mut *tx).await?;
            ledger::append(&mut tx, now, "schema.m1", lw_kernel::sha256(sql.as_bytes())).await?;
        }
        if sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut *tx)
            .await?
            == 2
        {
            let sql = include_str!("../migrations/0003_m2_sync_deadlines_and_sim.sql");
            sqlx::raw_sql(sql).execute(&mut *tx).await?;
            ledger::append(&mut tx, now, "schema.m2", lw_kernel::sha256(sql.as_bytes())).await?;
        }
        tx.commit().await?;
        if sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut writer)
            .await?
            == 3
        {
            sqlx::query("PRAGMA foreign_keys=OFF")
                .execute(&mut writer)
                .await?;
            let upgraded = upgrade(&mut writer, now).await;
            sqlx::query("PRAGMA foreign_keys=ON")
                .execute(&mut writer)
                .await?;
            upgraded?;
            if sqlx::query_scalar::<_, i64>("PRAGMA foreign_keys")
                .fetch_one(&mut writer)
                .await?
                != 1
            {
                return Err(Error::Invalid);
            }
        }
        let mut m4 = writer.begin_with("BEGIN IMMEDIATE").await?;
        if sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut *m4)
            .await?
            == 4
        {
            let sql = include_str!("../migrations/0005_m4_redline_backup_and_checkpoints.sql");
            sqlx::raw_sql(sql).execute(&mut *m4).await?;
            ledger::append(&mut m4, now, "schema.m4", lw_kernel::sha256(sql.as_bytes())).await?;
            if sqlx::query("PRAGMA foreign_key_check")
                .fetch_optional(&mut *m4)
                .await?
                .is_some()
            {
                return Err(Error::Invalid);
            }
        }
        m4.commit().await?;
        for (i, sql) in M5.iter().take((target - 5) as usize).enumerate() {
            let mut tx = writer.begin_with("BEGIN IMMEDIATE").await?;
            let v = sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                .fetch_one(&mut *tx)
                .await?;
            if v == 5 + i as i64 {
                sqlx::raw_sql(sql).execute(&mut *tx).await?;
                if sqlx::query("PRAGMA foreign_key_check")
                    .fetch_optional(&mut *tx)
                    .await?
                    .is_some()
                    || sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                        .fetch_one(&mut *tx)
                        .await?
                        != v + 1
                {
                    return Err(Error::Invalid);
                }
                ledger::append(
                    &mut tx,
                    now,
                    &format!("schema.m5.{}", i + 1),
                    lw_kernel::sha256(sql.as_bytes()),
                )
                .await?;
            }
            tx.commit().await?;
        }
        let readers = SqlitePoolOptions::new()
            .after_connect(|conn, _| Box::pin(zh::register(conn)))
            .max_connections(3)
            .min_connections(1)
            .connect_with(options.read_only(true).pragma("query_only", "ON"))
            .await?;
        let db = Self {
            preservation: Mutex::new(()),
            proofs: Mutex::new(()),
            delivery: Mutex::new(()),
            writer: Mutex::new(writer),
            readers,
        };
        db.check_schema(target).await?;
        Ok(db)
    }
    pub async fn verify_audit_ledger(&self) -> Result<Ledger> {
        self.verify_ledger().await
    }
    pub async fn health(&self) -> Result<()> {
        self.check_schema(SCHEMA).await
    }
    async fn check_schema(&self, target: u32) -> Result<()> {
        let (mode,version,ro):(String,i64,i64)=sqlx::query_as("SELECT journal_mode,user_version,query_only FROM pragma_journal_mode,pragma_user_version,pragma_query_only")
            .fetch_one(&self.readers).await?;
        if mode != "wal" || version != i64::from(target) || ro != 1 {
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
mod m1_tests;
#[cfg(feature = "simulation")]
mod simulation;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod m2_tests;

async fn upgrade(writer: &mut SqliteConnection, now: i64) -> Result<()> {
    let mut tx = writer.begin_with("BEGIN IMMEDIATE").await?;
    let sql = include_str!("../migrations/0004_m3_reviews_dispatch_ocr_and_workbench.sql");
    sqlx::raw_sql(sql).execute(&mut *tx).await?;
    if sqlx::query("PRAGMA foreign_key_check")
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
    {
        tx.rollback().await?;
        return Err(Error::Invalid);
    }
    ledger::append(&mut tx, now, "schema.m3", lw_kernel::sha256(sql.as_bytes())).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod m4_tests;

#[cfg(test)]
mod m5_tests;
