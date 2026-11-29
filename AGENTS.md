# Working on Back2Frights

These instructions apply throughout this repository and are shared by Codex and Google Antigravity.

## Before starting a task

- Inspect `git status`, the current branch, recent commits, and active worktrees. Preserve existing changes and coordinate any overlap with another contributor.
- Read [README.md](README.md), [ARCHITECTURE.md](ARCHITECTURE.md), [ROADMAP.md](ROADMAP.md), and [PROGRESS.md](PROGRESS.md). Check the relevant [research notes](docs/research/), [format notes](docs/formats/), and [decisions](docs/decisions/) before revisiting a question.
- Use a separate branch and worktree for each concurrent task. Check existing assignments and paths before editing shared files. Keep another contributor's branch and worktree intact.
- Follow the user's current scope. Work in small steps with a verifiable outcome for each step. Add systems as a milestone and the available evidence require them.
- Make reasonable technical and architectural decisions autonomously when the user's goal is clear; ask focused questions only when genuinely blocked on product direction, missing inputs, or consequential ambiguity.
- Keep platform- and agent-specific orchestration instructions (model selection, subagent topology, reasoning effort, and tool routing) in each platform's own instruction file (such as [GEMINI.md](GEMINI.md) for Google Antigravity) rather than prescribing one agent's workflow in `AGENTS.md`.

## While researching and implementing

- Work from a local copy of the original PC release. Keep the original installation, proprietary binaries and assets, and copies of original code outside the checkout. Use independently created fixtures for committed tests.
- Identify the release or file and record the evidence behind confirmed findings. Mark interpretations that need further evidence as hypotheses and record what could confirm them. Write down earlier attempts when they affect the next step.
- Put investigation results in [docs/research](docs/research/), supported layouts and parser findings in [docs/formats](docs/formats/), and agreed design decisions in [docs/decisions](docs/decisions/). Link related notes so another contributor can continue from the evidence already gathered.

## Before handing work back

- Run the checks relevant to the change and record what you verified. For documentation changes, check the affected links, commands, and claims. For code changes, exercise the affected behavior through its normal entry point.
- Update [PROGRESS.md](PROGRESS.md) and any affected documentation with outcomes, open questions, and dependencies for the next task. Record any checks that remain pending.
- Review the diff for scope and proprietary material. Make a descriptive commit for the task on its branch and leave enough context for another contributor to pick up the work.
