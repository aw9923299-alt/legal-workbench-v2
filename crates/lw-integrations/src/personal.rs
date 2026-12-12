use super::*;
use TransportError::{Invalid, RateLimited, Unauthorized, Unavailable};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    process::{Command, Stdio},
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};
const SCOPES: &str = "offline_access im:chat:readonly im:message:readonly im:message.p2p_msg:get_as_user im:message.group_msg:get_as_user docx:document:readonly";
const SEND: &str = "im:message im:message.send_as_user";
pub struct Personal {
    pub send_enabled: bool,
    app: String,
    secret: Zeroizing<String>,
    redirect: String,
    pending: Mutex<HashMap<String, (i64, Zeroizing<String>)>>,
}
#[derive(Serialize, Deserialize)]
struct Tokens {
    #[serde(default)]
    can_send: bool,
    access: String,
    refresh: String,
    expires: i64,
}
impl Drop for Tokens {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
    }
}
pub struct Client(Tokens);
fn identifier(s: &str) -> Remote<&str> {
    if s.is_empty()
        || s.len() > 256
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err(Invalid);
    }
    Ok(s)
}
fn str_at<'a>(v: &'a Value, k: &str) -> Remote<&'a str> {
    v[k].as_str().filter(|s| !s.is_empty()).ok_or(Invalid)
}
fn number(v: &Value) -> Remote<i64> {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .ok_or(Invalid)
}
fn challenge(v: &str) -> String {
    B64.encode(sha256(v.as_bytes()))
}
impl Personal {
    pub fn new(app: String, secret: String, redirect: String) -> Remote<Self> {
        identifier(&app)?;
        if secret.trim().is_empty() {
            return Err(Invalid);
        }
        let url = Url::parse(&redirect).map_err(|_| Invalid)?;
        if (url.scheme() != "https"
            && !(url.scheme() == "http" && url.host_str() == Some("127.0.0.1")))
            || url.fragment().is_some()
        {
            return Err(Invalid);
        }
        Ok(Self {
            app,
            send_enabled: false,
            secret: secret.into(),
            redirect,
            pending: Mutex::default(),
        })
    }
    fn scopes(&self) -> String {
        if self.send_enabled {
            format!("{SCOPES} {SEND}")
        } else {
            SCOPES.to_owned()
        }
    }
    pub fn start(&self, rng: &dyn RngSource, now: i64) -> Remote<OAuthStart> {
        let mut bytes = [0; 64];
        rng.fill(&mut bytes).map_err(|_| Unavailable)?;
        let state = B64.encode(&bytes[..32]);
        let verifier = Zeroizing::new(B64.encode(&bytes[32..]));
        bytes.zeroize();
        let mut url = Url::parse("https://accounts.feishu.cn/open-apis/authen/v1/authorize")
            .map_err(|_| Invalid)?;
        url.query_pairs_mut().extend_pairs([
            ("client_id", self.app.as_str()),
            ("response_type", "code"),
            ("redirect_uri", &self.redirect),
            ("state", &state),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge(&verifier)),
            ("scope", &self.scopes()),
        ]);
        let mut pending = self.pending.lock().map_err(|_| Unavailable)?;
        pending.retain(|_, (expiry, _)| *expiry > now);
        if pending.len() >= 8 || pending.contains_key(&state) {
            return Err(Invalid);
        }
        pending.insert(state, (now + 300000, verifier));
        Ok(OAuthStart { url: url.into() })
    }
    fn consume(&self, state: &str, now: i64) -> Remote<Zeroizing<String>> {
        let (expiry, verifier) = self
            .pending
            .lock()
            .map_err(|_| Unavailable)?
            .remove(state)
            .ok_or(Unauthorized)?;
        if expiry <= now {
            return Err(Unauthorized);
        }
        Ok(verifier)
    }
    pub fn finish(&self, cb: Callback, now: i64) -> Remote<(String, String, SecretBytes)> {
        let verifier = self.consume(&cb.state, now)?;
        if cb.code.is_empty() || cb.code.len() > 4096 {
            return Err(Invalid);
        }
        let token=self.token(json!({"grant_type":"authorization_code","code":cb.code,"redirect_uri":self.redirect,"code_verifier":&*verifier}),now)?;
        let info = Client::open(&token)?.get("authen/v1/user_info", &[])?;
        Ok((
            str_at(&info, "tenant_key")?.into(),
            str_at(&info, "open_id")?.into(),
            token,
        ))
    }
    pub fn refresh(&self, client: &Client, now: i64) -> Remote<SecretBytes> {
        self.token(
            json!({"grant_type":"refresh_token","refresh_token":client.0.refresh}),
            now,
        )
    }
    fn token(&self, mut body: Value, now: i64) -> Remote<SecretBytes> {
        body["client_id"] = json!(self.app);
        if !self.secret.is_empty() {
            body["client_secret"] = json!(&*self.secret)
        }
        let bytes = request("authen/v2/oauth/token", &[], None, Some(body))?;
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| Invalid)?;
        if data.get("code").is_some_and(|v| v != 0) || data.get("error").is_some() {
            return Err(Unauthorized);
        }
        if data["scope"].as_str().is_none_or(|s| {
            s.trim().is_empty()
                || s.split_whitespace().any(|scope| {
                    !self
                        .scopes()
                        .split_whitespace()
                        .any(|permitted| scope == permitted)
                })
        }) {
            return Err(Unauthorized);
        }
        let token = Tokens {
            can_send: self.send_enabled
                && SEND.split_whitespace().all(|k| {
                    data["scope"]
                        .as_str()
                        .unwrap_or_default()
                        .split_whitespace()
                        .any(|s| s == k)
                }),
            access: str_at(&data, "access_token")?.into(),
            refresh: str_at(&data, "refresh_token")?.into(),
            expires: now + number(&data["expires_in"])?.clamp(1, 86400) * 1000,
        };
        Ok(Redacted::new(
            serde_json::to_vec(&token).map_err(|_| Invalid)?.into(),
        ))
    }
}
// Fixed origin, no redirects, cookies, shell or credentials in argv. Only token exchange and approved replies accept bodies.
fn request(
    path: &str,
    pairs: &[(&str, String)],
    access: Option<&str>,
    body: Option<Value>,
) -> Remote<Zeroizing<Vec<u8>>> {
    let token = path == "authen/v2/oauth/token";
    let reply = matches!(
        path.split('/').collect::<Vec<_>>().as_slice(),
        ["im", "v1", "messages", _, "reply"]
    );
    if body.is_some() != (token || reply) || access.is_some() == token {
        return Err(Invalid);
    }
    let mut url = Url::parse("https://open.feishu.cn/open-apis/").map_err(|_| Invalid)?;
    {
        let mut segments = url.path_segments_mut().map_err(|_| Invalid)?;
        segments.pop_if_empty();
        for part in path.split('/') {
            segments.push(identifier(part)?);
        }
    }
    url.query_pairs_mut().extend_pairs(pairs);
    let mut config = Zeroizing::new(format!("url = \"{url}\"\n"));
    if let Some(key) = access {
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.~+/=".contains(&b))
        {
            return Err(Invalid);
        }
        config.push_str("header = \"Authorization: Bearer ");
        config.push_str(key);
        config.push_str("\"\n");
    }
    if let Some(data) = body {
        config.push_str("header = \"Content-Type: application/json\"\ndata-raw = ");
        config.push_str(&json!(data.to_string()).to_string());
        config.push('\n');
    }
    let mut child = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "--disable",
            "--silent",
            "--proto",
            "=https",
            "--max-time",
            "15",
            "--max-filesize",
            "8388608",
            "--write-out",
            "%{http_code}",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Unavailable)?;
    let written = child
        .stdin
        .take()
        .ok_or(Unavailable)?
        .write_all(config.as_bytes());
    let out = child.wait_with_output().map_err(|_| Unavailable)?;
    let mut bytes = Zeroizing::new(out.stdout);
    if written.is_err() || !out.status.success() || bytes.len() < 3 {
        return Err(Unavailable);
    }
    let len = bytes.len() - 3;
    match &bytes[len..] {
        b"200" => (),
        b"429" => return Err(RateLimited),
        b"401" | b"403" => return Err(Unauthorized),
        _ => return Err(Unavailable),
    }
    bytes.truncate(len);
    Ok(bytes)
}
fn data_filename(s: &str, kind: &str) -> String {
    if kind == "image" {
        "消息图片.png".into()
    } else if s.len() <= 512 && kind == "file" {
        s.into()
    } else {
        "消息资源".into()
    }
}
fn error_envelope(bytes: &[u8]) -> bool {
    bytes.starts_with(b"{")
        && serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v.get("code").is_some())
}
fn next(v: &Value) -> Remote<Option<String>> {
    match v["has_more"].as_bool() {
        Some(true) => Ok(Some(str_at(v, "page_token")?.into())),
        Some(false) => Ok(None),
        None => Err(Invalid),
    }
}
impl Client {
    pub fn open(token: &SecretBytes) -> Remote<Self> {
        serde_json::from_slice(token.expose())
            .map(Self)
            .map_err(|_| Invalid)
    }
    pub fn probe_chat(&self, chat: &str) -> Remote<usize> {
        if !chat.starts_with("oc_") {
            return Err(Invalid);
        }
        let data = self.get(
            "im/v1/messages",
            &[
                ("container_id_type", "chat".into()),
                ("container_id", identifier(chat)?.into()),
                ("page_size", "1".into()),
            ],
        )?;
        Ok(data["items"].as_array().ok_or(Invalid)?.len())
    }
    pub fn expiring(&self, now: i64) -> bool {
        self.0.expires <= now + 120000
    }
    fn get(&self, path: &str, pairs: &[(&str, String)]) -> Remote<Value> {
        let bytes = request(path, pairs, Some(&self.0.access), None)?;
        let mut v: Value = serde_json::from_slice(&bytes).map_err(|_| Invalid)?;
        match v["code"].as_i64() {
            Some(0) => Ok(v["data"].take()),
            Some(99991400) => Err(RateLimited),
            _ => Err(Unavailable),
        }
    }
    fn incoming(&self, item: &Value, budget: &mut usize) -> Remote<Incoming> {
        self.parse_message(item, budget, true)
    }
    fn parse_message(&self, item: &Value, budget: &mut usize, resources: bool) -> Remote<Incoming> {
        let id = identifier(str_at(item, "message_id")?)?;
        let opt = |key: &str| {
            item[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
        };
        let updated = number(&item["update_time"]).or_else(|_| number(&item["create_time"]))?;
        let mut m = Incoming {
            id: id.into(),
            body: String::new(),
            updated,
            source_revision: updated,
            parent: opt("parent_id"),
            root: opt("root_id"),
            files: vec![],
            documents: vec![],
            recalled: item["deleted"].as_bool().unwrap_or(false),
        };
        if m.recalled {
            return Ok(m);
        }
        let raw = str_at(&item["body"], "content")?;
        let data: Value = serde_json::from_str(raw).map_err(|_| Invalid)?;
        m.body = data["text"]
            .as_str()
            .or_else(|| data["file_name"].as_str())
            .unwrap_or(raw)
            .to_string();
        if !resources {
            return Ok(m);
        }
        if let Some(key) = data["file_key"]
            .as_str()
            .or_else(|| data["image_key"].as_str())
        {
            let key = identifier(key)?;
            let kind = if data.get("image_key").is_some() {
                "image"
            } else {
                "file"
            };
            let data = match request(
                &format!("im/v1/messages/{id}/resources/{key}"),
                &[("type", kind.into())],
                Some(&self.0.access),
                None,
            ) {
                Err(RateLimited) => return Err(RateLimited),
                Ok(bytes) if !error_envelope(&bytes) && bytes.len() <= *budget => {
                    *budget -= bytes.len();
                    Some(bytes.to_vec())
                }
                _ => None,
            };
            m.files.push(RemoteFile {
                key: key.into(),
                name: data_filename(&m.body, kind),
                data,
            });
        }
        let mut seen = HashSet::new();
        for part in raw.split("https://").skip(1) {
            let Some((host, rest)) = part.split_once("/docx/") else {
                continue;
            };
            if !host.ends_with(".feishu.cn") || host.contains('/') {
                continue;
            }
            let doc = rest
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .ok_or(Invalid)?;
            if doc.is_empty() || !seen.insert(doc) {
                continue;
            }
            if seen.len() > 4 {
                return Err(Invalid);
            }
            let path = format!("docx/v1/documents/{}", identifier(doc)?);
            let meta = self.get(&path, &[])?;
            let revision = number(&meta["document"]["revision_id"])?;
            let body = self.get(&format!("{path}/raw_content"), &[])?;
            if number(&self.get(&path, &[])?["document"]["revision_id"])? != revision {
                return Err(Unavailable);
            }
            let text = str_at(&body, "content")?;
            *budget = budget.checked_sub(text.len()).ok_or(Invalid)?;
            m.documents.push(Document {
                id: doc.into(),
                title: str_at(&meta["document"], "title")?.into(),
                body: text.into(),
                revision,
            });
        }
        Ok(m)
    }
}
impl FeishuTransport for Client {
    fn may_send(&self) -> bool {
        self.0.can_send
    }
    fn send(&self, approved: &ApprovedExternalDispatch) -> Remote<String> {
        if !self.may_send() {
            return Err(Unauthorized);
        }
        let DispatchTarget::ReplyToMessage(id) = approved.manifest().target() else {
            return Err(Invalid);
        };
        let path = format!("im/v1/messages/{}/reply", identifier(id.as_str())?);
        let data = json!({"msg_type":"text","content":json!({"text":approved.body().as_str()}).to_string()});
        let bytes = request(&path, &[], Some(&self.0.access), Some(data))?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| Invalid)?;
        if value["code"] != 0 {
            return Err(Unavailable);
        }
        Ok(str_at(&value["data"], "message_id")?.to_owned())
    }
    fn spot(&self, id: &str) -> Remote<Incoming> {
        let data = self.get(&format!("im/v1/messages/{}", identifier(id)?), &[])?;
        let item = &data["items"][0];
        if item["message_id"] != id {
            return Err(Invalid);
        }
        self.parse_message(item, &mut 0, false)
    }
    fn matches(&self, chat: &str, at: i64, hash: Hash) -> Remote<Vec<String>> {
        let info = self.get("authen/v1/user_info", &[])?;
        let me = str_at(&info, "open_id")?;
        let mut matches = vec![];
        let mut pairs = vec![
            ("container_id_type", "chat".to_owned()),
            ("container_id", identifier(chat)?.into()),
            ("start_time", ((at - 120000) / 1000).to_string()),
            ("end_time", ((at + 120000) / 1000).to_string()),
            ("page_size", "50".into()),
        ];
        for _ in 0..10 {
            let data = self.get("im/v1/messages", &pairs)?;
            for item in data["items"].as_array().ok_or(Invalid)? {
                if item["sender"]["id"] == me
                    && item["msg_type"] == "text"
                    && item["deleted"] != true
                {
                    let content: Value = serde_json::from_str(str_at(&item["body"], "content")?)
                        .map_err(|_| Invalid)?;
                    if sha256(str_at(&content, "text")?.as_bytes()) == hash {
                        matches.push(str_at(item, "message_id")?.into())
                    }
                }
            }
            if let Some(cursor) = next(&data)? {
                pairs.truncate(5);
                pairs.push(("page_token", cursor))
            } else {
                return Ok(matches);
            }
        }
        Err(Unavailable)
    }

