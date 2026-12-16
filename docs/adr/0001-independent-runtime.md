# Run SynapBench independently of agent CLIs and UI clients

SynapBench must continue tasks when clients disconnect and support local and remote clients on the same headless host. Rather than wrap an existing agent CLI or tie execution to the desktop process, a standalone service owns orchestration, task state and security decisions. This requires maintaining our own runtime contracts but makes compatibility integrations optional and allows clients to reconnect without restarting work.
