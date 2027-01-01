#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
BIN="${REVIEWGATE_BIN:-reviewgate}"

if ! command -v "$BIN" >/dev/null 2>&1; then
  if [ -x "${REPO_ROOT}/target/release/reviewgate" ]; then
    BIN="${REPO_ROOT}/target/release/reviewgate"
  elif [ -x "${REPO_ROOT}/target/debug/reviewgate" ]; then
    BIN="${REPO_ROOT}/target/debug/reviewgate"
  else
    echo "error: reviewgate binary not found; run 'cargo build --release' or set REVIEWGATE_BIN" >&2
    exit 1
  fi
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

cp -R "${SCRIPT_DIR}/before/." "$TMP_DIR/"

git -C "$TMP_DIR" init -b main >/dev/null
git -C "$TMP_DIR" config user.email "demo@example.com"
git -C "$TMP_DIR" config user.name "reviewgate-demo"
git -C "$TMP_DIR" add .
git -C "$TMP_DIR" commit -m "before" >/dev/null

cp -R "${SCRIPT_DIR}/after/." "$TMP_DIR/"

cp "${SCRIPT_DIR}/reviewgate.toml" "$TMP_DIR/reviewgate.toml"

# Show the real terminal output against demo/reviewgate.toml (src/** in-scope, tests/** adjacent).
set +e
OUTPUT="$("$BIN" --repo "$TMP_DIR" check --base HEAD --strict --dry-run --coverage "${SCRIPT_DIR}/evidence/lcov.info" --mutants "${SCRIPT_DIR}/evidence/missed.txt" --min-diff-coverage 80 --format terminal 2>&1)"
CODE=$?
set -e

echo "$OUTPUT"
echo
echo "exit_code=${CODE}"

if [ "${DEMO_VERIFY:-0}" = "1" ]; then
  test "$CODE" -eq 1 || { echo "FAIL: expected exit code 1, got $CODE" >&2; exit 1; }

  for expected in \
    "ios/App/Info.plist" \
    "out-of-scope" \
    "testRefund: assertions 2 -> 1" \
    "Diff coverage: 2/4 added executable line(s) covered (50.0%)" \
    "test/diff-uncovered" \
    "test/mutant-survived" \
    "err/swallowed" \
    "test/skipped" \
    "lint/suppression" \
    "type/escape-hatch" \
    "stub/unimplemented"; do
    echo "$OUTPUT" | grep -qF "$expected" || {
      echo "FAIL: missing expected detection: $expected" >&2
      exit 1
    }
  done

  for forbidden in \
    "falsePositiveGuard" \
    "let pattern =" \
    "handleValid" \
    "legacy SDK boundary"; do
    if echo "$OUTPUT" | grep -qF "$forbidden"; then
      echo "FAIL: unexpected false positive matched: $forbidden" >&2
      exit 1
    fi
  done

  COUNT="$(echo "$OUTPUT" | sed -n 's/^Findings (\([0-9]*\)).*/\1/p')"
  test "$COUNT" = "16" || { echo "FAIL: expected exactly 16 findings, got '${COUNT:-none}'" >&2; exit 1; }

  echo "PASS: demo proof-of-detection verified (16 true positives, 0 false positives)"
fi
