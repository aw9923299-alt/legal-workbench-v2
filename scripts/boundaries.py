"""Check M0 through M5 dependency direction, generated contracts and immutable test data."""
import hashlib
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--locked", "--offline"], cwd=ROOT, text=True)


def require(condition, message):
    if not condition:
        raise SystemExit(message)


allowed = {
    "lw-kernel": set(),
    "lw-crypto": {"lw-kernel"},
    "lw-macos": {"lw-kernel","lw-crypto"},
    "lw-parser": {"lw-kernel"},
    "lw-runtime": {"lw-kernel"},
    "lw-storage": {"lw-kernel", "lw-crypto", "lw-parser"},
    "lw-integrations":{"lw-kernel","lw-storage","lw-crypto"},
    "lw-sim":{"lw-parser","lw-integrations","lw-kernel","lw-storage","lw-macos","lw-runtime","lw-crypto"},
    "lw-daemon": {"lw-integrations","lw-storage", "lw-parser", "lw-runtime", "lw-macos", "lw-rpc", "lw-crypto", "lw-kernel"},
    "lw-rpc": {"lw-kernel"},
    "lw-cli": {"lw-rpc"},
    "lw-desktop": {"lw-rpc"},
}
metadata = json.loads(cargo("metadata", "--no-deps", "--format-version", "1"))
require({p["name"] for p in metadata["packages"]} == set(allowed), "unexpected workspace members")
for package in metadata["packages"]:
    name = package["name"]
    edges = {d["name"] for d in package["dependencies"] if d["name"].startswith("lw-")}
    require(edges == allowed[name], f"invalid workspace dependencies for {name}: {edges}")
for name in ["lw-kernel", "lw-rpc", "lw-cli", "lw-desktop"]:
    graph = cargo("tree", "-p", name, "--edges", "normal,build", "--prefix", "none")
    require(not re.search(r"^(lw-crypto|lw-storage|lw-daemon|lw-parser|lw-runtime|lw-sim|lw-integrations|sqlx\S*|rusqlite|libsqlite3-sys) ", graph, re.M),
            f"{name} pulls in persistence")
for source in (ROOT / "src-tauri").glob("**/*.rs"):
    require(not re.search(r"(sqlite|lw_storage|std::fs::OpenOptions|File::open)", source.read_text(), re.I),
            f"desktop cannot open the database: {source}")
for source in (ROOT / "crates/lw-kernel/src").glob("**/*.rs"):
    require(not re.search(r"std::(fs|net|process|env)|SystemTime|tokio::|sqlx::", source.read_text()),
            f"kernel must stay deterministic: {source}")
for source in (ROOT / "apps/web/src").glob("**/*.ts*"):
    if source.name != "bindings.ts":
        require(not re.search(r"@tauri-apps|\bfetch\(|XMLHttpRequest|WebSocket", source.read_text()),
                f"use only generated bindings: {source}")

hashes = {line.split("  ", 1)[1]: line.split("  ", 1)[0]
          for line in (ROOT / "docs/fixtures.sha256").read_text().splitlines()}
actual = {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
          for p in (ROOT / "fixtures").rglob("*") if p.is_file()}
require(actual == hashes and len(hashes) == 15, "golden fixtures changed")
m0 = (ROOT / "crates/lw-storage/migrations/0001_init.sql").read_bytes()
ddl = m0.decode()
m1 = (ROOT / "crates/lw-storage/migrations/0002_m1_knowledge_and_runtime.sql").read_text()
require(hashlib.sha256((ROOT/"crates/lw-storage/migrations/0002_m1_knowledge_and_runtime.sql").read_bytes()).hexdigest()=="828dfcc41c4f768b9a501d66608a8bde2bf9e6fa621c0c5c5bc95e5781929833", "M1 migration changed")
require(hashlib.sha256((ROOT/"docs/fixtures.sha256").read_bytes()).hexdigest()=="1a4934e7086a88a11919f03da04da63889e6f80c60f69d000bb260b1feae8ddd","fixture pins changed")
require("PRAGMA user_version = 2" in m1, "M1 schema version missing")
rfc = (ROOT / "docs/RFC-001-local-legal-engine-architecture.md").read_text()
require(hashlib.sha256(m0).hexdigest() ==
        "76fc1ca26d6df9f03b405cdf9b467ed7d23a32ff1ea5e3611bf1800e378ac677", "M0 DDL modified")
