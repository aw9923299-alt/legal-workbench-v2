"""Real UDS and CLI subprocesses, an in-memory KeyProvider, disposable database."""
import json
import os
import sqlite3
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/debug"


def check(value, message):
    if not value:
        raise RuntimeError(message)


def probe(env, code, *args):
    p = subprocess.run([BIN / "lw", *args], env=env, capture_output=True, text=True, timeout=10)
    check(p.returncode == code, (args, p.returncode, p.stderr))
    return json.loads(p.stdout) if p.stdout else None


def start(env, sock):
    p = subprocess.Popen([BIN / "examples/offline"], env=env)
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


def main():
    with tempfile.TemporaryDirectory(dir=ROOT / ".local/tmp") as temp:
        home = Path(temp) / "run"
        env = dict(os.environ, LW_HOME=str(home))
        sock = home / "engine.sock"
        probe(env, 1, "status")
        probe(env, 2, "doctor")
        p = start(env, sock)
        try:
            check(home.stat().st_mode & 0o777 == 0o700, "unsafe run directory")
            check(sock.stat().st_mode & 0o777 == 0o600, "unsafe UDS")
            health, vault = probe(env, 0, "status")
            check(health["health"]["wal"] and all(vault["vault"].values()), "startup check")
            result = probe(env, 0, "doctor", "--verify-ledger")
            check(result["ledger"] == {"checked": "1", "first_invalid": None}, "genesis")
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
    print("Offline CLI / daemon smoke passed: permissions, crash recovery, tamper, exit codes.")


if __name__ == "__main__":
    main()
