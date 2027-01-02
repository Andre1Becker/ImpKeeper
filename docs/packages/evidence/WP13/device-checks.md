# B4/B5 real-device checks

Owner-run disposable LAN lab (`scripts/mvp/device-checks.py`, run `devices-d229jmip`): `PASS`, 15/15 checks. A physical phone and the separate Linux host `agentrunner` were used. No model calls, spend, or worker task execution. This is local live-device evidence, not CI evidence.

- **B4:** The service presented the rotated certificate. The owner reported that the phone reloaded without re-pairing; the same session remained active. This does not prove installation of a certificate in the device trust store.
- **B4/B5:** The real worker reported `idle` before rotation. Its old pin rejected the rotated certificate and the rejected `busy` report did not change status. After re-pairing and confirmation, `idle` arrived from the new identity and the old worker entry was revoked.
- **B5:** After phone revocation the service recorded an authentication refusal on reload. The owner confirmed the browser no longer showed project data. Immediate disconnect without reload was not established.

The local run summary is `~/.cache/impkeeper/device-checks/devices-d229jmip/result.json`. B5 stop, sandbox restore and Gate B reconciliation remain open. No package or gate is closed by this run.
