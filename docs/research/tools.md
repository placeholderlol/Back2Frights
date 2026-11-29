# Local analysis tools · 2026-11-29

The source inventory uses Info-ZIP for Deflate64, Python for directory metadata and hashes, libmagic for file identification, and GNU objdump for executable architecture. See the [source inventory](README.md).

## Ghidra provider on Void Linux

Use **REA 6.9.0**, XBPS **Ghidra 12.1.4**, and **OpenJDK 21**. Provider-scoped doctor checks passed with the x86-64 Ghidra native decompiler and OpenJDK 21.0.13.1. REA 6.10.1 rejects Ghidra 12.1.4 because its bridge uses the Ghidra 12.2 prototype API. Switching JDKs cannot resolve that API mismatch.

The compatible REA release is installed under `~/.local/share/back2frights/rea-6.9.0` (with a compatibility symlink `~/.local/share/refrighted -> back2frights` for pre-rename paths). The local `~/.codex/config.toml` registration launches its `node_modules/rea-agents/scripts/rea.mjs mcp` with these settings:

| Variable | Value |
|---|---|
| `GHIDRA_INSTALL_DIR` | `/usr/libexec/ghidra` |
| `JAVA_HOME` | `/usr/lib/jvm/openjdk21` |
| `REA_GHIDRA_CHECKPOINT_DIR` | `/home/tom-void/.local/share/back2frights/ghidra-checkpoints` |

The installed headless launcher is `/usr/libexec/ghidra/support/analyzeHeadless`. Backups of the previous Codex registrations are in `~/.local/share/back2frights/codex-config-before-ghidra.toml` and `~/.local/share/back2frights/codex-config-before-rename.toml`. A running MCP connection picks up these settings on restart.

To check the provider from a shell, invoke the pinned CLI explicitly:

```sh
GHIDRA_INSTALL_DIR=/usr/libexec/ghidra \
JAVA_HOME=/usr/lib/jvm/openjdk21 \
REA_GHIDRA_CHECKPOINT_DIR="$HOME/.local/share/back2frights/ghidra-checkpoints" \
"$HOME/.local/share/back2frights/rea-6.9.0/node_modules/.bin/rea" doctor --provider ghidra --json
```

### Reopen the saved program

Open `/home/tom-void/.local/share/back2frights/input/Scooby.exe` with `open_binary` and `provider_id: "ghidra"`, then use a native query to start the engine. The input matches the `Scooby.exe` SHA-256 in the [PC manifest](pc-files.tsv). REA automatically restores the compatible packed Ghidra Program from the private checkpoint directory; because that `.gzf` checkpoint was saved prior to the Back2Frights rename, its annotated procedure symbols retain their original `ReFrighted_*` names alongside the verified virtual addresses. Use `close_binary` when finished. The input, packed Program and verification evidence are stored outside the checkout.

### Smoke test against the PC executable

- `list_procedures` enumerated 9,154 procedure records. This is Ghidra's recovered inventory, with discovery coverage unknown. Evidence `ev_1e5b4eb14f6de1809f889c181269d2643b4217342afd6725196ca39c24490dc0`.
- `procedure_pseudo_code` returned a C-like body for the PE entry point at `0x55eb48`. GNU objdump independently identified the entry point. Evidence `ev_d5c9c87d38120b1fa9d892ab06e6001563b11cbbff7dfbd881615eb1370a02bb`.
- `xrefs` at `0x56d1ea` returned an incoming reference from `0x55eb48`, where GNU objdump showed a direct call to that address. Evidence `ev_7d21ff2951f85effafdbadb6e9758a7aff4e2d31c6cd06b2f9e0e5f7a9f99425`.

A fresh MCP process launched with the saved Codex registration restored the packed Program and enumerated the same 9,154 records without rerunning auto-analysis. Both sessions closed normally. Evidence `ev_9b4d15568e5a6a343f7800e3d294e97d2a05843220eeb6c74be62356524fbbee`. The local evidence bundles are `verify-initial-evidence.json` and `verify-restore-evidence.json` under `~/.local/share/back2frights/`.
