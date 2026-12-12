//! Personal transports. Reply requires an explicit grant and typed approval.
use lw_kernel::*;
use lw_storage::{Error, Result as DbResult, Store, SyncLease, Vault};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
type Remote<T> = Result<T, TransportError>;
#[derive(Default)]
pub struct Fake(pub Mutex<VecDeque<Remote<Batch>>>);
pub fn sample() -> Incoming {
    Incoming {
        id: "m1".into(),
        body: "合成演示 · 责任上限".into(),
        updated: 100,
        source_revision: 1,
        parent: None,
        root: None,
        recalled: false,
        files: vec![RemoteFile {
            key: "F".into(),
            name: "合成附件.txt".into(),
            data: Some(b"attachment-test-only".to_vec()),
        }],
        documents: vec![Document {
            id: "D".into(),
            title: "合成云文档".into(),
            body: "A".into(),
            revision: 1,
        }],
    }
}
impl FeishuTransport for Fake {
    fn discover(&self) -> Remote<Vec<Conversation>> {
        Ok(vec![Conversation {
            id: "demo".into(),
            kind: "p2p".into(),
            name: "离线合成会话".into(),
        }])
    }
    fn page(&self, w: &Window) -> Remote<Batch> {
        self.0.lock().unwrap().pop_front().unwrap_or_else(|| {
            Ok(Batch {
                items: vec![Incoming {
                    updated: w.end - 1,
                    ..sample()
                }],
                next: None,
            })
        })
    }
}
pub async fn sync(
    db: &Store,
    vault: &Vault,
    mut lease: SyncLease,
    remote: Arc<dyn FeishuTransport>,
    clock: &dyn Clock,
) -> DbResult<()> {
    for _ in 0..10 {
        let window = lease.window.clone();
        let transport = remote.clone();
        db.check_sync(&lease, clock.unix_ms()).await?;
        let page = tokio::task::spawn_blocking(move || transport.page(&window))
            .await
            .map_err(|_| Error::Invalid)?;
        let now = clock.unix_ms();
        match page {
            Ok(batch) => match db.apply_page(vault, &mut lease, batch, now).await {
                Ok(true) => (),
                Ok(false) => return Ok(()),
                Err(e) => {
                    let _ = db
                        .pause_sync(
                            &lease,
                            if matches!(e, Error::Cursor) {
                                "cursor"
                            } else {
                                "interrupted"
                            },
                            now,
                        )
                        .await;
                    return Err(e);
                }
            },
            Err(e) => {
                db.pause_sync(
                    &lease,
                    match e {
                        TransportError::RateLimited => "429",
                        TransportError::Unauthorized => "credentials",
                        _ => "transport",
                    },
                    now,
                )
                .await?;
                return Err(Error::Conflict);
            }
        }
    }
    db.pause_sync(&lease, "page budget", clock.unix_ms()).await
}

mod personal;
pub use personal::{Client, Personal};
