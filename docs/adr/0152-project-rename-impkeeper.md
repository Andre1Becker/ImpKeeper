# ADR 0152 — Rename the project from SynapBench to ImpKeeper

- Status: decided and carried out on 2026-12-25 with owner approval 2026-12-25 (mechanical rename commit `e165952`); this resolves the open "Project name" decision in the [work plan](../work-plan.md).
- Context: the work plan left "whether and when to rename" open after the owner proposed the Dungeon Keeper 2 allusion name ImpKeeper (`impkeeper` was free on crates.io and as a GitHub repository name under the owner account on 2026-12-24). Name check on 2026-12-25: `impkeeper`/`ImpKeeper` was free on crates.io, npm and PyPI; no trademark search was done. The distinctive Dungeon Keeper 2 names are EA IP, so only generic and subsystem names are used.
- Decision:
  - Renamed: the Cargo crates (`impkeeper-core` … `impkeeper-cli`), the CLI and worker binaries (`impkeeper`, `impkeeper-extension-worker`, …), the `IMPKEEPER_*` environment variables, the `@impkeeper/*` npm packages, the Tauri application id `org.impkeeper.desktop`, the session cookie `impkeeper_session`, the GitHub repository and the local data/config directories (`~/.config/impkeeper/`, `~/.local/share/impkeeper/`).
  - Keeps the old name, deliberately: the vault magic values `SYNAPBENCH-VAULT` and `SYNAPBENCH-VAULT-BACKUP`; every `synapbench-extension-*-v1` digest domain and the worker payload tag `synapbench-extension-worker-v1`, because existing vaults, lockfiles and recorded digests depend on them; the runner agent identity `synapbench-runner`, because the broker matches stored owner grants on it exactly; the values of `IMPKEEPER_ORIGINATOR` (`synapbench`) and `IMPKEEPER_USER_AGENT` (`SynapBench/0.1`) until a live login confirms new values; the historical evidence, archive, discovery, planned-slices and round decision records; and the CI run links to `github.com/Andre1Becker/SynapBench/...`, which GitHub redirects.
- Consequences:
  - The old `SYNAPBENCH_*` environment variables are not read; operators set the `IMPKEEPER_*` names.
  - Users sign in again because the session cookie name changed (`synapbench_session` → `impkeeper_session`).
  - Browser UI state is taken over from the old localStorage keys.
  - The OAuth client config is still found at the old paths.
  - Existing vaults, backups, extension lockfiles and digests keep validating unchanged.
- Alternatives rejected:
  - Blind search and replace: it would rewrite the persisted and hashed identifiers and break existing vaults, lockfiles, digests and historical records.
  - Keeping environment-variable aliases: the old `SYNAPBENCH_*` names are not read as aliases, so stale configuration fails loudly instead of silently mixing names.
