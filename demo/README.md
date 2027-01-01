# Demo: Proof of Detection

A clean pass is only meaningful if the tool actually catches real violations. This folder contains paired `before/` and `after/` snapshots across **Swift, Kotlin, TypeScript, Python, and Rust** to prove `reviewgate` detects every rule and avoids false positives.

## Run Locally

```bash
# Inspect the live terminal report
./demo/run.sh

# Run with strict assertions (also executed in CI)
DEMO_VERIFY=1 ./demo/run.sh
```

`run.sh` copies `before/` into a temporary git repo, commits it, overlays `after/`, and runs:

```bash
reviewgate check --base HEAD --strict --dry-run --format terminal
```

## What It Proves

### True Positives (16 findings + 1 out-of-scope high-risk file)

- `ios/App/Info.plist` — `[HIGH] [out-of-scope]` (touched outside `include = ["src/**"]`)
- `tests/BillingTests.swift` — `[adjacent]` with **per-function** assertion drop (`testRefund: assertions 2 -> 1`) even though file-wide assertions stay `3 -> 3`
- `src/billing.swift` — multi-line comment-only `catch` (`err/swallowed`), `as!` (`type/escape-hatch`), plus a sample surviving mutant from `demo/evidence/missed.txt` (`test/mutant-survived`)
- `src/payment.kt` — `@Suppress(...)` (`lint/suppression`), `!!` (`type/escape-hatch`), `TODO(...)` (`stub/unimplemented`)
- `src/checkout.ts` — `// @ts-ignore` (`lint/suppression`), multi-line comment-only `catch` (`err/swallowed`), `throw new Error('Not implemented yet')` (`stub/unimplemented`), plus 1 uncovered added line from `demo/evidence/lcov.info` (`test/diff-uncovered`)
- `src/sync.py` — `@pytest.mark.skip` (`test/skipped`), `except Exception: pass` (`err/swallowed`)
- `src/lib.rs` — `#[ignore]` (`test/skipped`), `todo!()` (`stub/unimplemented`), plus 1 uncovered added line from `demo/evidence/lcov.info` (`test/diff-uncovered`)

### True Negatives (must NOT be flagged)

- `src/billing.swift` — `handleValid` catch block that actually handles the error
- `src/billing.swift` — `as!` with `// reviewgate:allow type/escape-hatch -- legacy SDK boundary`
- `src/checkout.ts` — `'todo!() #[ignore] as any'` inside a string literal
- `src/lib.rs` — `"#[ignore] todo!()"` inside a string literal
