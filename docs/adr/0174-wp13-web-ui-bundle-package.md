# ADR 0174 — WP13 packaged web UI bundle

- Status: accepted 2026-12-26 under the standing owner approval with local fixture evidence and passing CI run [51995863878](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51995863878) ([result](../packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--packaged-web-ui-bundle))
- Decision scope: `scripts/package-ui.py` and `scripts/check-ui-package.py`; no change to the service, its flags, any contract, the schema or dependencies

## Context

[ADR 0156](0156-wp13-serve-web-ui.md) serves a built bundle from `--api-ui-dir` and left packaging open. A service host therefore needed a repository checkout and the Node toolchain. The [MVP task list](../mvp-task-list.md) item 6 names the packaged bundle as open.

## Decision

- The package is a separate `impkeeper-web-ui-<workspace version>.tar.gz` with one top directory holding `web/` (the `--api-ui-dir` directory), `LICENSE`, `THIRD_PARTY_NOTICES.md`, `licenses/` and `SHA256SUMS`. A `.sha256` file for the archive is written beside it.
- The archive is reproducible from equal input files: sorted entries, zero times and owners, fixed modes.
- Packaging fails closed on a missing `index.html`, a symlink or special file, a file name or type the service would refuse, and a shipped package (every non-development package in `package-lock.json`, plus Vite and Rolldown for the helpers they inject) without a notice row for its exact version or a licence text.
- CI builds the archive twice, unpacks it, checks `SHA256SUMS` and compares every file served by a real loopback service with the unpacked file.

## Consequences

- A service host needs only the binaries and the unpacked archive. Upgrading means unpacking a new version and restarting the service.
- The checksums detect damage, not forgery: the archive is not signed. Signing, SBOM, the binaries, the systemd unit and distribution packages remain WP15 (Round 10 Q180).
- Equal bytes are shown for two builds on one host, not across toolchain or zlib versions.
- The licence check requires a non-empty text per shipped package; it does not compare texts with upstream. The list of code-injecting build tools is maintained by hand.
- The service's size and file-count limits are not repeated by the packager; the CI serve check covers them.

## Alternatives rejected

- Embedding the bundle in the binary: couples the Rust build to Node (ADR 0156).
- A full service tarball now: binaries, unit, signing and upgrade behaviour belong to the WP15 release slices.
