"""Rebuild the packed tables from the original encoding_rs src/data.rs."""

import argparse
import re
import struct
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    tables = Path(__file__).parent / "src" / "tables"
    pattern = r"static (\w+): \[(u16|\[u8; 2\]); (\d+)\] = (\[[\d\sA-Fa-fx,\[\]]+\]);"
    expected = set()
    for name, kind, size, body in re.findall(pattern, args.upstream.read_text()):
        count = int(size)
        if count < 1000:
            continue
        values = [int(token, 0) for token in re.findall(r"0x[\da-fA-F]+|\d+", body)]
        layout = f"<{count}H" if kind == "u16" else f"{count * 2}B"
        content = struct.pack(layout, *values)
        path = tables / f"{name.lower()}.bin"
        expected.add(path)
        if args.check:
            if content != path.read_bytes():
                raise SystemExit(f"Table differs from upstream: {path}")
        else:
            path.write_bytes(content)
    if not expected or expected != set(tables.glob("*.bin")):
        raise SystemExit("The set of packed tables differs from upstream")


if __name__ == "__main__":
    main()
