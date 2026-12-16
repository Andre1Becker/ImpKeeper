# Enforce authority in the runtime, not in model instructions

Agents must act on untrusted content without gaining authority from it. Rather than give credentials to models or rely on each plugin to interpret user consent, the runtime evaluates the current operation and delegates secret injection to a broker at the worker boundary. This adds a check on each sensitive call but allows revocation to take effect even after delegation, provider changes or checkpoint recovery.
