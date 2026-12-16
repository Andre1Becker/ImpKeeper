# Commit current state and event history together

Clients need replay after disconnection, but the service should not reconstruct every task from its entire history on startup. Instead of full event sourcing, commit the current task state and its redacted, append-only events in the same transaction. WP00 must demonstrate that an interrupted commit leaves both changes visible or neither; external effects still require separate reconciliation.