require(ddl in rfc and ddl.count("CREATE TABLE ") == 19, "DDL and RFC disagree")
m2 = (ROOT / "crates/lw-storage/migrations/0003_m2_sync_deadlines_and_sim.sql").read_text()
require(hashlib.sha256((ROOT / "crates/lw-storage/migrations/0003_m2_sync_deadlines_and_sim.sql").read_bytes()).hexdigest()=="d5d2ac1a5f7afaaccd7a9c18932f4ea27cd7ffd447b1d35ce81684e6c9dde70e","M2 migration changed")
m3=(ROOT/"crates/lw-storage/migrations/0004_m3_reviews_dispatch_ocr_and_workbench.sql").read_text()
require("PRAGMA user_version = 4" in m3 and m3.count("CREATE TABLE ")==m3.count(") STRICT;"), "M3 schema error")
require("PRAGMA user_version = 3" in m2 and
        m2.count("CREATE TABLE ") == m2.count(") STRICT;"), "M2 must use STRICT tables")
for source in (ROOT / "crates/lw-integrations/src").glob("**/*.rs"):
    body=source.read_text()
    require("tenant_access_token" not in body and "/messages/send" not in body, "no tenant credentials or direct send")
    if "/reply" in body:
        require(source.name=="personal.rs" and "approved: &ApprovedExternalDispatch" in body and "!self.may_send()" in body, "ungated reply")
for source in (ROOT / "crates/lw-sim/src").glob("**/*.rs"):
    require(not re.search(r"KeychainKekProvider|CodexCliRunner|Personal::|Command::new", source.read_text()),
            "simulation must stay offline")
require(hashlib.sha256((ROOT/"crates/lw-storage/migrations/0004_m3_reviews_dispatch_ocr_and_workbench.sql").read_bytes()).hexdigest()=="5c2771f7258f3ef027dea3a23492ed72dcbfaf3b443687af3c8f6bd0d437b9d9","M3 migration changed")
m4=(ROOT/"crates/lw-storage/migrations/0005_m4_redline_backup_and_checkpoints.sql").read_text()
require("PRAGMA user_version = 5" in m4 and m4.count("CREATE TABLE ")==m4.count(") STRICT;")==4,"M4 schema")
require(hashlib.sha256((ROOT/"crates/lw-storage/migrations/0005_m4_redline_backup_and_checkpoints.sql").read_bytes()).hexdigest()=="0c7b21ec74849b8b7e30e356dcd6996d607d5cf81b8837f3dc4329509abde9bb","M4 migration changed")
frozen_m5a = {'0006': 'e691a9bbf3d3d168ee8d61a63ffef9fe32641346d31711f78e4be032363beedc',
    '0007': 'be11b5afec4d9ef64a3d0a0bca46902706f02d13cfb06a24c65bde96a1d20d9f',
    '0008': 'bb7ea314ea8c5f552e99773d47244e0238bf4d64a9fa8a79fca6d179a0eb4c3c',
    '0009': '33732d2df9c72311a8ad909cfc8729503c255a1785d3b33ba5ae9e4ee78224cb',
    '0010': 'befe5d6d66517b9f17e0ba58b8b5ad95f378c6dbfb577232be8605634d26ad72'}
steps = sorted((ROOT / "crates/lw-storage/migrations").glob("00*.sql"))
require([int(path.name[:4]) for path in steps] == list(range(1,13)), "expected consecutive migrations 0001–0012")
for path in steps:
    n=int(path.name[:4])
    if 6 <= n <= 10:
        require(hashlib.sha256(path.read_bytes()).hexdigest() == frozen_m5a[path.name[:4]], f"{path.name} changed")
    if n>5:
        sql=path.read_text()
        require(f"PRAGMA user_version = {n};" in sql and sql.count("CREATE TABLE ")==sql.count(") STRICT;"),path.name)
print("Workspace boundaries, M0–M5A pins, 15 fixture hashes, RFC and STRICT migrations through M5 v12 verified.")
