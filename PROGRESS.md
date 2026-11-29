# Project state · 2026-11-29

ReFrighted can enumerate, inspect and extract assets on demand from the fingerprinted PC packfile. The Rust library is the first implemented component. [Reader guide](docs/packfile-cli.md)

| Completed | Evidence |
|---|---|
| Project goals, license and shared agent handoff | [Overview](README.md), [engineering instructions](AGENTS.md), [Antigravity entry point](GEMINI.md) |
| Located and hashed all 5,691 source archive files, compared 15 loose copies | [Source identity and search limits](docs/research/README.md), [manifest](docs/research/pc-files.tsv) |
| Checked the community format description against all 1,603 packfile records | [Layout, independent audit, compression and hash matches](docs/formats/pc-packfile.md) |
| Implemented native Rust library and CLI with synthetic automated tests | [Reader and CLI usage](docs/packfile-cli.md) |
| Investigated REA's deep native-analysis provider configuration | [Ghidra prerequisites, machine state and smoke-test procedure](docs/research/tools.md#ghidra-configuration-investigation) |

## Verification

The Python audit verified all wrapper signatures, ranges, checksums, stream boundaries and decoded sizes. Each of the 13 repeated hashes resolves to 27 records with identical decoded data on this copy. All 13 groups match known loose shaders by both SHA-256 of the decoded content and FNV-1a of the relative path.

On GNU/Linux, an independent consumer of the Rust library opened the original archive once, sorted the entries by physical offset, and streamed them through `copy_entry` to SHA-256. The resulting 2,137,621,461 bytes matched the Python digest in the format notes. Every row in the CLI JSON listing matched the reference directory and wrapper. Individual extraction by index and unique hash produced the same reference digest, ambiguous extraction reported the matching indices, and an existing output file retained its contents.

All nine synthetic tests passed with `cargo test --locked`. All six library tests also passed with CLI dependencies disabled (`--no-default-features`). Formatting and lint checks passed with `cargo fmt --check` and `cargo clippy --all-targets --locked -- -D warnings`. The Windows build and a live Ghidra session remain unverified. No Ghidra installation was found and the active REA registration selects Java 11. The tool note records the local Java 25 candidate.

## Next decision

One bounded next investigation would identify a non-shader entry by its path hash and an independent check of its decoded content. An alternative, if executable evidence becomes necessary, is to install the verified Ghidra distribution and test the provider on a small independently compiled binary. Select the next task under user direction. Retail edition, path normalization and the game's duplicate-selection policy remain open.