    fn discover(&self) -> Remote<Vec<Conversation>> {
        let mut chats = vec![];
        let mut pairs = vec![("page_size", "100".into())];
        let mut seen = HashSet::new();
        for _ in 0..10 {
            let data = self.get("im/v1/chats", &pairs)?;
            for v in data["items"].as_array().ok_or(Invalid)? {
                let id = identifier(str_at(v, "chat_id")?)?;
                chats.push(Conversation {
                    id: id.into(),
                    name: v["name"].as_str().unwrap_or(id).into(),
                    kind: if v["chat_mode"] == "p2p" {
                        "p2p"
                    } else {
                        "group"
                    }
                    .into(),
                });
            }
            let Some(t) = next(&data)? else {
                return Ok(chats);
            };
            if !seen.insert(t.clone()) {
                return Err(Invalid);
            }
            pairs.truncate(1);
            pairs.push(("page_token", t))
        }
        Err(Invalid)
    }
    fn page(&self, w: &Window) -> Remote<Batch> {
        let mut pairs = vec![
            ("container_id_type", "chat".into()),
            ("container_id", w.conversation.clone()),
            ("sort_type", "ByCreateTimeAsc".into()),
            ("start_time", (w.start / 1000).to_string()),
            ("end_time", (w.end / 1000).to_string()),
            ("page_size", "50".into()),
        ];
        if let Some(t) = &w.cursor {
            pairs.push(("page_token", t.clone()))
        }
        let data = self.get("im/v1/messages", &pairs)?;
        let mut budget = 16 * 1024 * 1024;
        let items = data["items"]
            .as_array()
            .ok_or(Invalid)?
            .iter()
            .map(|v| self.incoming(v, &mut budget))
            .collect::<Remote<_>>()?;
        Ok(Batch {
            items,
            next: next(&data)?,
        })
    }
}
#[test]
fn pkce_and_one_time_state() {
    struct Fixed;
    impl RngSource for Fixed {
        fn fill(&self, out: &mut [u8]) -> Result<(), PortError> {
            out.fill(3);
            Ok(())
        }
    }
    assert_eq!(
        challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let p = Personal::new(
        "cli_test".into(),
        "synthetic".into(),
        "http://127.0.0.1/cb".into(),
    )
    .unwrap();
    let url = Url::parse(&p.start(&Fixed, 0).unwrap().url).unwrap();
    let fields = url.query_pairs().collect::<HashMap<_, _>>();
    assert_eq!(fields["code_challenge_method"], "S256");
    assert!(!fields["scope"].contains("send"));
    assert!(p.consume("bad", 1).is_err());
    assert_eq!(
        challenge(&p.consume(&fields["state"], 1).unwrap()),
        fields["code_challenge"]
    );
    assert!(p.consume(&fields["state"], 2).is_err());
    p.start(&Fixed, 3).unwrap();
    assert!(p.consume(&fields["state"], 300003).is_err());
    assert!(identifier("../send").is_err());
}
