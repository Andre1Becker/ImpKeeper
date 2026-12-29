# WP09 · Records 02

[Previous](records-01.md) · [Index](../../WP09-extension-manager.md) · [Next](records-03.md)

## Closure readiness review

**Status (2026-12-21): five fixture-backed scope items accepted; full WP09 closure and Gate D remain open.** This evidence refresh does not change the extension, orchestrator or storage contracts.

- **Scope and budget:** review the [Round 8 decisions](../../../round-8-decisions.md), [extension acceptance checks](../../../work-plan/extensions-migration.md#extension-and-migration-acceptance-checks), and the five accepted results below. Allowed write paths: this brief, the package index and the roadmap; tools: local pinned Rust/Git, existing synthetic fixtures and documentation checks. Cap: 30 minutes for this audit, €0 external spend; no live services, credentials, dependency changes or third-party packages. Token usage is not exposed and was not estimated.
- **Exit check for this review:** rerun the five registered WP09 scenarios and focused test targets on an identified revision; map each accepted fixture result to its boundary; record missing production evidence without marking the package or gate closed; verify the documentation links.

| Acceptance area | Evidence refreshed on `f9b5491` | Not proved by these checks |
|---|---|---|
| Disabled install, project activation and revocation, lazy loading, empty-core operation | `extension-registry`; includes cross-project and removal checks | An opaque approval reference is not proof of approval in the WP02 store. |
| Pins, lockfile, upgrade and rollback | `extension-lockfile`; offline cache, tamper refusal and revocation-safe rollback | Real Git fetch and registry download. |
| Isolated worker, broker and lazy MCP boundaries | `extension-worker`; controlled fixture binary and local MCP transports | Real third-party code and live MCP interoperability; WP02 verification of stored approval references. |
| Restriction-only hooks, agent templates and durable workflows | `extension-workflow`; fixture dispatch and durable restart checks | Measured wall-clock hook behavior or execution of real tools and agents from workflow nodes. |
| Compatibility, provenance, registry/SDK/dev staging and telemetry | `extension-provenance`; staged metadata and synthetic compatibility records | Compatibility against shipped third-party formats, real SDK distribution, and live registry interactions. |

**Actual local results:** `cargo run --locked -p impkeeper-cli -- orchestrator-fixture --scenario <scenario>` exited zero for each of the five named scenarios. Their JSON returned respectively 13, 13, 22, 11 and 10 top-level boolean fields; none was false. `cargo test --locked -p impkeeper-extensions --tests` passed 43 tests; `cargo test --locked -p impkeeper-orchestrator --test extension_registry --test extension_lockfile --test extension_worker --test extension_workflow --test extension_provenance` passed 58; `cargo test --locked -p impkeeper-cli --test extension_worker` passed 2. These are local results (103 tests, zero failures), not new live or remote evidence. Prior slice CI evidence remains in the results below.

**Post-integration closure check (`68e5755`):** The approval-reference gaps in the historical matrix above are no longer open. The [approval verification result](evidence-09.md#approval-verification-result--2026-12-21-accepted-under-the-standing-owner-approval) records the exact WP02 scope checks and refusal tests. The extension crate tests, the six orchestrator extension targets (including `extension_approval_verification`) and the CLI worker target passed again on this revision. The five CLI scenarios above also passed: 13, 13, 22, 11 and 10 top-level boolean checks respectively, none false. [Acceptance-docs CI](https://github.com/Andre1Becker/SynapBench/actions/runs/50786710233) passed on `68e5755`. This is fixture evidence, not a package closure.

### Published-format check: Anthropic brand-guidelines

Tested the unchanged [upstream SKILL.md](https://raw.githubusercontent.com/anthropics/skills/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/brand-guidelines/SKILL.md) with the production `parse_skill_md` from ImpKeeper `bd84fee` (extension contract 6). Input: 2,235 UTF-8 bytes, SHA-256 `1120b3769e2985cefb3d25be981b1f914abeba57ae079b83c20c666c164fa9fe`. Only the public document was downloaded; it was neither vendored nor installed. Budget: one public sample, local offline compilation, no credentials or provider spend.

| Component | Observed result |
|---|---|
| Header | Name `brand-guidelines`, description and license reference matched; absent version and tags remained absent/empty. The license reference was read as text, not resolved. |
| Instruction body | All 1,915 bytes after the closing fence were returned unchanged; instructions were not run. |
| Unsupported metadata (synthetic negative control) | Adding `unsupported: yes` to a copy of the header returned `extension_frontmatter_key`; the original needed no edits. |
| Installation and runtime | Not tested. Parsing this document does not establish package import, activation, visual results, compatibility with other skills, or general YAML support. |

Reproduce from the repository root with the pinned document downloaded to a scratch path (`sample`), `probe` set to a scratch output path, and the default Cargo target directory:

```sh
cargo build --offline --locked -p impkeeper-extensions
rustc --edition=2024 scripts/probes/wp09-brand-guidelines.rs -L dependency=target/debug/deps \
  --extern impkeeper_extensions=target/debug/libimpkeeper_extensions.rlib -o "$probe"
"$probe" "$sample"
```

The [probe](../../../../scripts/probes/wp09-brand-guidelines.rs) checks the source digest before testing the parser. The follow-up package-boundary check is recorded below.

### Published-directory package check: Anthropic brand-guidelines

Tested the complete pinned upstream directory [`skills/brand-guidelines`](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/brand-guidelines) against the production package, install, WP02 review, activation, catalog and load paths from ImpKeeper `1c102af` (extension contract 6, schema 30). The directory holds exactly two files: `SKILL.md` (2,235 bytes, SHA-256 `1120b3769e2985cefb3d25be981b1f914abeba57ae079b83c20c666c164fa9fe`) and `LICENSE.txt` (Apache License 2.0 text, 11,345 bytes, SHA-256 `bc6b3af2f331cbc7fb0da1344efb2cbe5877a31498b4d70dbc7000f3405a1362`). Only these public files were downloaded to a scratch path; they were neither vendored nor executed. The disposable SQLite database lived in scratch, and a fixed clock and an in-memory WP02 approval store with owner re-authentication were used. Budget: two public files, local offline compilation, no credentials, network calls from ImpKeeper or provider spend.

| Component | Observed result |
|---|---|
| Published directory as a package | Not installable as published: the directory has no ImpKeeper manifest, and an installable package needs one. A host adapter must author the manifest. |
| Header to manifest mapping | `name` and `description` map unchanged to manifest `id`/`name`/`description`. Copying the frontmatter `license` sentence (`Complete terms in LICENSE.txt`) into the manifest is refused with `extension_text`; the same manifest with `Apache-2.0` passes, so the license field is the cause. The adapter must also assign a version (upstream declares none; `0.0.0` was used) and a context budget (`max_context_tokens` must be 1–100,000; `2000` was used). The license identifier was read from `LICENSE.txt` by the host, not derived by the parser. |
| Package snapshot and integrity | The unchanged `SKILL.md` and `LICENSE.txt` (inventoried as `other`, never read for execution) passed `validate_package`; integrity digest `69a3caec26c8176989c9efcbb5dc64b411a79f98fc4f45b2df2c74a5a9f0fe1c` for this adapter manifest. Flipping one byte of a copy of `LICENSE.txt` under the original digest returned `extension_integrity_mismatch`. |
| Install, review and activation gates | Project install recorded `installed_disabled` with two inventory rows. Before review, loading returned `extension_not_active`, an activation carrying a valid WP02 activation approval returned `extension_permission_unreviewed`, and the active catalog was empty. After a WP02-approved review of the (empty) permission set, the same activation succeeded. |
| Lazy load | The active catalog listed one entry, and loading returned all 1,915 instruction-body bytes unchanged (479 estimated tokens). The instructions were not followed or run. |
| Not tested | Package import from Git or an archive, other skills in the upstream repository, visual or brand results, model behaviour with the instructions, scripts or assets (this directory has none), global installs, updates, lockfiles and any live registry, MCP or SDK path. |

Reproduce from the repository root with the two pinned files in a scratch directory (`sample_dir`), a fresh scratch directory for the database (`scratch_db`), `probe` set to a scratch output path, and the default Cargo target directory:

```sh
cargo build --offline --locked -p impkeeper-orchestrator -p impkeeper-security
d=target/debug
rustc --edition=2024 -D warnings scripts/probes/wp09-brand-guidelines-package.rs -L dependency=$d/deps \
  --extern impkeeper_extensions=$d/libimpkeeper_extensions.rlib \
  --extern impkeeper_orchestrator=$d/libimpkeeper_orchestrator.rlib \
  --extern impkeeper_security=$d/libimpkeeper_security.rlib \
  --extern impkeeper_core=$d/libimpkeeper_core.rlib -o "$probe"
"$probe" "$sample_dir" "$scratch_db"
```

The [package probe](../../../../scripts/probes/wp09-brand-guidelines-package.rs) checks both source digests and the exact file list first, and refuses a non-fresh database. This is a manual adapter path for one published declarative skill, not an automated importer and not a general claim of Claude Code or Agent Skills compatibility. The follow-up check with scripts and reference files, together with the recorded manifest-authoring rules, is [below](#published-directory-package-check-anthropic-mcp-builder). Real execution, live MCP, registry and SDK evidence and the independent WP15 review remain separate. Hermes migration (Q135) stays with WP15; WP09 and Gate D remain open.

### Published-directory package check: Anthropic mcp-builder

Tested the complete pinned upstream directory [`skills/mcp-builder`](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/mcp-builder) against the production package, install, WP02 review, activation, catalog and load paths. The test used ImpKeeper `74ad3de` (extension contract 6, schema 30) and the host-side [published skill adapter rules](../../../contracts/extension-contracts.md#published-skill-adapter-rules-host-side-manual) recorded with this check. The directory holds 11 files, 159,159 bytes in total:

- `SKILL.md`: 11,129 bytes, SHA-256 `b483b56d6673134497e45489c317f26ae0f1429c194db0297e43073e17e6748c`.
- Five Markdown files under `reference/`.
- Four files under `scripts/`: two Python files, an XML example and `requirements.txt`.
- `LICENSE.txt`: the same Apache License 2.0 text as brand-guidelines.

The probe pins every path and digest. Only these public files were downloaded to a scratch path; they were neither vendored nor executed. The run used a disposable SQLite database, a fixed clock and an in-memory WP02 approval store with owner re-authentication. Budget: one public directory, local offline compilation, no credentials, no network calls from ImpKeeper and no provider spend.

| Component | Observed result |
|---|---|
| Header to manifest mapping | The frontmatter passed the strict subset unchanged. Copying its license sentence returned `extension_text`. The adapter manifest uses the frontmatter `name` and description. Its license is `Apache-2.0`, because `LICENSE.txt` matched the known digest. It uses version `0.0.0`, one `instructions` entry point (`SKILL.md`), no tools, permissions or credentials, and `max_context_tokens` 2,694, the body estimate. `manifest_activation_kind` returned `Skill`, and there is no worker entry point. |
| Inventory kinds and integrity | Kinds were assigned by first path segment: 5 `reference`, 4 `script`, 1 `other` (`LICENSE.txt`), plus `instructions`. `validate_package` passed with integrity digest `d62353a5a623ef9243d94688c2c8fee157901f7824f0b7d643697ca05231106b`. Controls each returned the expected refusal. One flipped byte in `scripts/evaluation.py` under the original digest returned `extension_integrity_mismatch`. Relabelling that script as `other` changed the digest, and keeping the original digest then returned `extension_integrity_mismatch`. Labelling the script `instructions` returned `extension_file_kind`. |
| Content never stored | The adapter hashed a staging copy and deleted it before install. Install, review, activation and load therefore had no package files on disk. The probe selected 28 distinctive marker lines from the 10 non-`SKILL.md` files; the 29-byte requirements file counted as one whole-file marker. None appeared in the snapshot JSON. None appeared in the 966,656 bytes of the database and any WAL/SHM files after the run. A body line of `SKILL.md`, used as a positive control, was found there. The pinned source tree was byte-identical afterwards. |
| Install, review and activation gates | Project install recorded `installed_disabled` with 11 inventory rows whose paths, sizes, digests and kinds matched the pin. Before review, load returned `extension_not_active`, and an activation carrying a valid WP02 activation approval returned `extension_permission_unreviewed`. After a WP02-approved review of the empty permission set, the same activation succeeded. |
| Lazy load | The active catalog listed one entry. Load returned all 10,773 instruction-body bytes unchanged (2,694 estimated tokens). The instructions were not followed. |
| Source controls | One appended byte in `scripts/evaluation.py` aborted on the digest check. An extra file aborted on the file-list check. A non-fresh scratch directory was refused. All three exited 101 before creating a database. |
| Not tested | Running the Python scripts or any MCP server the skill describes, package import from Git or an archive, other upstream skills, model behaviour with the instructions, global installs, updates, lockfiles, licences other than the recognised Apache-2.0 text, and any live registry, MCP or SDK path. |

Reproduce from the repository root with the 11 pinned files in a scratch directory (`sample_dir`), a scratch path that does not yet exist (`scratch_run`), `probe` set to a scratch output path, and the default Cargo target directory:

```sh
cargo build --offline --locked -p impkeeper-orchestrator -p impkeeper-security
d=target/debug
rustc --edition=2024 -D warnings scripts/probes/wp09-mcp-builder-package.rs -L dependency=$d/deps \
  --extern impkeeper_extensions=$d/libimpkeeper_extensions.rlib \
  --extern impkeeper_orchestrator=$d/libimpkeeper_orchestrator.rlib \
  --extern impkeeper_security=$d/libimpkeeper_security.rlib \
  --extern impkeeper_core=$d/libimpkeeper_core.rlib -o "$probe"
"$probe" "$sample_dir" "$scratch_run"
```

The [mcp-builder probe](../../../../scripts/probes/wp09-mcp-builder-package.rs) applies the adapter rules in code local to the probe. This is evidence for one manual adapter path; it does not add an importer to ImpKeeper. A published skill's scripts stay inert metadata here. Running them would need ImpKeeper's own WP02-gated shell or worker tools and is outside this check. **Next WP09 closure evidence:** real execution, live MCP, registry and SDK evidence, and the independent WP15 review remain separate. Hermes migration (Q135) stays with WP15; WP09 and Gate D remain open.
