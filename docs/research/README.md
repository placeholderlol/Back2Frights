# PC source inventory · 2026-11-29

The reference for this stage is the local archive `~/Downloads/First Frights.zip`. Its SHA-256 is `351960a2b7900754144eb887ffa3da0873ef12023f0d4a10c4b23c3b9d08029c` and its size is 2,973,811,866 bytes. This fingerprint identifies the observed copy. Its retail edition, authenticity relative to published media, and equivalence to a completed installation remain unknown.

[pc-files.tsv](pc-files.tsv) lists all 5,691 regular ZIP members by case-preserved path, extension, detected MIME type, uncompressed byte size and SHA-256. The hashes cover the complete uncompressed files. Containers such as the cabinets and packfile each have one row. Their internal objects are outside this inventory.

## Verified layout

Counts and sizes are for files directly inside each directory. The intermediate directory `bin/` contains only the three directories listed below it.

| Directory | Files | Uncompressed bytes | Contents by name |
|---|---:|---:|---|
| Archive root | 13 | 1,489,476,286 | Scooby.exe, two DLLs, an .x86 file, two CABs, a header, layout.bin, three INIs, manual and readme |
| bin/CZ | 2 | 6,992,074 | PDF and RTF |
| bin/EN | 2 | 5,084,930 | PDF and RTF |
| bin/PL | 2 | 7,605,815 | PDF and RTF |
| pc | 1 | 1,281,260,522 | Packfile.dat |
| pc/shaders | 13 | 367,320 | .fxo files |
| pc/sound | 5,658 | 196,549,497 | .raw files |
| **Total** | **5,691** | **2,987,336,444** | |

- `Scooby.exe` is a 3,461,632-byte PE32 Windows GUI executable for Intel i386, with five sections (`file` on the hash-matched local copy, corroborated for architecture by `objdump -f`).
- libmagic classified 298 sound files as Ogg audio. It returned generic binary data for the other 5,360, the 13 shader files and the packfile. A generic result leaves the format open.
- The archive contains both installer-related files and a loose PC data tree. Searching the readable local filesystem for the game title, executable and packfile found a partial tree at `/tmp/first-frights-rea.CtnzMA`. Its executable, packfile and 13 shader files matched the corresponding manifest entries by SHA-256. That temporary path may disappear.
- The previously recorded `~/Games/FirstFrights/disc` and Wine `prefix` paths are absent. No complete unpacked installation was located in this search. No game program or installer was launched.

## Reproduction

Use `sha256sum` on the ZIP to identify the source. Python's `zipfile.ZipFile.infolist()` supplied relative paths, sizes and CRC-32 values. Info-ZIP UnZip 6.00 with Deflate64 support streamed uncompressed bytes using `unzip -p`. The central-directory order matched physical member order, names were unique, and directory entries were skipped. For each file we consumed exactly its declared length, calculated SHA-256 and compared CRC-32 to the directory value. The stream ended at the final boundary with a successful extractor exit. Rows are sorted by path. No data files were written from the stream.

MIME types are libmagic 5.46 guesses using the first 65,536 bytes or the whole file when shorter. To reproduce a single digest in Bash, enable `set -o pipefail` and run, for example, `unzip -p "$HOME/Downloads/First Frights.zip" pc/Packfile.dat | sha256sum`. Expect `1c368444377349c2c9b4214cf6b771ec333d963d730c8bbbabf61c48aa4cc38c`.

## Prior research leads

An earlier local modding note reports a packfile index with 1,603 entries and refers to a work log at `~/Games/FirstFrights/work/MODLOG.md`. It also describes experiments on modified files. The work directory was absent in this search. These are leads from another investigation. Validate the claims against the fingerprinted archive before promoting any field layout to a specification. The note can be found on this machine under `~/.claude/projects/-home-tom-void/memory/first-frights-modding.md`.

The subsequent [PC packfile investigation](../formats/pc-packfile.md) verified the entry count and payload layout, measured duplicate hashes, and tested the proposed offset interpretation across the complete directory.
