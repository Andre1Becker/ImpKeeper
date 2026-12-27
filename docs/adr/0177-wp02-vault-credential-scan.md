# ADR 0177: exact-key scan of retained files through the vault

- Status: accepted (standing owner approval)
- Date: 2026-12-27

## Context

The MVP needs evidence that no provider key appears in retained run files. Shape searches miss unknown formats, and passing a key to `scan-canaries --canary` puts it on the command line.

## Decision

Add `impkeeper vault scan`. The process that already holds the vault passphrase decrypts every credential, searches the given directories and reports paths and counts only. It fails closed on findings, an empty vault and an empty scan.

## Consequences

- One operator command now decrypts all credentials at once. It needs the vault file and passphrase, which already grant that access, and it writes nothing, like `vault list`.
- A clean result covers only the registered encodings in the scanned files. It says nothing about model input, file names, compressed content or other transforms.
- The single-task owner script runs the scan as one of its checks.
