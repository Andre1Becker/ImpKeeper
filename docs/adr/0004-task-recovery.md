# Recover tasks independently of sessions and external effects

A conversation can close or a provider can change while work is still in progress. Persist the task and its attempts independently of sessions, and pair checkpoints with an operation journal rather than replaying the last model exchange. A local transaction cannot prove a remote action failed, so recovery may require reconciliation or an owner decision instead of automatic retry.
