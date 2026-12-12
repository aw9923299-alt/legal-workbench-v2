"""Real UDS and CLI subprocesses, an in-memory KeyProvider, disposable database."""
import json
import plistlib
import os
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = 11
BIN = ROOT / "target/debug"


def check(value, message):
    if not value:
        raise RuntimeError(message)


def probe(env, code, *args):
    p = subprocess.run([BIN / "lw", *args], env=env, capture_output=True, text=True, timeout=10)
    check(p.returncode == code, (args, p.returncode, p.stderr))
    return json.loads(p.stdout) if p.stdout else None


def start(env, sock, *options):
    p = subprocess.Popen([BIN / "examples/offline", *options], env=env)
    for _ in range(100):
        if p.poll() is not None:
            raise RuntimeError("test daemon exited")
        if sock.is_socket():
            status = subprocess.run([BIN / "lw", "status"], env=env, capture_output=True, timeout=8)
            if status.returncode == 0:
                return p
        time.sleep(0.05)
    p.terminate()
    p.wait(timeout=5)
    raise RuntimeError("socket did not become ready")


def preservation():
    with tempfile.TemporaryDirectory(dir=ROOT / ".local/tmp") as temp:
        base = Path(temp)
        home = base / "run"
        env = dict(os.environ, LW_HOME=str(home))
        sock = home / "engine.sock"
        proofs = base / "external"
        db = home / "engine.sqlite"
        old = base / "old.sqlite"
        def backup(*args, password="local synthetic test only"):
            r = subprocess.run([BIN / "lw", "backup", *args], env=env, text=True, input=password+"\n",
                               capture_output=True, timeout=45)
            check(password not in r.stdout+r.stderr and r.returncode == 0, (args, r.stderr))
            return json.loads(r.stdout)
        p = start(env, sock, "--synthetic-pdf")
        try:
            cp = probe(env, 0, "checkpoint", "create", proofs)["proof"]
            check(cp["latest_seq"] == str(SCHEMA), "first checkpoint")
            import contextlib
            with contextlib.closing(sqlite3.connect(db)) as src, contextlib.closing(sqlite3.connect(old)) as dst:
                src.backup(dst)
            old.chmod(0o600)
            drop = home / "vault/workspace/dropzone"
            data = drop / "制度"
            data.mkdir()
            for i in range(3):
                (data / f"制度{i}.md").write_text(f"合成制度 {i} 条")
            (data / "坏.docx").write_text("bad")
            (data / "链接.md").symlink_to(data / "制度1.md")
            (drop / "目录链接").symlink_to(data)
            probe(env, 1, "kb", "import-dir", "目录链接")
            probe(env, 1, "kb", "import-dir", "../")
            batch = probe(env, 0, "kb", "import-dir", "制度")["batch"]
            check(len(batch) == 5 and sum(bool(item["version_id"]) for item in batch) == 3, batch)
            cp = probe(env, 0, "checkpoint", "create", proofs)["proof"]
            check((cp["verified"], cp["latest_seq"]) == (2,str(SCHEMA+3)), cp)
            doctor = ("doctor", "--verify-ledger", "--checkpoint-dir", proofs)
            check(probe(env, 0, *doctor)["proof"]["verified"] == 2, "signature validation")
            frozen = base / "two-checkpoints"
            frozen.mkdir(mode=0o700)
            for f in proofs.glob("*.json"):
                (frozen / f.name).write_bytes(f.read_bytes())
            record = backup("create")["backup"]
            file = home / "backups" / record["filename"]
            check(file.is_file() and file.read_bytes()[:5] == b"LWBK\x01", "backup missing")
            check(probe(env, 0, *doctor)["proof"]["verified"] == 3, "automatic checkpoint")
            drill = backup("verify", file)["drill"]
            check(drill["objects"] == 4 and drill["head_seq"] == str(SCHEMA+3), drill)
            target = base / "restore"
            check(backup("restore", file, "--target", target, "--clear-feishu-tokens")["drill"]["restored"], "restore")
            check((target / "engine.sqlite").exists() and not list((target / "vault/workspace/dropzone").iterdir()), "exclusions")
            original = (drop / "合成合同.docx").read_bytes()
            version = probe(env, 0, "kb", "import", "合成合同.docx")["changed"]["version"]
            edit = dict(paragraph_index=1, clause_path="", kind="ReplaceText", expected="全部价款",
                        replacement="已付款项", comment="合成修改", author="合成法务", utc="2026-12-13T00:00:00Z")
            plan = dict(version_id=version["meta"]["version_id"], edits=[edit])
            exported = subprocess.run([BIN / "lw", "redline", "export"], env=env, text=True,
                                      input=json.dumps(plan), timeout=10, capture_output=True, check=True)
            out = json.loads(exported.stdout)["redline"]
            check(out["applied"] == 1 and not out["skipped_edits"], "Word export")
            check(original == (drop / "合成合同.docx").read_bytes(), "source changed")
            for key in ("docx", "markdown"):
                check((home / "vault/archive" / out[key]).stat().st_mode & 0o777 == 0o444, key)
        finally:
            p.terminate()
            p.wait(timeout=5)
        for suffix in ["-wal","-shm"]:
            Path(str(db)+suffix).unlink(missing_ok=True)
        os.replace(old,db)
        p = start(env,sock)
        try:
            alarm = subprocess.run([BIN / "lw", *doctor[:-1], frozen], env=env, text=True, capture_output=True, timeout=10)
            check(alarm.returncode == 3 and "RollbackDetected" in alarm.stderr, alarm.stderr)
            probe(env, 3, *doctor)
            print("M4 UDS rollback=RollbackDetected exit=3 checkpoints=3 import=3/5 redline=1", drill)
        finally:
            p.terminate()
            p.wait(timeout=5)


