# reviewgate

A deterministic, zero-LLM **anti-divergence review gate** CLI written in Rust for AI coding agent workflows (Claude Code, Codex, Cursor, Gemini CLI).

It turns the bounded cross-review pattern into a fast local binary across **iOS (Swift), Android (Kotlin), TypeScript/JavaScript, Python, and Rust**:

1. **Canonical Diff Hash Dedup** — skips unchanged diffs (ignores volatile `index <sha>..<sha>` lines) so agents never waste rounds re-reviewing the same code.
2. **Hard Round Cap** — persists review state in `.reviewgate/state.json` (atomic write) and returns exit code `2` (`human_handoff`) once `max_rounds` is exceeded.
3. **3-Way Scope Triage & Risk Sorting** — separates changes into `in-scope`, `adjacent`, and `out-of-scope`, sorting high-risk paths (auth, payments, manifests, lockfiles, CI) to the top.
4. **Diff-Only Shortcut Scanner** — flags newly added skipped tests, lint suppressions, unsafe type casts, swallowed errors, and unimplemented stubs. Supports explicit escape hatches: `reviewgate:allow <rule-id> -- <reason>`.
5. **Ecosystem Adapters** — auto-detects Swift/iOS, Kotlin/Android, TS/JS, Python, and Rust repos and recommends (or runs) native lint and diff-based mutation testing tools.

```mermaid
flowchart LR
  A["git diff / PR"] --> B["reviewgate<br/>Hash Dedup + Round Cap + Scope Triage"]
  B -- "unchanged" --> S["SKIP (exit 0)"]
  B -- "max rounds reached" --> H["HUMAN HANDOFF (exit 2)"]
  B -- "new changes" --> C["Shortcut Scan + Optional Lint Checks"]
  C --> D["Cross-Review (Claude Code × Codex)"]
```

## Quick Start

```bash
# Build & install locally
cargo install --path crates/cli

# Create a starter reviewgate.toml in your repo
reviewgate init

# Check current uncommitted changes against HEAD
reviewgate check --scope "ios/App/Profile/**"

# Check PR diff in compact agent-feedback format
reviewgate check --base origin/main --format agent --strict

# Generate a PR-ready Markdown summary with a Mermaid risk graph
reviewgate check --base origin/main --format markdown

# Show detected ecosystems and recommended diff mutation test commands
reviewgate adapters --base origin/main

# Reset round counter when starting a new task
reviewgate reset
```

## Exit Codes

| Code | Verdict | Meaning |
|---:|---|---|
| `0` | `skip` / `proceed` | Safe to skip (unchanged/empty) or proceed to bounded cross-review |
| `1` | `blocked` | Out-of-scope changes / shortcuts (under `--strict`) or failed lint check |
| `2` | `human_handoff` | Review loop exceeded `max_rounds`; stop modifying and escalate to human |
| `3` | error | Configuration, git, or I/O error |

## Detected Ecosystem Adapters

| Ecosystem | Marker | Recommended Diff Mutation Tool |
|---|---|---|
| iOS (Swift) | `Package.swift`, `*.xcworkspace`, `*.xcodeproj` | `xcmutate --since <base>` |
| Android (Kotlin) | `settings.gradle.kts`, `build.gradle.kts`, `build.gradle` | `Mutflow` (K2 plugin) or `PITest` |
| TypeScript / JS | `package.json` | `npx stryker run --incremental` |
| Python | `pyproject.toml`, `setup.py` | `mutmut run` |
| Rust | `Cargo.toml` | `cargo mutants --in-diff <(git diff <base>)` |

## Shortcut & AST Rules (`tree-sitter`)

When the modified file exists on disk, `reviewgate` parses the full AST with `tree-sitter` (Swift, Kotlin, TypeScript/TSX, Python, Rust) to catch multi-line empty/comment-only catch blocks, avoid false positives inside comments or string literals, and compare before/after assertion counts against the git base revision.

- `test/skipped` — `XCTSkip`, `.disabled(`, `@Ignore`, `@Disabled`, `it.skip(`, `test.skip(`, `@pytest.mark.skip`, `#[ignore]`
- `test/assertion-removed` — AST assertion count dropped compared to the base revision (Swift `XCTAssert*`/`#expect`/`#require`, Kotlin `assert*`/`verify`, TS `expect`/`assert`, Python `assert`/`self.assert*`, Rust `assert*!`)
- `lint/suppression` — `swiftlint:disable`, `@Suppress(`, `@ts-ignore`, `@ts-nocheck`, `eslint-disable`, `biome-ignore`, `# noqa`, `# type: ignore`, `#[allow(`
- `type/escape-hatch` — `as!`, `try!`, Kotlin `!!`, TS `as any` / `: any`
- `err/swallowed` — single-line and multi-line empty/comment-only `catch` / `except ...: pass` blocks (AST-backed when file is on disk)
- `stub/unimplemented` — `fatalError(`, Kotlin `TODO(`, `NotImplementedError`, `todo!()`, `unimplemented!()`

Suppress a deliberate line by providing a reason:

```ts
const raw = sdkPayload as any; // reviewgate:allow type/escape-hatch -- untyped vendor SDK boundary
```

## Agent Skill (`SKILL.md`)

A portable [`skills/reviewgate/SKILL.md`](skills/reviewgate/SKILL.md) is included for Claude Code, Codex, Cursor, Gemini CLI, and Antigravity. Copy or symlink it into your agent's skills directory:

```bash
# Example (Claude Code)
ln -s "$(pwd)/skills/reviewgate" ~/.claude/skills/reviewgate

# Example (Antigravity / Gemini config)
ln -s "$(pwd)/skills/reviewgate" ~/.gemini/config/skills/reviewgate
```

## Architecture

```text
reviewgate/
├── crates/core/       # Pure library: diff parser/hasher, atomic state, triage, shortcuts, adapters
├── crates/cli/        # Thin clap CLI with terminal, markdown, json, and agent renderers
└── skills/reviewgate/ # Portable SKILL.md binding cross-review loops to CLI verdicts
```

## Development

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```
