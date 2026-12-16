# SynapBench WP00 spikes

Disposable experiments for WP00 prototypes **2a–2f**, constrained by the [1c threat model](../docs/discovery/1c-threat-model.md) and the [prototype interface contracts](../docs/discovery/2-prototype-contracts.md). All evidence here is **fixture/local evidence only**: no live provider accounts, no credentials, no paid calls, no remote deployment.

Every spike directory has its own `README.md` with the question, commands, observed output, limits and verdict, plus `observed-results.json` from the recorded run.

| Spike | Command | Result | Verdict |
|---|---|---|---|
| [2a recovery](2a-recovery-prototype/README.md) | `cd 2a-recovery-prototype && python3 run_scenarios.py` | 7 scenarios passed: crash before/after checkpoint commit, prepared/dispatched/journal windows, read-back reconciliation, unknown-outcome block and owner decision; 1 effect row in every scenario | VALIDATED (fixture) |
| [2b provider](2b-provider-prototype/README.md) | `cd 2b-provider-prototype && python3 run_tests.py` | 19 checks passed (9 cases × 2 adapter contracts + sanitization scan) | VALIDATED (fixture contract only; live proof pending WP03/MVP) |
| [2c isolation](2c-isolation-prototype/README.md) | `cd 2c-isolation-prototype && python3 run_tests.py` | 13 checks passed: traversal/absolute/symlink/hardlink/foreign artifact/credential denials, broker injection, fail-closed redaction, zero canary hits across DB/WAL/export/log | VALIDATED (fixture policy/redaction) |
| [2d storage/replay](2d-storage-replay/README.md) | `cd 2d-storage-replay && python3 run_tests.py` | 6 checks passed: 12 crash points around commit, backup/restore, cursor replay without gaps/duplicates, tamper/cross-project/future rejection, retention resync | VALIDATED (fixture) |
| [2e deployment/privacy](2e-deployment-privacy/README.md) | `cd 2e-deployment-privacy && python3 run_tests.py` | 7 checks passed across all 4 modes: refusals, unix socket 0600, TLS auth, one-time enrollment, revocation closes SSE, fake-clock expiry, reauth, proxy spoofing ignored, zero outbound connections | VALIDATED (loopback fixture; real second device deferred to MVP) |
| [2f UI feasibility](2f-ui-feasibility/README.md) | see README (`npm install && npm run build`, `cargo build`, `python3 run_bench.py`) | Chromium 159 vs Tauri 2/WebKitGTK 2.54.3, 3 runs each, zero errors: 20k-row virtual list 18 DOM nodes; Monaco mount 42.5/62 ms, setValue 3.9/8 ms; CodeMirror 18.4/22 ms, 22.2/60 ms; xterm 2k lines 27/55 ms | VALIDATED (fixture scope, caveats) |

Run all Python spike tests (2a–2e):

```bash
for d in 2a-recovery-prototype 2b-provider-prototype 2c-isolation-prototype 2d-storage-replay 2e-deployment-privacy; do
  (cd "$d" && python3 run_*.py) || exit 1
done
```

2f requires Node/npm, Cargo and a Wayland display; see its README. Build artifacts (`node_modules/`, `dist/`, `src-tauri/target/`, `reports/`) are ignored.
