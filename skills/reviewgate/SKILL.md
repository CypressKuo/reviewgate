---
name: reviewgate
description: Bounded diff review gate using the `reviewgate` CLI. Use when running pre-commit or PR review on AI-generated changes, running a cross-review loop (e.g. Claude Code x Codex), or triaging a large diff into in-scope vs out-of-scope before human merge.
---

Run the deterministic `reviewgate` CLI before any manual or cross-model review so every loop stays _bounded_ to the task scope and stops cleanly at the round cap.

## Procedure

1. **Run the gate**
   ```bash
   reviewgate check --format agent [--base <ref>] [--scope "<glob>"] [--coverage <lcov.info>] [--mutants <report>] [--min-diff-coverage <pct>] [--run-checks] [--strict]
   ```
   Pass `--scope` whenever the task defines target paths, `--base origin/main` for PR diffs, `--coverage` / `--mutants` when LCOV or mutation reports already exist in the repo, and `--run-checks` when lint verification is requested. If `reviewgate` is missing from `PATH`, run `cargo install --path <reviewgate-repo>/crates/cli` or report the missing binary.

2. **Branch on the verdict and exit code**
   - **`skip` (exit `0`)** — Report that the diff hash is unchanged and stop; spend no review round.
   - **`proceed` (exit `0`)** — Review only `IN_SCOPE` files. Read `ADJACENT` files strictly as context. Leave `OUT_OF_SCOPE` files untouched and surface them in the final summary for the human.
   - **`blocked` (exit `1`)** — Fix only `IN_SCOPE` shortcut findings and failed adapter checks. Suppress a deliberate finding only with a non-empty reason: `reviewgate:allow <rule-id> -- <reason>`. Leave `OUT_OF_SCOPE` edits reverted or flagged for the human, then re-run step 1.
   - **`human_handoff` (exit `2`)** — Stop modifying code immediately and go straight to step 4 with all remaining open items.

3. **Verify test teeth on critical logic (on demand)**
   Run `reviewgate adapters --base <ref>` to get the repo's diff-scoped mutation testing command (`xcmutate`, `Mutflow`/`PITest`, `Stryker`, `mutmut`, or `cargo mutants --in-diff`). Run it on touched domain/business logic when confidence in tests is low; report any surviving mutants as concrete gaps.

   When invoking a second reviewer model (e.g. Codex reviewing Claude Code's changes), pass only the `IN_SCOPE` diff and the `reviewgate check --format agent` output so the reviewer stays bounded to the same scope and remaining round budget.

4. **Output the 30-second human decision sheet**
   Finish with:
   - Verdict, `round/max_rounds`, and short `DIFF_HASH`
   - High-risk and `IN_SCOPE` items needing human eyes (unresolved bugs, surviving mutants, justified `reviewgate:allow` lines)
   - `OUT_OF_SCOPE` files detected (if any)

## Resetting between tasks

Run `reviewgate reset` only when starting a fresh task or PR so the round counter resets cleanly.
