# Contributing to SynapBench

SynapBench is in planning. Start with the [work plan](docs/work-plan.md) and discuss changes to scope, security boundaries or public interfaces before implementation.

- Write in English. Keep each change focused and explain which requirement it addresses.
- Run `scripts/pre-push.sh` before pushing to run the fast local gate (commit policy, docs links, secret scan and change-specific checks); the remote CI run remains the full gate. See the [local pre-push gate](docs/runbooks/local-gates.md).
- Include reproducible checks and actual results. Distinguish simulated behavior from live tests and note any untested risks.
- Use synthetic examples. Do not include credentials, private project data or sensitive logs.
- Identify third-party material, its source, license and required notices. Submit only material you have the right to contribute.

You retain your copyright. Unless explicitly stated otherwise, contributions intentionally submitted for inclusion are under the [Apache License 2.0](LICENSE), as described in Section 5. No separate contributor license agreement is required.
