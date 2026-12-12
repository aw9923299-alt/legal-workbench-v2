"""Reproduce the offline GBK double-byte Unicode map (little-endian, zero = invalid)."""
from pathlib import Path
from struct import pack

out = bytearray()
for lead in range(0x81, 0xff):
    for trail in range(0x40, 0xff):
        try:
            cp = ord(bytes([lead, trail]).decode("gbk"))
        except UnicodeDecodeError:
            cp = 0
        out.extend(pack("<H", cp))
(Path(__file__).resolve().parents[1] / "crates/lw-parser/src/gbk.bin").write_bytes(out)
