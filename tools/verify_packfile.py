"""Independently audit the reference PC packfile with Python's standard library."""

import argparse
import hashlib
import json
from collections import Counter
from pathlib import Path
import struct
import zlib


def require(condition, message):
    if not condition:
        raise ValueError(message)


def audit(path):
    with path.open("rb") as source:
        size = source.seek(0, 2)
        source.seek(0)
        digest = hashlib.file_digest(source, "sha256").hexdigest()
        source.seek(0)
        magic, count = struct.unpack("<4sI", source.read(8))
        require(magic == b"PAK\0", "unexpected archive magic")
        end_of_table = 8 + 12 * count
        require(end_of_table <= size, "directory exceeds archive")
        entries = list(struct.iter_unpack("<III", source.read(12 * count)))
        hashes = Counter(row[0] for row in entries)
        physical_end = end_of_table
        padding = 0
        unpacked_total = 0
        stored_total = 0
        payload_digest = hashlib.sha256()
        repeated_payloads = {key: set() for key, times in hashes.items() if times > 1}
        # Hash decoded bytes in physical order. No extracted data is written.
        for index, (name_hash, offset, length) in sorted(enumerate(entries), key=lambda e: e[1][1]):
            context = f"entry {index}"
            require(physical_end <= offset and offset + length <= size and length >= 8,
                    f"{context}: invalid range")
            require(offset == ((physical_end + 63) & ~63), f"{context}: unexpected alignment/gap")
            padding += offset - physical_end
            physical_end = offset + length
            source.seek(offset)
            tag, expected = struct.unpack("<4sI", source.read(8))
            require(tag == b"!ZLS", f"{context}: unexpected wrapper")
            decoder = zlib.decompressobj()
            entry_digest = hashlib.sha256() if name_hash in repeated_payloads else None
            remaining = length - 8
            produced = 0
            while remaining:
                chunk = source.read(min(32768, remaining))
                require(chunk, f"{context}: truncated stream")
                remaining -= len(chunk)
                decoded = decoder.decompress(chunk)
                produced += len(decoded)
                require(produced <= expected, f"{context}: output exceeds declaration")
                payload_digest.update(decoded)
                if entry_digest is not None:
                    entry_digest.update(decoded)
            require(decoder.eof and not decoder.unused_data and produced == expected,
                    f"{context}: zlib length or end mismatch")
            if entry_digest is not None:
                repeated_payloads[name_hash].add(entry_digest.digest())
            unpacked_total += produced
            stored_total += length
        require(physical_end == size, "trailing archive bytes")
    return {
        "archive_sha256": digest, "archive_bytes": size, "entries": count,
        "directory_end": end_of_table, "unique_hashes": len(hashes),
        "hash_multiplicities": dict(sorted(Counter(hashes.values()).items())),
        "repeated_hash_groups_with_different_data": sum(len(v) > 1 for v in repeated_payloads.values()),
        "repeated_hash_decoded_sha256": {
            f"{key:08x}": sorted(digest.hex() for digest in digests)
            for key, digests in sorted(repeated_payloads.items())
        },
        "hashes_nondecreasing": all(a[0] <= b[0] for a, b in zip(entries, entries[1:])),
        "padding_bytes": padding, "stored_bytes_including_wrappers": stored_total,
        "decoded_bytes": unpacked_total, "physical_order_decoded_sha256": payload_digest.hexdigest(),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("packfile", type=Path)
    print(json.dumps(audit(parser.parse_args().packfile), indent=2))
