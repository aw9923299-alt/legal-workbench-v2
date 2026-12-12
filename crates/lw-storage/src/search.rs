use super::{
    Error, Result, Store,
    knowledge::{instant, version},
    ledger, zh,
};
use futures_util::TryStreamExt;
use lw_kernel::{AuthorityPool as Pool, Hit, Matches, Search, Span, sha256};
use serde_json::json;
use sqlx::{Connection, Row};
use std::collections::HashMap;

// Hard filters are kept in the same read snapshot as FTS. The final exact
// substring check prevents a tokenizer/punctuation match inventing an offset.
const SQL:&str="WITH eligible AS MATERIALIZED (
 SELECT * FROM knowledge_versions WHERE available=1 AND access_scope='local' AND subject='self' AND jurisdiction='CN'
 AND ((pool='verified_current' AND role='formal' AND valid_from<=?1 AND (valid_until IS NULL OR valid_until>?1) AND superseded_at IS NULL)
 OR (pool='pending_lead' AND (valid_from IS NULL OR valid_from<=?1) AND (valid_until IS NULL OR valid_until>?1) AND superseded_at IS NULL)
 OR (?2 IS NOT NULL AND valid_from<=?2 AND (valid_until IS NULL OR valid_until>?2)
 AND (superseded_at IS NULL OR superseded_at>?2)
 AND (pool='historical_only' OR (pool IN ('verified_current','pending_lead') AND valid_until<=?1)))))
 SELECT v.*,c.*,bm25(knowledge_chunks_fts) AS score FROM knowledge_chunks_fts
 JOIN knowledge_chunks c ON c.row_id=knowledge_chunks_fts.rowid JOIN eligible v ON v.id=c.version_id
 WHERE knowledge_chunks_fts MATCH ?3
 ORDER BY v.authority_weight DESC,score ASC,c.chunk_id ASC";

