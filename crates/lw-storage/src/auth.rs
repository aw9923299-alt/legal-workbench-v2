use super::{Error, Result, Store, ledger};
use lw_crypto::{Binding, TokenCipher};
use lw_kernel::{KeyProvider, RngSource, SecretBytes, sha256};
use sqlx::{Connection, SqliteConnection};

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
        sqlx::query("INSERT INTO identities VALUES(?,?,?,1,0,'active')")
            .bind(id.as_slice())
            .bind(tenant)
            .bind(open_id)
            .execute(&mut *tx)
            .await?;
        save(&mut tx, b, &sealed, now, "auth.granted").await?;
        tx.commit().await?;
        Ok(b)
    }
    pub async fn finish_refresh<K: KeyProvider, R: RngSource>(
        &self,
        expected: Binding,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
    ) -> Result<Binding> {
        self.advance(expected, token, cipher, now, false).await
    }
    /// Explicit, human-authorized reconnection of a revoked identity. Never used by refresh.
    pub async fn reauthorize<K: KeyProvider, R: RngSource>(
        &self,
        expected: Binding,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
    ) -> Result<Binding> {
        self.advance(expected, token, cipher, now, true).await
    }
    async fn advance<K: KeyProvider, R: RngSource>(
        &self,
        b: Binding,
        token: &SecretBytes,
        cipher: Cipher<'_, K, R>,
        now: i64,
        reconnect: bool,
    ) -> Result<Binding> {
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
            "UPDATE identities SET state='active',auth_generation=?,revocation_fence=?
            WHERE identity_id=? AND auth_generation=? AND revocation_fence=? AND state=?",
        )
        .bind(next.auth_generation)
        .bind(next.revocation_fence)
        .bind(b.identity_id.as_slice())
        .bind(b.auth_generation)
        .bind(b.revocation_fence)
        .bind(if reconnect { "revoked" } else { "active" })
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
        let fence=sqlx::query_scalar("UPDATE identities SET state='revoked', revocation_fence=revocation_fence+1
            WHERE identity_id=? AND auth_generation=? AND revocation_fence=? AND state='active' RETURNING revocation_fence")
            .bind(b.identity_id.as_slice()).bind(b.auth_generation).bind(b.revocation_fence)
            .fetch_optional(&mut *tx).await?.ok_or(Error::Conflict)?;
        sqlx::query("DELETE FROM token_envelopes WHERE identity_id=?")
            .bind(b.identity_id.as_slice())
            .execute(&mut *tx)
            .await?;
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
            USING(identity_id,auth_generation,revocation_fence,state) WHERE identity_id=? AND auth_generation=? AND revocation_fence=? AND state='active'")
            .bind(b.identity_id.as_slice()).bind(b.auth_generation).bind(b.revocation_fence)
            .fetch_optional(&self.readers).await?.ok_or(Error::Conflict)?;
        Ok(cipher.open(b, &sealed)?)
    }
}
