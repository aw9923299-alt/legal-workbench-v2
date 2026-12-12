use super::*;
use lw_kernel::{Ack, DeadlineNotifier, JobKind, Notice, Page, PortError, WorkCalendar};
use std::sync::Mutex;
const H: i64 = 3600000;
const DUE: i64 = 120 * H;
struct Cal;
impl WorkCalendar for Cal {
    fn previous_reminder(&self, d: i64) -> Option<i64> {
        Some(d - 48 * H)
    }
    fn display(&self, t: i64) -> String {
        t.to_string()
    }
}
#[derive(Default)]
struct Notices(Mutex<Vec<Notice>>);
impl DeadlineNotifier for Notices {
    fn deliver(&self, n: &Notice) -> std::result::Result<(), PortError> {
        self.0.lock().unwrap().push(n.clone());
        Ok(())
    }
}
struct Denied;
impl DeadlineNotifier for Denied {
    fn deliver(&self, _: &Notice) -> std::result::Result<(), PortError> {
        Err(PortError::Unavailable)
    }
}
async fn setup() -> Result<(tempfile::TempDir, Store)> {
    let tmp = tempfile::tempdir()?;
    let db = Store::open(&tmp.path().join("db"), 0).await?;
    sqlx::query("INSERT INTO legal_matters(id,owner,state,version) VALUES('m','self','open',1)")
        .execute(&mut *db.writer.lock().await)
        .await?;
    sqlx::query("INSERT INTO deadlines(id,matter_id,source_key,revision,due_at,kind,active) VALUES('hard','m','a',1,?,'hard',1)").bind(DUE).execute(&mut *db.writer.lock().await).await?;
    Ok((tmp, db))
}
#[tokio::test]
async fn regular_tiers_retry_click_and_ack() -> Result<()> {
    let (_tmp, s) = setup().await?;
    let n = Notices::default();
    s.scan_deadlines(&Cal, &Denied, DUE - 72 * H).await?;
    for hours in [72, 48, 24, 2, 0] {
        for _ in 0..2 {
            s.scan_deadlines(&Cal, &n, DUE - hours * H).await?
        }
    }
    assert_eq!(
        n.0.lock()
            .unwrap()
            .iter()
            .map(|v| v.tier.clone())
            .collect::<Vec<_>>(),
        ["h72", "workday_pre", "h24", "h2", "due"]
    );
    s.clicked("hard|1|due", DUE + 5).await?;
    let a = Ack {
        id: "hard".into(),
        revision: 1,
    };
    s.ack(&a, DUE + 10).await?;
    assert!(s.ack(&a, DUE + 20).await.is_err());
    let pair: (i64, i64) =
        sqlx::query_as("SELECT clicked_at,acked_at FROM deadline_notifications WHERE tier='due'")
            .fetch_one(&s.readers)
            .await?;
    assert_eq!(pair, (DUE + 5, DUE + 10));
    assert!(s.deadlines(&Page::default(), &Cal, DUE + 20).await?.items[0].acked);
    Ok(())
}
#[tokio::test]
async fn wake_coalesces_before_due_then_respects_revision() -> Result<()> {
    let (_tmp, s) = setup().await?;
    let n = Notices::default();
    s.will_sleep(DUE - 37 * H).await?;
    s.did_wake(&Cal, &n, DUE - H).await?;
    s.scan_deadlines(&Cal, &n, DUE - H).await?;
    assert_eq!(n.0.lock().unwrap().len(), 1);
    assert_eq!(n.0.lock().unwrap()[0].tier, "h2");
    let a = Ack {
        id: "hard".into(),
        revision: 1,
    };
    s.extend(&a, "revised", DUE + 100 * H, DUE - H).await?;
    assert!(s.ack(&a, DUE).await.is_err());
    s.scan_deadlines(&Cal, &n, DUE).await?;
    assert_eq!(n.0.lock().unwrap().len(), 1);
    let current = Ack {
        id: "revised".into(),
        revision: 2,
    };
    s.ack(&current, DUE).await?;
    s.scan_deadlines(&Cal, &n, DUE + 150 * H).await?;
    assert_eq!(n.0.lock().unwrap().len(), 1);
    Ok(())
}
#[tokio::test]
async fn separate_lanes_restart_and_no_automatic_codex_retry() -> Result<()> {
    let (tmp, s) = setup().await?;
    for (k, id) in [
        (JobKind::CodexOpinion, "c"),
        (JobKind::SyncScope, "s"),
        (JobKind::ScanDeadlines, "f"),
    ] {
        s.enqueue(k, id, "scope", 0).await?;
    }
    let _c = s.claim_job("codex_exec", None, [1; 16], 1).await?.unwrap();
    let _s = s.claim_job("feishu_sync", None, [2; 16], 1).await?.unwrap();
    let f = s.claim_job("fast_io", None, [3; 16], 1).await?.unwrap();
    drop(s);
    let s = Store::open(&tmp.path().join("db"), H).await?;
    s.recover(H).await?;
    assert!(s.finish_job(&f, None, H).await.is_err());
    for lane in ["fast_io", "feishu_sync"] {
        assert!(s.claim_job(lane, None, [4; 16], H).await?.is_some());
    }
    assert!(s.claim_job("codex_exec", None, [5; 16], H).await?.is_none());
    Ok(())
}
