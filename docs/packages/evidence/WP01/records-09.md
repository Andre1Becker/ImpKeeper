# WP01 · Records 09

[Previous](records-08.md) · [Index](../../WP01-foundation.md)

## Slice proposal — Q6 opt-in maintainability report

- **Objective:** add an opt-in local report, `scripts/maintainability-report.py` (stdlib Python 3, no new dependencies), that compares the working tree against a supplied `--base <git-rev>` revision and prints per changed path the old lines, new lines, delta and category. It prints totals by category, an overall total and change shape, and lists unknown paths explicitly. Prove the behavior with a deterministic stdlib unittest fixture test under `scripts/tests/`.
- **Classification rules (documented in the script, first match wins):** `fixtures` for a `fixtures` path segment or `fixture` in the basename; `tests` for `tests`/`__tests__` segments, `test_` prefix, `_test.<ext>` suffix or `.test.`/`.spec.` names; `docs` for `docs/`, `.md`/`.rst` or README/LICENSE/CHANGELOG/CONTRIBUTING/GLOSSARY basenames; `source` for code extensions; `config` for config extensions and Makefile/Dockerfile; everything unmatched is `unknown` and printed under `Unknown paths`.
- **Change shape:** when the total delta is 0 and at least one file grew while another shrank, the report states `pure move (net-neutral; +N and -N across files)`. Per-file old/new/delta rows are always shown.
- **Non-goals:** no CI, pre-push, schedule or monitoring wiring; no pass/fail threshold on size growth (exit status 0 for every successful report, nonzero only for invalid input/git failure); no blanket refactor; no extraction of the CLI fixture; no edits to existing scripts/tests, workflows, `code-quality.md` or other docs; no commit or push; no new dependencies.
- **Allowed files:** new `scripts/maintainability-report.py`, new `scripts/tests/test_maintainability_report.py`, new `docs/packages/evidence/WP01/records-09.md`.
- **Exit codes:** 0 report produced; 1 invalid base revision, not a git work tree or git read failure; 2 invalid command line (argparse).
- **Acceptance checks mapped to script behavior and tests:**
  - Growing fixture with category, old/new and delta: `test_growing_fixture_reported_with_category_and_delta` — `tests/fixtures/sample_fixture.txt` 3 → 5 lines, `fixtures`, `+2`, `Change shape: growth (+2 lines)`, exit 0.
  - Pure move reported as net-neutral without hiding per-file deltas: `test_pure_move_is_net_neutral_and_shows_per_file_deltas` — `src/shrink.rs` 6 → 2 (`-4`) and `src/grow.rs` 2 → 6 (`+4`), `Change shape: pure move (net-neutral; +4 and -4 across files)`, no growth shape.
  - Unrecognized path shown explicitly as `unknown`: `test_unknown_path_is_shown_explicitly` — `records/mystery.weird` 1 → 3 (`+2`), category `unknown`, listed under `Unknown paths (1)`.
  - Invalid base exits nonzero without a report: `test_invalid_base_exits_nonzero_without_report` — exit 1, stderr `invalid base revision`.
  - Syntax check: `python3 -m py_compile scripts/maintainability-report.py scripts/tests/test_maintainability_report.py`; test run: `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` exits 0.- **Budget:** one implementer, one independent reviewer; local fixture checks only, no paid services, live devices or CI runs.

## Implementation notes

- **Files changed:** new `scripts/maintainability-report.py` (252 lines, executable 755), new `scripts/tests/test_maintainability_report.py` (149 lines), new `docs/packages/evidence/WP01/records-09.md`. No existing files or workflows were modified. Changes left uncommitted for parent review.
- **Review fixes applied:** the script resolves the repository root with `git rev-parse --show-toplevel` (works when invoked from a subdirectory), reports git read failures as a clean `error: git read failed: …` exit 1 instead of raising, and the test fixture environment pins `GIT_CONFIG_NOSYSTEM=1` and `GIT_CONFIG_GLOBAL=/dev/null`; a fifth test `test_report_from_subdirectory_uses_repo_root` covers subdirectory invocation.
- **Syntax check:** `python3 -m py_compile scripts/maintainability-report.py scripts/tests/test_maintainability_report.py` → exit 0 (no output).
- **Fixture test run:** `python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v` → exit 0, `Ran 5 tests in 0.295s`, `OK`. Passed tests:
  - `test_growing_fixture_reported_with_category_and_delta`
  - `test_invalid_base_exits_nonzero_without_report`
  - `test_pure_move_is_net_neutral_and_shows_per_file_deltas`
  - `test_report_from_subdirectory_uses_repo_root`
  - `test_unknown_path_is_shown_explicitly`
  Tests create disposable temporary git repositories, assert report rows and summary shape, and use no network, services or sleeps. Not added to CI.
