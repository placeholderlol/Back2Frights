# Google Antigravity Instructions

Read and follow [AGENTS.md](AGENTS.md) for all shared repository rules, including GPL-3.0-or-later licensing ([LICENSE](LICENSE)), evidence standards, clean-room synthetic testing, and branch/worktree discipline.

## Autonomy & Clarification

- Act autonomously on technical, API, and architectural decisions once the user's objective is clear.
- Ask focused questions only when genuinely blocked on product direction, missing inputs, or consequential ambiguity.

## Direct Work vs. Delegation & Parallelism

- Implement directly for small or tightly coupled edits where delegation adds overhead or fragments context.
- Use read-only `research` subagents for broad codebase, binary, or documentation surveys that would clutter the primary context.
- Use `define_subagent` + `invoke_subagent` (choosing model tier and role to match subtask complexity) or `run_workflow` for genuinely independent parallel workstreams (such as disjoint parsers, test suites, or multi-angle reviews).
- Give concurrent writers isolated Git worktrees (or `workspace: "share"` when appropriate) so branches merge cleanly without stepping on shared state.
- Do not start a `/swarm` unless explicitly requested by the user.

## Reverse Engineering & Persistent REA/Ghidra Coordination

- Check [docs/research/](docs/research/), [docs/formats/](docs/formats/), and external local state (`~/.local/share/back2frights/`, including saved evidence bundles, disassembly, and Ghidra checkpoints) before running fresh static analysis.
- Consult [tools.md](docs/research/tools.md) for the Void Linux Ghidra 12.1.4 + pinned REA 6.9.0 setup if the active REA MCP version rejects the local Ghidra line.
- Serialize access to `REA_GHIDRA_CHECKPOINT_DIR` across agents and always close binary sessions cleanly (`close_binary`) when finished.

## Context, Quota & Verification Discipline

- Prefer targeted audit scripts and summary-first inspection over dumping large binary or log outputs into context.
- Validate parsers and decoders against original local PC game data kept outside the checkout while committing only independently authored synthetic fixtures.
- For rendering and graphical milestones, capture temporary verification renders outside the repository (such as under `/tmp/`) and inspect them directly with `read_file` to verify visual fidelity. Keep raw proprietary game files and extracted proprietary assets out of git; commit rendered screenshots only when explicitly requested for `README.md` progress documentation.
- Run the relevant Cargo, lint, and link checks before finalizing, and commit verified increments regularly so quota limits or interruptions never lose completed work.

## Cross-Agent Coordination

- Coordinate cleanly with Codex and other contributors: never discard or overwrite another agent's uncommitted work, branches, or worktrees; inspect, validate, and preserve existing work first.
- Keep [PROGRESS.md](PROGRESS.md) and `docs/` concise and handoff-ready so any contributor or agent can resume without repeating completed investigations.
