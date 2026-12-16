# Round 4 — Security, vault and isolation

The owner accepted all Round 4 recommendations together. These are product requirements, not grants to access credentials or infrastructure. WP00 must validate candidate mechanisms; independent review is required for cryptography and sandboxing. See [ADR 0003](adr/0003-runtime-enforced-authority.md).

| Question | Source | Decision |
|---|---|---|
| Q38 | Accepted recommendation | Central policy applies to every sensitive operation, including subagents, skills, plugins, scheduled work, recovery and failover. Models cannot expand their permissions. |
| Q39 | Accepted recommendation | Provide an encrypted built-in vault for website and browser sessions, providers, SSH, Git, databases, devices, MQTT, cloud, networking, certificates, optional TOTP and custom credentials. Support optional KeePassXC, Bitwarden, OpenBao, Linux Secret Service and SSH Agent connections without needless duplication. |
| Q40 | Accepted recommendation | Separate a random master key from its protection. Evaluate XChaCha20-Poly1305, Argon2id, OS randomness, Linux Secret Service, optional TPM 2.0 and explicit headless unlock. Use established libraries, short secret lifetimes, memory clearing where feasible, versioned formats, rotation, locking, encrypted backup and independent recovery protection. |
| Q41 | Accepted recommendation | Offer manual, desktop-session, timed, unattended and strict unlock modes. Unattended grants cover named credentials and workflows, not the whole vault. Wait explicitly for unavailable credentials without retry loops. |
| Q42 | Accepted recommendation | A secret broker validates the request and target, checks approval and injects credentials directly into the authorized worker. Return a sanitized result and record a secret-free audit event. Models receive references, not secrets. |
| Q43 | Accepted recommendation | Scope credential grants by project, agent, tool, target, operation, task, time, approval and workflow. Sharing requires explicit configuration. Knowing a reference confers no rights. |
| Q44 | Accepted recommendation | Use the risk tiers below. Bind consent to the actual operation and parameters. Invalidate it on material change. Support one-time, task, session, timed and persistent scoped grants, one-time or persistent denial, and cancellation. Show and revoke stored grants. |
| Q45 | Accepted recommendation | Offer Observer, Assistant, Developer, Operator, Autonomous and Custom profiles. None bypasses isolation, security or budgets. |
| Q46 | Accepted recommendation | Evaluate namespaces, Bubblewrap, Landlock, seccomp, cgroups v2, systemd controls and optional rootless containers. Separate read, edit, build/test, browser, plugin, infrastructure and MCP worker profiles. No required Docker. Refuse execution when required isolation is missing. |
| Q47 | Accepted recommendation | Use dedicated project browser profiles with separate accounts, persistent or disposable sessions, visible or headless operation, manual or vault login, user-assisted challenges, expiration, deletion, controlled downloads and upload approval. Protect cookies and storage like credentials. Never inherit a personal browser profile automatically. |
| Q48 | Accepted recommendation | Manage named infrastructure connections, agent or vault authentication, SSH host verification, environment-specific command policies, timeout, transfer, read-only inspection, explicit elevation approval and sanitized history. Restrict production more than development. Extend to management APIs later. |
| Q49 | Accepted recommendation | Default to interactive second factors for sensitive accounts. Support assisted challenges, push waits, hardware keys and passkeys where available, protected recovery codes and optional TOTP. Require specific workflow approval for automated TOTP and explain the risk of storing both factors together. |
| Q50 | Accepted recommendation | Authenticate the owner independently of providers. Support passwords, optional TOTP and passkeys where available, device/session expiration and revocation, throttling, secure cookies, CSRF defenses, trusted proxy configuration and critical-action reauthentication. No cloud account required. Consider external identity providers later. |
| Q51 | Accepted recommendation | Isolate files, tasks, sessions, search, embeddings, browser profiles, tool rights, artifacts, checkpoints and telemetry by project. Subagents inherit no broader access. Share only general preferences and knowledge, approved global skills, common configuration and explicitly granted credential references. |
| Q52 | Accepted recommendation | Preserve instruction provenance. Treat web, email, downloads, external repositories, tool and MCP output, plugins, imported skills and generated instructions as untrusted. Enforce data-flow and side-effect checks independently of any classifier. |
| Q53 | Accepted recommendation | Provide a security dashboard for grants, approvals, credential use, targets, authentication, blocked actions, sandbox violations, browser and remote sessions, plugins, transfers and policy changes. Allow direct revocation. Keep append-only redacted audit events with retention and safe export. |
| Q54 | Accepted recommendation | Provide model-independent emergency stop via desktop, web, CLI and local service management. Suspend orchestration, block new tasks, tools and model requests, stop managed workers where safe, revoke temporary grants, lock the vault and disconnect managed remote sessions. Preserve audit and recovery evidence. Reconcile uncertain effects before resuming; completed effects are not undone. |

## Approval defaults

| Risk | Example | Default |
|---|---|---|
| R0 Observe | Inspect authorized files or status | Allow in scope |
| R1 Low | Approved tests or temporary artifacts | Allow in the required sandbox |
| R2 Modify | Edit project files or configuration | Apply project policy |
| R3 Sensitive | Install dependencies, administer a remote host or publish | Ask unless narrowly pre-authorized |
| R4 Critical | Irreversible action, financial transaction or security policy change | Require explicit high-assurance approval |

An unanswered or ambiguous prompt is not consent. Unlocking the vault does not approve an operation. [Round 5](round-5-decisions.md) defines waiting reasons (Q57) and selective recovery after owner release (Q74).
