# Local analysis tools · 2026-11-29

REA's live MCP server and the local CLI both reported version 6.10.1. The server reported 274 MCP tools. Its read-only capability query, `binary_session(refresh_candidates=true)`, reported no active target and an available artifact-graph provider for package inventory. The catalog also exposes static PE inspection, including imports and resources. Those PE operations were not exercised in this stage.

| Native analysis candidate | Status reported by this REA server |
|---|---|
| Ghidra | Unconfigured. The provider requests GHIDRA_INSTALL_DIR pointing to a supported Ghidra 12.x installation (at least 12.2). |
| Hopper | Configured launcher path missing or non-executable |
| IDA | Adapter registration unconfigured |
| Kuna | Command unconfigured |

These observations apply to this connection. Recheck the provider status when a task needs deep native analysis. The inventory used Info-ZIP for Deflate64 decompression, Python for directory metadata and hashes, and libmagic for file identification. GNU objdump independently identified the executable architecture. No decompiler or running game was required.
