# B5 phone lab browser origin (Q2a)

Status: Accepted under standing owner approval for Q2a only. The owner handed off the previously untracked B5 starter; the original checkout is not modified.

Implementation: `571f701cc025e450c63ced253784cd71582eca21` ([PR #53](https://github.com/Andre1Becker/ImpKeeper/pull/53)). [CI #52914975658](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52914975658) succeeded on that commit: `commit-policy`, `desktop`, `checks`, and `ui`.

Scope: Publish the handed-off starter with the HTTPS origin form used by browsers. Keep the listener address explicit. Change only the starter, focused Python tests and the quality-plan/WP02 evidence. No server policy, CSRF, revocation semantics, shutdown cleanup (Q2b), external providers or live devices.

Budget: One implementer, one independent review and one focused local verification pass after baseline reproduction, plus applicable CI.

Acceptance: At ports 443 and 8443, verify the starter passes an explicit bind port and uses the browser origin in both the allowlist and readiness URL. Check the existing server-side refusal coverage separately. No live B5 evidence claimed.

## Local evidence

- Before the change, the offline launch tests reproduced the port 443 mismatch (`https://127.0.0.1:443` instead of `https://127.0.0.1`); the 8443 case passed.
- `unshare -rn python3 -B -m unittest discover -s scripts/tests -p test_b5_phone_revocation.py -v`: both launch tests passed after the change. These use mocked child processes and temporary files, not a live service or phone.
- `cargo test --locked --offline -j 4 -p impkeeper-security csrf_recovery_refuses_other_sites_and_anonymous_callers`: one existing server fixture passed. No server policy changes.
- `cargo test --locked --offline -p impkeeper-core --test docs_links`: one test passed. Staged Gitleaks scan: no leaks found.
- Independent review: approve, no blocking findings. Confirmed explicit listener port, browser origin and readiness URL, with no change to server authorization or CSRF checks.
- Q2b remains open. Do not treat this starter as ready for a live handoff until shutdown cleanup is hardened.
