# Round 10 — Development workflow, testing and release

The owner accepted Q166–Q189 and accepted Q190 with an expanded telemetry scope. No package, account use, schedule or spending is authorized by these decisions. See the [work plan](work-plan.md).

| Question | Source | Decision |
|---|---|---|
| Q166 | Accepted recommendation | Start each package with a brief in `docs/packages/WPxx-<slug>.md`: objective, non-goals, dependencies, allowed files/tools, acceptance tests, budget and reviewer. Record actual results, risks and next steps on completion. |
| Q167 | Accepted recommendation | Assign development models by capability tier: strong reasoning for architecture, security, cryptography, policy, protocol and recovery; capable general models for routine implementation and tests; lighter models for docs, fixtures and mechanical refactors. Use an independent reviewer for critical packages. Check availability and cost per package; do not fix vendors. |
| Q168 | Accepted recommendation | Use trunk-based integration with short-lived branches or worktrees per package, linear history, required checks and no force-push to main. Main stays buildable. |
| Q169 | Accepted recommendation | Use Conventional Commits and DCO `Signed-off-by`; signing is optional. DCO is not a CLA. Update `CONTRIBUTING.md` when this policy takes effect. |
| Q170 | Accepted recommendation | Run a defined CI check set on push and PR: formatting, lint, type checks, unit and contract tests, dependency license/advisory checks (`cargo-deny`), migrations/schema, desktop and web builds, docs links, secret scan. Default CI makes no live provider calls. |
| Q171 | Accepted recommendation | Use layers with distinct purposes: unit, contract, integration with real SQLite/filesystem and simulated workers, end-to-end against a headless service with fixture providers, and opt-in live smoke tests. |
| Q172 | Accepted recommendation | Provide a fixture provider for recorded/redacted replay, streaming, tool calls, malformed output, 429, exhausted quota, unknown reset, timeout, partial stream and disconnect. Inject faults at the adapter boundary. |
| Q173 | Accepted recommendation | Inject clock, randomness and identifiers. Test time zones and DST explicitly. Use explicit signals or virtual time instead of sleeps. |
| Q174 | Accepted recommendation | Derive negative security tests from the threat model: synthetic secret canaries across prompts, logs, checkpoints and exports; cross-project attempts; revoked grants; malformed manifests; fuzz and property tests for parsers, redaction and policy; dependency scans; independent review before stable. |
| Q175 | Accepted recommendation | Measure startup, idle memory, task overhead, streaming latency, compression cost and worker usage on fixed hardware profiles with a reproducible harness. Set regression tolerances after a baseline. Separate local cost from provider latency. |
| Q176 | Accepted recommendation | Verify the interface with component and interaction tests, automated accessibility checks plus keyboard-only review, visual regression in both themes and desktop WebKit smoke tests on supported distributions. |
| Q177 | Accepted recommendation | Treat flaky tests as defects: no silent retries; quarantine only non-critical tests with owner and issue; block critical paths at release; diagnose recurring flakiness. |
| Q178 | Accepted recommendation | Use SemVer for runtime and packages. Version database schema, events, API, handover, manifest and extension protocol separately, with documented deprecation windows. Safe data migrations apply before 1.0. |
| Q179 | Accepted recommendation | Use alpha, beta and stable channels (nightly optional); stable requires all gates. Commit to a cadence only once capacity is known. Security fixes cover the latest stable and previous supported minor. |
| Q180 | Accepted recommendation | Package for Linux in order: tarball, Debian/Ubuntu, Fedora/RPM, Arch. Container image optional. The daemon serves the web UI. No mandatory Docker or cloud service. |
| Q181 | Accepted recommendation | Default to `systemd --user` with config in `~/.config/synapbench/` and data in `~/.local/share/synapbench/`. Foreground mode for development and containers. Logs through journald. One binary with installed web assets and CLI. |
| Q182 | Accepted recommendation | Record schema version, create an encrypted backup before upgrade, refuse unsupported downgrade without a restore, test upgrade and restore from the previous release, and treat rollback as previous binary plus restored backup. |
| Q183 | Accepted recommendation | Release locked dependencies, checksums, signed artifacts, an SBOM and available build provenance. Reproducible builds are a goal, not an initial guarantee. |
| Q184 | Accepted recommendation | Allowlist permissive licenses (MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode, MPL-2.0 subject to obligations). Disallow GPL/AGPL/LGPL in distributed binaries by default. Exceptions need a recorded owner decision; dev-only tools are assessed separately. |
| Q185 | Accepted recommendation | Package done requires executed acceptance tests, green CI, no open critical/high security findings, updated docs, tested migrations/restore, ADRs, independent review for critical packages and a changelog entry. Release done adds upgrade and restore verification from the previous release and documented accepted risks. |
| Q186 | Accepted recommendation | Ship quickstart, installation, remote access, vault recovery, backup/restore, operations runbook, user guide, extension author guide, architecture and ADRs, Hermes migration guide, troubleshooting, security policy and third-party notices. |
| Q187 | Accepted recommendation | Live provider tests run only with owner-authorized accounts, cost ceilings and opt-in; never in default CI; secrets never committed; record date, model and cost. Report missing live evidence as a gap. |
| Q188 | Accepted recommendation | Provide issue/PR templates, Contributor Covenant code of conduct, private security disclosure with coordinated disclosure, DCO, `CODEOWNERS` for policy, vault, cryptography and migrations, and a public roadmap. |
| Q189 | Accepted recommendation | Use SynapBench for non-critical development tasks after MVP, track friction as issues, and never block releases on dogfooding. |
| Q190 | Accepted with owner expansion | Record comprehensive telemetry for every task and phase. See the measurement scope below. |

## Q190 — Telemetry scope (owner expansion)

Capture measurements at request, tool, phase, task, attempt, session, agent, workflow and project levels. Every value is labelled measured/provider-reported, calculated, estimated or unknown.

| Scope | Required measurements |
|---|---|
| Model requests | Input, output, reasoning, cached-read, cache-write and uncached tokens where reported; cache hit and miss counts; cache hit rate; time to first token; stream and total latency; output tokens/s and total throughput; reasoning tokens/s if separable; finish reason; requested versus effective effort; errors, retries and HTTP status. |
| Reasoning/thinking phases | Reasoning duration and token counts where separable, effort level, whether a reasoning summary exists. Never store or display hidden chain-of-thought content. |
| Tools and workers | Queue and execution time, exit status, CPU time, peak memory, output size, raw versus filtered size, timeout and cancellation. |
| Tasks and attempts | Queue, planning, execution, verification, active time and wall time; waiting time by reason; retries; restarts; subagent aggregate and parallel time; checkpoints; rotations; compressions; failovers; success and verification evidence. |
| Context and optimization | Compression tokens in/out, duration and cost; retrieval and indexing latency; classification calls (System 1) latency and cost; context utilization per request; gross savings, overhead and net benefit. |
| Cost | Actual provider-reported cost where available and estimated cost otherwise, currency and pricing snapshot version, budget consumed and remaining. |

Retain per-project isolation, secret redaction, configurable retention, aggregation, export and deletion. Default collection stores metadata and redacted values, not prompts or raw outputs.
