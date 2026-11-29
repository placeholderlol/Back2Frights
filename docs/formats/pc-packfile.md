# PC Packfile.dat

Scope: the PC archive with SHA-256 `1c368444377349c2c9b4214cf6b771ec333d963d730c8bbbabf61c48aa4cc38c`. All integers in the structures below are unsigned 32-bit little-endian. Offsets are in bytes, measured from the start of the archive unless explicitly relative. [Reference inventory](../research/README.md)

## Directory and payloads

| Offset | Length | Meaning |
|---|---:|---|
| 0 | 4 | Signature: ASCII `PAK` followed by a zero byte |
| 4 | 4 | Directory entry count, N |
| 8 | 12 × N | Array of directory records in stored order |

| Offset within record | Length | Meaning |
|---|---:|---|
| 0 | 4 | Stored name hash. Multiple records can carry the same value. |
| 4 | 4 | Absolute offset of the entry's wrapper |
| 8 | 4 | Stored size including the wrapper |

| Offset within entry | Length | Meaning |
|---|---:|---|
| 0 | 4 | ASCII `!ZLS` |
| 4 | 4 | Decoded byte count |
| 8 | stored size − 8 | One zlib stream including its checksum |

The entry index is its zero-based position in the directory. Directory order is independent of physical payload order. To read one entry, validate the directory boundary and the selected half-open interval `[offset, offset + stored_size)` in wide arithmetic. Require room for the wrapper, decode the bounded stream, and check its checksum, exact input consumption and decoded size. Alignment gaps lie outside the stored sizes.

For example, directory index 0 has hash `0x002ff511`, offset 1,220,340,096, stored size 6,813 and decoded size 14,275. Its decoded SHA-256 is `cd77e5b8ac7370956784c7b8c4099a423f62fb7d46a479fb9409cbe79aa31c34`. Hash `0x43eb7ebe` identifies indices 326 through 352 inclusive.

## Evidence and limits

Ekey's 2015 QuickBMS script describes the directory fields, absolute lookup and eight-byte compressed entry wrapper. We used it as a format lead and independently checked the layout and compression against all entries in the fingerprinted PC copy. [Ekey's ZenHAX post](https://zenhax.com/viewtopic.php@t=1682.html)

| Whole-archive observation | Result |
|---|---:|
| File size | 1,281,260,522 bytes |
| Directory records | 1,603 |
| First byte after directory / start of first physical entry | 19,244 / 19,264 |
| Total alignment gaps, including the first | 54,378 bytes |
| Stored bytes including wrappers | 1,281,186,900 |
| Decoded bytes | 2,137,621,461 |
| Distinct stored hashes | 1,265 |
| Hashes occurring once / hashes occurring 27 times | 1,252 / 13 |

The stored hashes are in nondecreasing order. Every raw offset lands directly on a wrapper. In physical order, rounding the previous end up to the next multiple of 64 gives each start, including the first after the directory. The last payload ends exactly at EOF. Each stream reaches zlib end-of-stream with its checksum valid, consumes its full declared range and produces the declared length. Within each repeated-hash group, every decoded payload has the same SHA-256.

A previous local note suggests that low offset bits can hold flags. All six low bits are zero in every offset in this copy, so their meaning when nonzero is unknown. Names for the other 1,252 hashes, general path normalization, the reason for the duplicate records, runtime lookup precedence, and layouts used by other releases remain open. None of these is needed for extraction by directory index. [Prior research leads](../research/README.md#prior-research-leads)

## Reproduce the audit

Run from the checkout with Python 3.11 or newer. Supply a local copy of the file identified in the inventory.

```sh
python3 tools/verify_packfile.py /path/to/pc/Packfile.dat
```

The [independent audit](../../tools/verify_packfile.py) uses Python's struct, zlib and hashlib modules. It validates the directory and physical layout, decodes all entries in bounded input chunks and prints the measurements as JSON. Concatenating the decoded streams in ascending physical offset order gives SHA-256 `4b7b54c2f2470cd41488e693b23d078a81b5a7859b18cd576dde95f0f5a1e8e6`. The audit's alignment and packing checks capture properties of this specimen. They need separate verification for another release.

## Identifying the repeated entries

All 13 repeated-hash groups match loose files under `pc/shaders/`. For each loose shader, the SHA-256 from the original ZIP inventory equals the digest of all 27 decoded payloads with the corresponding hash. Computing 32-bit FNV-1a over the exact ASCII path in the inventory, including `pc/shaders/` and the extension, also reproduces all 13 stored hashes. For example, `pc/shaders/cloth.fxo` produces `0x5ad4141b`. This establishes 13 path-to-content matches. The sample contains only lowercase ASCII shader paths and gives no evidence of how the engine handles uppercase, non-ASCII or alternative separators.

To repeat both comparisons, save the audit JSON as `audit.json` outside the game installation and run this from the checkout with the path to that JSON as the argument to Python:

```sh
python3 - /path/to/audit.json <<'PYTHON'
import csv
import json
import sys

with open(sys.argv[1]) as f:
    groups = json.load(f)["repeated_hash_decoded_sha256"]
with open("docs/research/pc-files.tsv") as f:
    shaders = [r for r in csv.DictReader(f, delimiter="\t")
               if r["path"].startswith("pc/shaders/")]
matches = {}
for row in shaders:
    value = 2166136261
    for byte in row["path"].encode("ascii"):
        value = ((value ^ byte) * 16777619) & 0xffffffff
    matches[f"{value:08x}"] = [row["sha256"]]
assert len(matches) == len(shaders) == 13 and matches == groups
PYTHON
```
