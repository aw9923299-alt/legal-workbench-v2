use super::{Error, Result, Store, ledger};
use lw_crypto::{Binding, TokenCipher};
use lw_kernel::{KeyProvider, RngSource, SecretBytes, sha256};
use sqlx::{Connection, SqliteConnection};

pub(crate) fn decode(id: &str) -> Result<[u8; 16]> {
    hex::decode(id)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(Error::Input)
}
async fn save(
    conn: &mut SqliteConnection,
    b: Binding,
    sealed: &[u8],
    now: i64,
    action: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO token_envelopes(identity_id,auth_generation,revocation_fence,ciphertext) VALUES(?,?,?,?)
        ON CONFLICT(identity_id) DO UPDATE SET auth_generation=excluded.auth_generation,
        revocation_fence=excluded.revocation_fence,ciphertext=excluded.ciphertext")
        .bind(b.identity_id.as_slice()).bind(b.auth_generation).bind(b.revocation_fence).bind(sealed)
        .execute(&mut *conn).await?;
    ledger::append(conn, now, action, sha256(sealed)).await
}
pub type Cipher<'a, K, R> = &'a TokenCipher<K, R>;
impl Store {
    pub async fn claim_refresh(&self, b: Binding, claim: [u8; 16], now: i64) -> Result<()> {
        let n=sqlx::query("UPDATE identities SET refresh_claim_token=?,refresh_claim_expires_at=? WHERE identity_kind='feishu_personal' AND identity_id=? AND auth_generation=? AND revocation_fence=? AND state='active' AND (refresh_claim_token IS NULL OR refresh_claim_expires_at<=?)")
 .bind(claim.as_slice()).bind(now+60000).bind(b.identity_id.as_slice()).bind(b.auth_generation).bind(b.revocation_fence).bind(now).execute(&mut *self.writer.lock().await).await?;
        if n.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub async fn rotate<K: KeyProvider, R: RngSource>(
        &self,
        b: Binding,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
        claim: [u8; 16],
    ) -> Result<Binding> {
        self.advance(b, token, cipher, now, Some(claim)).await
    }
    pub async fn grant<K: KeyProvider, R: RngSource>(
        &self,
        id: [u8; 16],
        tenant: &str,
        open: &str,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
    ) -> Result<Binding> {
        let row:Option<(Vec<u8>,i64,i64)>=sqlx::query_as("SELECT identity_id,auth_generation,revocation_fence FROM identities WHERE tenant_key=? AND open_id=? AND identity_kind='feishu_personal'").bind(tenant).bind(open).fetch_optional(&self.readers).await?;
        if let Some((key, auth_generation, revocation_fence)) = row {
            let b = Binding {
                identity_id: key.try_into().map_err(|_| Error::Invalid)?,
                auth_generation,
                revocation_fence,
            };
            self.reauthorize(b, token, cipher, now).await
        } else {
            self.first_grant(id, tenant, open, token, cipher, now).await
        }
    }
    pub async fn accounts(&self) -> Result<Vec<lw_kernel::Account>> {
        let rows:Vec<(Vec<u8>,bool,u32,u32)>=sqlx::query_as("SELECT identity_id,state='active',auth_generation,revocation_fence FROM identities WHERE identity_kind='feishu_personal' ORDER BY identity_id").fetch_all(&self.readers).await?;
        Ok(rows
            .into_iter()
            .map(|(id, active, generation, fence)| lw_kernel::Account {
                id: hex::encode(id),
                active,
                generation,
                fence,
            })
            .collect())
    }
    pub async fn active(&self, id: &str) -> Result<Binding> {
        let identity_id = decode(id)?;
        let (auth_generation,revocation_fence)=sqlx::query_as("SELECT auth_generation,revocation_fence FROM identities WHERE identity_kind='feishu_personal' AND state='active' AND identity_id=?").bind(identity_id.as_slice()).fetch_optional(&self.readers).await?.ok_or(Error::Denied)?;
        Ok(Binding {
            identity_id,
            auth_generation,
            revocation_fence,
        })
    }
    pub async fn first_grant<K: KeyProvider, R: RngSource>(
        &self,
        id: [u8; 16],
        tenant: &str,
        open_id: &str,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
    ) -> Result<Binding> {
        let b = Binding {
            identity_id: id,
            auth_generation: 1,
            revocation_fence: 0,
        };
        let sealed = cipher.seal(b, token)?;
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("INSERT INTO identities(identity_id,tenant_key,open_id,auth_generation,revocation_fence,state) VALUES(?,?,?,1,0,'active')")
            .bind(id.as_slice())
            .bind(tenant)
            .bind(open_id)
            .execute(&mut *tx)
            .await?;
        save(&mut tx, b, &sealed, now, "auth.granted").await?;
        tx.commit().await?;
        Ok(b)
    }
    #[cfg(test)]
    pub async fn finish_refresh<K: KeyProvider, R: RngSource>(
        &self,
        expected: Binding,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
    ) -> Result<Binding> {
        let claim = [42; 16];
        self.claim_refresh(expected, claim, now).await?;
        self.rotate(expected, token, cipher, now, claim).await
    }
    /// Explicit, human-authorized reconnection of a revoked identity. Never used by refresh.
    pub async fn reauthorize<K: KeyProvider, R: RngSource>(
        &self,
        expected: Binding,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
    ) -> Result<Binding> {
        self.advance(expected, token, cipher, now, None).await
    }
    async fn advance<K: KeyProvider, R: RngSource>(
        &self,
        b: Binding,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
        claim: Option<[u8; 16]>,
    ) -> Result<Binding> {
        let reconnect = claim.is_none();
        let next = Binding {
            auth_generation: b.auth_generation.checked_add(1).ok_or(Error::Invalid)?,
            revocation_fence: b
                .revocation_fence
                .checked_add(i64::from(reconnect))
                .ok_or(Error::Invalid)?,
            ..b
        };
        // Potential Keychain work happens outside the writer lock. Recheck after it completes.
        let sealed = cipher.seal(next, token)?;
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let changed = sqlx::query(
            "UPDATE identities SET state='active',auth_generation=?,revocation_fence=?,refresh_claim_token=NULL,refresh_claim_expires_at=NULL
            WHERE identity_kind='feishu_personal' AND identity_id=? AND auth_generation=? AND revocation_fence=? AND state=? AND (state='revoked' OR (refresh_claim_token=? AND refresh_claim_expires_at>?))",
        )
        .bind(next.auth_generation)
        .bind(next.revocation_fence)
        .bind(b.identity_id.as_slice())
        .bind(b.auth_generation)
        .bind(b.revocation_fence)
        .bind(if reconnect { "revoked" } else { "active" }).bind(claim.as_ref().map(|c|c.as_slice())).bind(now)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(Error::Conflict);
        }
        save(
            &mut tx,
            next,
            &sealed,
            now,
            if reconnect {
                "auth.reauthorized"
            } else {
                "auth.rotated"
            },
        )
        .await?;
        tx.commit().await?;
        Ok(next)
    }
    pub async fn disconnect(&self, b: Binding, now: i64) -> Result<Binding> {
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        let fence=sqlx::query_scalar("UPDATE identities SET state='revoked', refresh_claim_token=NULL,refresh_claim_expires_at=NULL,revocation_fence=revocation_fence+1
            WHERE identity_kind='feishu_personal' AND identity_id=? AND auth_generation=? AND revocation_fence=? AND state='active' RETURNING revocation_fence")
            .bind(b.identity_id.as_slice()).bind(b.auth_generation).bind(b.revocation_fence)
            .fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
        sqlx::query("DELETE FROM token_envelopes WHERE identity_id=?")
            .bind(b.identity_id.as_slice())
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE sync_scopes SET state=CASE WHEN state='allowed' THEN 'paused' ELSE state END,sync_fence=sync_fence+1,scope_version=scope_version+1 WHERE identity_id=?").bind(b.identity_id.as_slice()).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM sync_checkpoints WHERE scope_id IN (SELECT scope_id FROM sync_scopes WHERE identity_id=?)").bind(b.identity_id.as_slice()).execute(&mut *tx).await?;
        sqlx::query("UPDATE jobs SET state='suppressed',lease_token=NULL WHERE kind='sync_scope' AND json_extract(payload_json,'$.scope') IN (SELECT scope_id FROM sync_scopes WHERE identity_id=?)").bind(b.identity_id.as_slice()).execute(&mut *tx).await?;
        ledger::append(&mut tx, now, "auth.revoked", sha256(&b.identity_id)).await?;
        tx.commit().await?;
        Ok(Binding {
            revocation_fence: fence,
            ..b
        })
    }
    pub async fn read_token<K: KeyProvider, R: RngSource>(
        &self,
        b: Binding,
        cipher: Cipher<'_, K, R>,
    ) -> Result<SecretBytes> {
        let sealed:Vec<u8>=sqlx::query_scalar("SELECT ciphertext FROM token_envelopes JOIN identities
            USING(identity_id,auth_generation,revocation_fence,state) WHERE identity_kind='feishu_personal' AND identity_id=? AND auth_generation=? AND revocation_fence=? AND state='active'")
            .bind(b.identity_id.as_slice()).bind(b.auth_generation).bind(b.revocation_fence)
            .fetch_optional(&self.readers).await?.ok_or(Error::Conflict)?;
        Ok(cipher.open(b, &sealed)?)
    }
}