fn ranges(text: &str, literal: &str) -> Vec<Span> {
    let original = text.to_ascii_lowercase();
    original
        .match_indices(literal)
        .map(|(i, s)| Span {
            byte_start: i as u32,
            byte_end: (i + s.len()) as u32,
        })
        .collect()
}
impl Store {
    pub async fn search_knowledge(&self, request: &Search, now: i64) -> Result<Matches> {
        self.search_terms(request, now, false).await
    }
    pub(crate) async fn search_terms(
        &self,
        request: &Search,
        now: i64,
        automatic: bool,
    ) -> Result<Matches> {
        let query = request.query.trim().to_ascii_lowercase();
        if query.is_empty()
            || query.len() > if automatic { 1024 } else { 256 }
            || query.chars().any(char::is_control)
            || zh::tokenize(&query, true).is_empty()
        {
            return Err(Error::Input);
        }
        let past = instant(request.historical_as_of.as_deref())?;
        if past.is_some_and(|p| p > now) {
            return Err(Error::Input);
        }
        let mut terms = vec![];
        if automatic {
            for token in zh::tokenize(&query, false) {
                let t = token.term;
                if (zh::DICTIONARY.split_whitespace().any(|s| s == t)
                    || t.starts_with('第') && t.ends_with('条')
                    || t.starts_with(|c: char| c.is_ascii_digit()) && t.contains('.'))
                    && !terms.contains(&t)
                {
                    terms.push(t)
                }
                if terms.len() == 8 {
                    break;
                }
            }
        }
        if terms.is_empty() {
            terms.push(query.clone())
        }
        let phrase = terms
            .iter()
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut groups = Matches {
            verified_current: vec![],
            pending_leads: vec![],
            historical_matches: vec![],
            historical_as_of: request.historical_as_of.clone(),
            excluded: 0,
        };
        let mut unique: HashMap<(u8, String), (f64, Hit)> = HashMap::new();
        let mut scanned = 0u32;
        {
            let mut stream = sqlx::query(SQL)
                .bind(now)
                .bind(past)
                .bind(phrase)
                .fetch(&self.readers);
            while let Some(r) = stream.try_next().await? {
                let v = version(&r, now)?;
                let group = if v.current {
                    0
                } else if v.meta.pool == Pool::PendingLead
                    && r.try_get::<Option<i64>, _>("valid_until")?
                        .is_none_or(|t| now < t)
                {
                    1
                } else if past.is_some() {
                    2
                } else {
                    continue;
                };
                if automatic && (group != 0 || r.try_get::<bool, _>("restricted")?) {
                    continue;
                }
                let text: String = r.try_get("text_content")?;
                let mut highlights = vec![];
                let mut coverage = 0;
                for term in &terms {
                    let spans = ranges(&text, term);
                    if !spans.is_empty() {
                        coverage += 1;
                        highlights.extend(spans)
                    }
                }
                highlights.sort_by_key(|s| (s.byte_start, std::cmp::Reverse(s.byte_end)));
                let mut end = 0;
                highlights.retain(|s| {
                    if s.byte_start < end {
                        return false;
                    }
                    end = s.byte_end;
                    true
                });
                if highlights.is_empty() {
                    continue;
                }
                let hash = sha256(text.as_bytes());
                if r.try_get::<&[u8], _>("text_sha256")? != hash {
                    return Err(Error::Invalid);
                }
                let key = (group, hex::encode(hash));
                scanned += 1;
                let id: String = r.try_get("chunk_id")?;
                if let Some((_, hit)) = unique.get_mut(&key) {
                    hit.sources.push(id);
                    continue;
                }
                let score: f64 = r.try_get("score")?;
                let rank = score * (1.0 + v.weight as f64 / 100.0) - coverage as f64 * 10.0;
                let hit = Hit {
                    version: v,
                    chunk_id: id.clone(),
                    sources: vec![id],
                    clause_path: r.try_get("clause_path")?,
                    paragraph_index: r.try_get("paragraph_index")?,
                    byte_start: r.try_get("byte_start")?,
                    byte_end: r.try_get("byte_end")?,
                    text_sha256: key.1.clone(),
                    token_estimate: r.try_get("token_estimate")?,
                    text_content: text,
                    highlights,
                };
                unique.insert(key, (rank, hit));
            }
        }
        let mut sorted: Vec<_> = unique.into_iter().collect();
        sorted.sort_by(|((a, _), (x, h)), ((b, _), (y, k))| {
            a.cmp(b)
                .then(x.total_cmp(y))
                .then(h.chunk_id.cmp(&k.chunk_id))
        });
        let duplicates = scanned - sorted.len() as u32;
        let mut left = request.token_budget.min(8192);
        let (mut selected, mut over, mut capped) = (0u32, 0u32, 0u32);
        let mut space = 48000usize;
        let mut sources = vec![];
        for ((group, _), (_, h)) in sorted {
            sources.push(h.sources.clone());
            if h.token_estimate > left {
                over += 1;
                continue;
            }
            let bytes = serde_json::to_vec(&h)?.len() + 1;
            if bytes > space || selected >= 32 {
                capped += 1;
                continue;
            }
            space -= bytes;
            left -= h.token_estimate;
            selected += 1;
            match group {
                0 => groups.verified_current.push(h),
                1 => groups.pending_leads.push(h),
                _ => groups.historical_matches.push(h),
            }
        }
        groups.excluded = over + capped + duplicates;
        let params=json!({"term_count":terms.len(),"automatic":automatic,"query_sha256":hex::encode(sha256(query.as_bytes())),"as_of":past,"scope":"local","subject":"self","jurisdiction":"CN",
   "budget":request.token_budget,"effective_budget":request.token_budget.min(8192),"tokenizer":zh::VERSION,"dictionary":zh::dictionary_digest(),"sources":sources}).to_string();
        let excluded =
            json!({"duplicate":duplicates,"token_budget":over,"response_limit":capped}).to_string();
        let mut w = self.writer.lock().await;
        let mut tx = w.begin().await?;
        sqlx::query("INSERT INTO knowledge_retrieval_audits(parameters_json,hit_count,selected_count,exclusions_json,at_ms) VALUES(?,?,?,?,?)")
    .bind(&params).bind(scanned).bind(selected).bind(&excluded).bind(now).execute(&mut *tx).await?;
        ledger::append(
            &mut tx,
            now,
            "knowledge.search",
            sha256(format!("{params}{excluded}{selected}").as_bytes()),
        )
        .await?;
        tx.commit().await?;
        Ok(groups)
    }
}
