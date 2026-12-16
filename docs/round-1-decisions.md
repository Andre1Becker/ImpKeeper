# Round 1 — Product identity and scope

The owner accepted the recommendations for Q1–Q3, Q5 and Q7–Q10 together, amended Q6 and requested advice on Q4. These decisions supersede provisional wording in the original brief.

| Question | Status and source | Decision |
|---|---|---|
| Q1 | Accepted recommendation | SynapBench is the product and repository name. Use `synapbench`, `synapbench.service`, `~/.config/synapbench/` and `~/.local/share/synapbench/` for the CLI, service, configuration and data respectively. |
| Q2 | Accepted recommendation | Own orchestration, tasks, sessions, context, provider abstraction, security and UI. Existing agent applications must not be required. See [ADR 0001](adr/0001-independent-runtime.md). |
| Q3 | Accepted recommendation | One self-hosted owner, multiple projects, provider accounts, concurrent tasks, agents and clients. Defer organizations, team permissions and shared billing without ruling them out. |
| Q4 | Resolved in [Round 2, Q11](round-2-decisions.md) | The owner chose Apache-2.0 over MIT. See the [license](../LICENSE). |
| Q5 | Accepted recommendation | Linux-only first release. Develop on Arch Linux/Omarchy, prioritize Ubuntu LTS compatibility and Debian servers, then Fedora. Use responsive web for mobile; defer Windows and macOS. |
| Q6 | Accepted with owner amendment | The same service supports workstations and headless servers. Provide secure remote access from the MVP, not as a later feature. Support reconnect from another device. Availability does not imply public exposure. |
| Q7 | Accepted recommendation | Start with coding, then general tasks, browser automation, infrastructure/SSH, smart home and advanced scheduling/event triggers. Keep the runtime independent of the workload. |
| Q8 | Accepted recommendation | Demonstrate a complete task with secure tools, live progress, restart, two providers, simulated exhaustion, no duplicate effects, isolation and resource reporting before broadening coverage. |
| Q9 | Accepted recommendation | Prioritize security and isolation, correctness and completion, reliability and recovery, quality, resource efficiency, speed, then individual call cost. Count retries, failed attempts, compression, subagents, verification and recovery per validated success. |
| Q10 | Accepted recommendation | Specify objectives, exclusions, dependencies, technical approach, effort, budget, risk-based tests and exit criteria. Require evidence, ADRs for significant trade-offs, independent review of critical work and disclosure of remaining risks. |

## Q4 — Rationale for the Round 2 choice

Both [MIT](https://opensource.org/license/mit) and [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) permit commercial use and proprietary derivatives. MIT minimizes redistribution formalities. Prefer Apache-2.0 for explicit contributor patent licensing with defined limits and termination conditions (§3) and default contribution terms (§5). Redistributors must observe license, modification and applicable attribution requirements (§4). Neither requires publication of modifications. Review third-party obligations separately in WP00.