- **Graph update:** `graphify update .` → exit 0 (22569 nodes, 70515 edges, 504 communities).
- **Report run on this repo:** `python3 scripts/maintainability-report.py --base 7b412bb` → exit 0 on the clean tree (no `__pycache__`). Base `7b412bb` resolves to `7b412bbdb0b0`; mode is working tree (tracked changes plus non-ignored untracked files). Summary: 235 changed files; total `222,866 → 290,835` lines (`+67,969`), change shape `growth (+67,969 lines)`, `Unknown paths: none`. Category totals: `fixtures` 5 files `24,410 → 27,490` (`+3,080`); `tests` 92 files `135,674 → 143,554` (`+7,880`); `docs` 86 files `4,002 → 49,759` (`+45,757`); `source` 50 files `58,535 → 69,776` (`+11,241`); `config` 2 files `245 → 256` (`+11`); `unknown` 0 files. (An earlier run before cleanup included two `__pycache__` files, 1 unknown path and 237 files; that was a developer-local artifact, not repo content.)
- **CLI fixture measurement (same run):**
  - `crates/impkeeper-cli/src/orchestrator_fixture.rs`: `20,549 → 21,683` lines (`+1,134`, `+5.52%`), category `fixtures`.
  - Related changed CLI fixture files: `crates/impkeeper-cli/src/adaptive_routing_fixture.rs` added `0 → 955`; `crates/impkeeper-cli/tests/adaptive_routing_fixture.rs` added `0 → 926`; `crates/impkeeper-cli/tests/orchestrator_fixture.rs` `2,846 → 2,911` (`+65`).
  - Current CLI fixture family measured with `find crates/impkeeper-cli -name '*fixture*.rs' -printf '%p\n' | sort | xargs wc -l`: 22 files, 38,324 lines total; `orchestrator_fixture.rs` is 21,683 lines (56.6%).
- **CLI fixture decision (recommendation, not started):** the CLI fixture merits its own follow-up slice. Rationale: measured growth is concentrated in `orchestrator_fixture.rs` (`+1,134` lines since `7b412bb`), it is the largest CLI fixture by far (56.6% of the 38,324-line CLI fixture family and larger than the other reviewed files), and the adaptive-routing fixture pair added another 1,881 lines in the same period. This is measured line growth, not a defect count; the report makes the concentration visible enough to justify a separate bounded, behavior-preserving split along a coherent fixture-family boundary with characterization tests. Q6 does not start that slice.
- **Residual risks:** classification is path-heuristic (for example `.txt` or `.rs` under `src/` is `source` unless the basename contains `fixture`); line counting uses `splitlines()` on UTF-8 text with replacement decoding (binary files are not excluded, and a missing trailing newline still counts its last line); comparison is base commit against the working tree, not commit-to-commit, and `--no-renames` reports renames as delete plus add; `pure move` fires for any net-zero change with one growing and one shrinking file, so unrelated offsetting edits also print that label (per-file deltas stay visible); the report has no threshold or CI enforcement by design, so it cannot block growth on its own.

## Result — accepted with fixture evidence

- Status: accepted 2026-12-30 under the standing owner approval for quality slice Q6.
- Implementation commit `5781351`; CI run [52860980821](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52860980821) passed all four jobs (commit-policy, checks, ui, desktop).
- Review: independent reviewer verdict **approve**, no blocking or major findings. The five minor findings were all applied in the implementation before commit: corrected evidence figures (235 changed files, `222,866 → 290,835`, CLI fixture family 22 files), repository-root resolution so the report works from a subdirectory (new fifth test), clean `git read failed` exit 1 instead of a traceback, test environment pinned with `GIT_CONFIG_NOSYSTEM=1`/`GIT_CONFIG_GLOBAL=/dev/null`, and the pure-move heuristic caveat recorded under residual risks. Fixes were behavior-preserving for the report output and covered by the focused unittest; no re-review required.
- Checks: `python3 -m py_compile` exit 0; `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` exit 0 with `Ran 5 tests`, `OK`; clean-tree report run `python3 scripts/maintainability-report.py --base 7b412bb` exit 0 (235 changed files, `+67,969` lines, `Unknown paths: none`); `scripts/pre-push.sh --base 8bb441c` exit 0 over the new script files; `graphify update .` exit 0.
- Decision: the report measures the CLI fixture concentration (`orchestrator_fixture.rs` 21,683 lines, 56.6% of 38,324 lines across 22 CLI fixture files) and recommends a separate bounded, behavior-preserving follow-up slice; that slice was not started here. No CI threshold, monitoring or blanket refactor was added.
