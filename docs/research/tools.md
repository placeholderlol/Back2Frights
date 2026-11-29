# Local analysis tools · 2026-11-29

REA's live MCP server and the local CLI both reported version 6.10.1. The server reported 274 MCP tools. Its read-only capability query, `binary_session(refresh_candidates=true)`, reported no active target and an available artifact-graph provider for package inventory. The catalog also exposes static PE inspection, including imports and resources. Those PE operations were not exercised in this stage.

| Native analysis candidate | Status reported by this REA server |
|---|---|
| Ghidra | Unconfigured. The provider requests GHIDRA_INSTALL_DIR pointing to a supported Ghidra 12.x installation (at least 12.2). |
| Hopper | Configured launcher path missing or non-executable |
| IDA | Adapter registration unconfigured |
| Kuna | Command unconfigured |

These observations apply to this connection. Recheck the provider status when a task needs deep native analysis. The inventory used Info-ZIP for Deflate64 decompression, Python for directory metadata and hashes, and libmagic for file identification. GNU objdump independently identified the executable architecture. No decompiler or running game was required.

## Ghidra configuration investigation

A fresh `binary_session(refresh_candidates=true)` reported `ghidra: unavailable / not_configured`. The provider-scoped CLI check below returned `missing_analysis_engine`. A search of the user's home, `/opt`, and `/usr/lib/jvm` found neither a Ghidra launcher nor a public Ghidra release ZIP. On this x86-64 Void Linux host, `ps --version` reported procps-ng 4.0.6. Doctor lists the unrecognized Void distribution as an informational host issue separate from the scoped Ghidra failure. An end-to-end launch on this host remains unverified.

REA 6.10.1 accepts Ghidra 12.x starting at 12.2. For 12.2, use the official release ZIP and verify its digest against the release page before extraction. The Linux x86-64 provider requires the headless launcher and matching native decompiler from that distribution. Ghidra 12.2 declares Java 25 as its minimum. REA checks the host architecture, 64-bit JVM and compiler. [Ghidra release and checksum](https://github.com/NationalSecurityAgency/ghidra/releases/tag/Ghidra_12.2_build) · [Ghidra Java requirements](https://raw.githubusercontent.com/NationalSecurityAgency/ghidra/Ghidra_12.2_build/Ghidra/application.properties) · [REA installation guide](https://github.com/morluto/rea/blob/4dafa3a58e0b7d023798bc669142be0b3f259b43/docs/getting-started/installation.md#ghidra)

The current shell and local Codex REA registration select `/usr/lib/jvm/default-jre` (Java 11.0.25), and `javac` is missing on the shell PATH. There is a candidate under `~/.local/share/horizon-launcher/minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon`. Its `bin/java -version` reports a 64-bit Java 25.0.1 VM and its `bin/javac -version` reports 25.0.1. That launcher-managed runtime can change independently. Compatibility of its module set with a live Ghidra session still needs testing.

### Verify a future installation

1. Extract the verified release into a user-owned directory outside the project. Set the two paths below to that release root and a matching full JDK. Run the scoped check and inspect `scope_checks` for a successful Ghidra result.

   ```sh
   export GHIDRA_INSTALL_DIR=/absolute/path/to/ghidra_12.2_PUBLIC
   export JAVA_HOME=/absolute/path/to/jdk-25
   rea doctor --provider ghidra --json
   ```

2. Give the existing REA MCP registration the same two absolute paths in its server environment. On this machine Codex already has an `[mcp_servers.rea.env]` table in `~/.codex/config.toml` with an explicit `JAVA_HOME` override. Update that value and add `GHIDRA_INSTALL_DIR` there when configuring the provider. Apply the same environment to any other client that launches its own REA server. These settings belong to the local machine.
3. Restart the client/server process and call `binary_session(refresh_candidates=true)` to check that the live server sees the Ghidra candidate as available. For an end-to-end smoke test, open a small independently compiled test binary with `open_binary(provider_id="ghidra", path=...)`, confirm the Ghidra binding and recovered functions, and close the session with `close_binary`. Record the tested Ghidra and JDK versions when this succeeds.
