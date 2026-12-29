# WP09 · Records 01

[Index](../../WP09-extension-manager.md) · [Next](records-02.md)

## Carried forward from the operator extension commands

- Emergency stop: apply the [ADR 0041](../../../adr/0041-wp05-emergency-stop.md) authority watermark (or an equivalent gate) to extension approvals. Today an approval created before a stop stays usable for `activate` during and after it, and no extension call reads the stop state.
- Known limits of [ADR 0154](../../../adr/0154-wp09-operator-extension-commands.md): pending-request cap shared across projects and not atomic across processes; approvals without expiry from other host code are accepted; approvals are not bound to the package integrity digest; a store read failure reads as `extension_approval_missing` and another project's approval as `extension_approval_denied`.
