# Register projects without changing what the service serves

Status: accepted under the standing owner approval (2026-12-27), [WP18](../packages/WP18-conversations.md) slice 1.

Projects and agent profiles become SQLite records whose project slug is the existing `project_id`. `tasks` gets no foreign key, so ids used before the registry stay valid without a data migration. A record grants no authority: `impkeeper serve` still binds one project and root from its flags, and creating a project adds it to no session's `allowed_projects`.

The alternative, letting the running service adopt new projects, would let a paired browser widen its own scope and needs per-project roots in the runner; it belongs to the conversation core. The trade-off is that a project created in the UI cannot be opened until a service is started for it.

No security or autonomy override is stored or editable, so no path skips the Q309 confirmation; the autonomy level is chosen only at creation, from a default that is already the widest.

Creating projects and profiles before setup activation deviates from Q303 until WP01 delivers the setup record (Q355 orders this slice first).

The manifest adds one compiled-in Rust crate, `toml`, to the CLI only; it introduces no runtime service or toolkit (ADR 0011).

Review amendment: ids compare case-insensitively; taking over stored state is explicit (`adopt`) and audited, and roots may not reach home, service files or other projects. The alternative, adopting silently, would hand a new project old tasks without the owner seeing it.
