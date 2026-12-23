# Local pre-push gate

`scripts/pre-push.sh` runs the fast local checks for the commits about to be pushed. The remote CI workflow remains the authoritative full gate; this script only moves cheap, deterministic checks forward so a missing DCO trailer, a broken docs link, a script syntax error, a formatting/lint issue or a failing affected test is caught before the push.

Prerequisites: bash >= 4.4, git, python3, GNU tar (for `--null -T -`), and the Rust toolchain for the docs/Rust steps; node/npm with `ui/node_modules` for UI changes; `gitleaks` is optional locally.

## Usage

```bash
scripts/pre-push.sh                    # range origin/master..HEAD (falls back to master)
scripts/pre-push.sh --base 852cbcf     # explicit range base..HEAD
scripts/pre-push.sh --plan             # print detected classes and planned checks only
```

Exit codes: `0` checks passed or nothing to check, `1` a check failed (including setup failures inside the gate), `2` invalid input or unresolved base ref; unexpected tool errors can propagate their status. With no commits in `base..HEAD` the script reports that there is nothing to check. Uncommitted working-tree changes are not covered by the diff-based checks, but the gitleaks snapshot includes tracked and untracked non-ignored files from the working tree.

## What runs

| Change class | Paths | Checks |
|---|---|---|
| Always | all | `scripts/check-commits.sh <base>..HEAD` (DCO + Conventional Commits), `cargo test --locked -p synapbench-core --test docs_links`, gitleaks over a tracked+untracked non-ignored snapshot when `gitleaks` is installed |
| `docs` | `docs/**`, `*.md` | the always checks only |
| `scripts` | `scripts/**` | always checks plus `bash -n` for changed `.sh` and a syntax compile for changed `.py` |
| `ui` | `ui/**` | always checks plus `ui` `format:check`, `lint`, `typecheck`, `npm test`, `policy:check`, `build` (requires `ui/node_modules` from `cd ui && npm ci`) |
| `rust-crates` | `crates/**` (crate-local files) | always checks plus `cargo fmt -p <resolved packages> -- --check`, `cargo clippy --locked --all-targets --all-features -p <resolved packages> -- -D warnings` and `cargo test --locked --all-targets --no-fail-fast -p <resolved packages>`, where the packages are the changed workspace crates plus their reverse dependents resolved through `cargo metadata` |
| `rust-shared` | `migrations/**`, `fixtures/**`, `tests/**`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` | always checks plus `cargo fmt --all -- --check`, workspace strict clippy and full `cargo test --workspace --all-targets --locked --no-fail-fast` |
| `other` | any other path (for example `.github/**`, `deny.toml`) | conservative: same as `rust-shared` |

Mixed commits take the union of the applicable rows. Rename detection is disabled in the diff so a file moved out of a crate still counts for the old crate path. A non-empty commit range whose net diff is empty still runs the commit-policy check. A missing local `gitleaks` prints a skip line and does not fail the gate; CI always runs the secret scan. A docs-only range takes about a second with a warm `target/` (a cold build compiles the `docs_links` test first). The full remote CI sequence (release build, `cargo deny`, the fixture scenario list, license/secret scans, Playwright e2e, desktop wrapper and WebKitGTK smoke) remains the final gate.

## Optional git hook

To run it automatically before every push on this checkout (local configuration only, not committed):

```bash
cat > .git/hooks/pre-push <<'EOF'
#!/usr/bin/env bash
exec "$(git rev-parse --show-toplevel)/scripts/pre-push.sh"
EOF
chmod +x .git/hooks/pre-push
```

The hook uses the default `origin/master..HEAD` range; a failing gate aborts the push.

## Fixture-versus-live boundary

The script is local developer tooling: it makes no live provider calls, uses no credentials and makes no provider network requests. Its own checks are shell/Python/Rust/Node commands over the local checkout (cargo/rustup may still fetch pinned dependencies or the pinned toolchain on a cold cache); the remote CI run is recorded separately in the slice evidence.
