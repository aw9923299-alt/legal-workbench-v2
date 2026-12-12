"""Check M0 dependency direction, generated contracts and immutable test data."""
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
    "lw-macos": {"lw-kernel"},
    "lw-storage": {"lw-kernel", "lw-crypto"},
    "lw-daemon": {"lw-storage", "lw-macos", "lw-rpc", "lw-crypto", "lw-kernel"},
    "lw-rpc": set(),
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
    require(not re.search(r"^(lw-storage|lw-daemon|sqlx\S*|rusqlite|libsqlite3-sys) ", graph, re.M),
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
ddl = (ROOT / "crates/lw-storage/migrations/0001_init.sql").read_text()
rfc = (ROOT / "docs/RFC-001-local-legal-engine-architecture.md").read_text()
require(ddl in rfc and ddl.count("CREATE TABLE ") == 19, "DDL and RFC disagree")
print("Workspace boundaries, 15 fixture hashes and RFC migration verified.")
