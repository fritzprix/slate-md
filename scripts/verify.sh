#!/usr/bin/env bash
# verify.sh — the repo's single verification gate (issue #251).
#
# Why a script instead of prose: `.devloops.yml`'s `test_cmd` was bare
# `cargo test`, which compiles under `cfg(test)` — a profile structurally
# blind to test-only dead code and unused test re-exports. The 12
# release-build warnings fixed by PR #250 lived on main for ~10 h across
# 8 merged PRs because no gate ever compiled the NON-test profile.
# This wrapper makes the verification contract executable instead of a
# SKILL.md instruction:
#
#   1. `RUSTFLAGS="-D warnings" cargo check` — non-test compile with
#      warnings fatal (registry/patched deps keep cargo's --cap-lints
#      allow, so only first-party crates can fail the gate).
#   2. `cargo test` — the full suite, unchanged flags (warm cache).
#
# Wire-up (per machine; `.devloops.yml` is intentionally untracked):
#   test_cmd: bash scripts/verify.sh
#
# Postmortem: @harness/POSTMORTEMS/2027-01-01-release-warning-detection-gap.md
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

echo "== verify 1/2: cargo check (warnings fatal) =="
RUSTFLAGS="-D warnings" cargo check

echo "== verify 2/2: cargo test =="
cargo test

echo "== verify: PASS =="