def main():
    preservation()
    with tempfile.TemporaryDirectory(dir=ROOT / ".local/tmp") as temp:
        home = Path(temp) / "run"
        env = dict(os.environ, LW_HOME=str(home))
        sock = home / "engine.sock"
        # Every launchd operation is confined to the test directory.
        for action in ("render-launchd", "install-agent"):
            output = Path(temp) / action
            r = subprocess.run([BIN / "lw", "daemon", action, "--output-dir", output],
                               check=True, capture_output=True, text=True, env=env)
            path = Path(r.stdout.strip())
            check(path == output / "local.legal-workbench.v2.plist", "unexpected path")
            cfg = plistlib.loads(path.read_bytes())
            check(cfg["Label"] == "local.legal-workbench.v2" and cfg["RunAtLoad"] and cfg["KeepAlive"], "plist")
            check(cfg["ProgramArguments"] == [str(BIN / "lw-daemon"), "--native"], "agent options")
            subprocess.run(["/usr/bin/plutil", "-lint", path], check=True, env=env)
            subprocess.run([BIN / "lw", "daemon", "uninstall-agent", "--output-dir", output],
                           check=True, capture_output=True, env=env)
            check(not path.exists(), "plist still present")
        probe(env, 1, "status")
        probe(env, 2, "doctor")
        p = start(env, sock)
        try:
            check(home.stat().st_mode & 0o777 == 0o700, "unsafe run directory")
            check(sock.stat().st_mode & 0o777 == 0o600, "unsafe UDS")
            health, vault = probe(env, 0, "status")
            check(health["health"]["wal"] and all(vault["vault"].values()), "startup check")
            result = probe(env, 0, "doctor", "--verify-ledger")
            check(result["ledger"] == {"checked": str(SCHEMA), "first_invalid": None}, "genesis")
            if "--window" in sys.argv:
                app = Path(sys.argv[sys.argv.index("--window") + 1])
                subprocess.run([app, "--smoke-window"], env=env, check=True, timeout=45)
            account = probe(env, 0, "feishu", "status")["accounts"]
            check(account["mode"] == "offline" and not account["accounts"], "real account")
            check(probe(env, 0, "deadlines", "list")["deadlines"]["items"] == [], "deadlines")
            probe(env, 1, "deadlines", "ack", "unknown", "1")
            probe(env, 0, "feishu", "discover")
            s = probe(env, 0, "feishu", "scopes")["scopes"]["items"][0]
            check(s["state"] == "unapproved" and s["days"] == 7, "approval default")
            check(probe(env, 0, "feishu", "sync")["synced"] == 0, "unapproved scope requested")
            probe(env, 1, "feishu", "sync", s["id"])
            probe(env, 0, "feishu", "scope", s["id"], str(s["version"]), "allowed", "30")
            probe(env, 0, "feishu", "sync", s["id"])
            msg = probe(env, 0, "feishu", "messages", s["id"])["messages"]["items"][0]
            check(len(msg["materials"]) == 2 and not any(m["authorized"] for m in msg["materials"]), "file ACL")
            probe(env, 0, "feishu", "disconnect", s["account"])
            probe(env, 1, "feishu", "messages", s["id"])
            check(probe(env, 0, "feishu", "clean-cache", s["account"], "--confirm")["done"] == 1, "cache")
            fixture = next((ROOT / "fixtures/synthetic_corpus_v1").glob("*/01-*"))
            drop = home / "vault/workspace/dropzone" / fixture.name
            drop.write_bytes(fixture.read_bytes())
            probe(env, 1, "kb", "import", "../no.md")
            v = probe(env, 0, "kb", "import", drop.name)["changed"]["version"]
            vid = v["meta"]["version_id"]
            check(not v["current"], "auto verification")
            probe(env, 0, "kb", "verify", vid, "--category", "company_policy",
                  "--from", "2024-01-01", "--by", "合成核验")
            hits = probe(env, 0, "kb", "search", "责任上限")
            check(hits["matches"]["verified_current"], "empty result")
            probe(env, 0, "kb", "rebuild-fts")
            check(hits == probe(env, 0, "kb", "search", "责任上限"), "rebuild mismatch")
            probe(env, 1, "opinion", "run", "contract_review", "无磁带", "责任上限")
            opinion = probe(env, 0, "opinion", "run", "contract_review", "合成演示", "责任上限")["opinion"]
            aid = opinion["artifact_id"]
            check(opinion["archived"] and opinion["replayed"], "archive")
            chunk = opinion["citations"][0]["chunk_id"]
            check("责任上限" in probe(env, 0, "opinion", "excerpt", aid, chunk)["excerpt"]["text"], "excerpt")
            drop.write_text("第8.2条 合作协议", encoding="utf8")
            changed = probe(env, 0, "kb", "import", drop.name)["changed"]
            check(changed["impacted"][0]["artifact_id"] == aid, "missing impact")
            check(not probe(env, 0, "opinion", "detail", aid)["opinion"]["citations"][0]["current"], "stale")
            p.kill()
            p.wait(timeout=5)
            p = start(env, sock)
            probe(env, 0, "doctor", "--verify-ledger")
        finally:
            if p.poll() is None:
                p.terminate()
                p.wait(timeout=5)
        check(not sock.exists(), "socket not released")
        db = sqlite3.connect(home / "engine.sqlite")
        try:
            db.executescript("DROP TRIGGER audit_no_update; UPDATE audit_events SET at_ms=0;")
            db.commit()
        finally:
            db.close()
        p = start(env, sock)
        try:
            result = probe(env, 3, "doctor", "--verify-ledger")
            check(result["ledger"]["first_invalid"] == "1", "tampering undetected")
        finally:
            p.terminate()
            p.wait(timeout=5)
    print("Offline CLI / daemon smoke passed: temporary plists, Fake sync, ACL, disconnect, deadline paging, permissions, index, opinion, citation, replacement, crash recovery, tamper, exit codes.")


if __name__ == "__main__":
    main()
