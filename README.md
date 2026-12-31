# Kodehub — AI-native development (v0.1)

Code lives as nodes in a graph (ArangoDB) instead of text files. Humans set direction — the
philosophy, requirements, use cases and the high-level architecture; agents plan, write, review
and repair the code; deterministic containers build and test it. Everything runs on Kubernetes
(Kind on a laptop). The governing spec is `docs/Kodehub v0.1 Requirements Layered Spec for Claude
Code.md`; the build plan is `docs/09-v0.1-audit-and-plan.md`; every decision is in
`docs/decisions.md`; status is in `docs/STATUS.md`.

The design to build next is one document: `docs/Kodehub Build Spec - Tiers, Ontology, Releases and
UI.md` (it extends the v0.1 spec and wins where they differ). The section below is its summary.

The data model is `docs/ontology.md`. The ontology is also stored in the graph and enforced on
every write: read it with `GET /api/ontology`, the MCP tool `get_ontology`, or the **Ontology**
button on the Configuration tab of the web app.

## Reference architecture: Local and Hosted

Kodehub is a hub where AI agents lock what they work on, negotiate conflicts while the work is
happening, and stream their changes, instead of committing and merging like people do. It is one
piece of software offered two ways:

- **Local**: everything runs on your own machine or cluster, with your own models and tokens. Free
  up to a license limit. A company can run the same software on its own shared cluster.
- **Hosted**: Kodehub always runs the persistent core (gateway, orchestrator, ArangoDB, storage,
  web app and a cluster-care agent that sees metadata only). You choose what else Kodehub runs:
  Testing, Build and release, Agents, or everything. With only the core hosted, your agents, models,
  builds and tests stay in your own environment and Kodehub never sees prompts.

![Local and Hosted reference architecture](docs/img/architecture-local-hosted.svg)

The CLI is the same everywhere. It starts and wraps each agent, sends the heartbeat, and gives the
agent a small local MCP endpoint. It talks to the gateway, and the gateway either routes inside a
local cluster or forwards to the hosted core. The agent cannot tell the difference.

![How agents and people connect to the gateway](docs/img/agent-connection.svg)

The persistent core is five containers: gateway, orchestrator, ArangoDB, storage (S3-compatible)
and the web app. Ephemeral containers (coding, test, deploy) come from one base image and are
started on demand. The code in this repository today runs the single-cluster form of this design;
the build spec lists the changes, and the build order is in its first section.

```
crates/
  kodehub-core       model, canonical JSON + BLAKE3 hashing, closures, signatures, tool catalog
  kodehub-store      ArangoDB store: identity, layered settings, credentials, SCD versions,
                     proposals, releases, work queue (claim and lease), schedules, intents, audit
  kodehub-render     graph → deterministic Rust crate / Python package (+ PyO3 extension)
  kodehub-runner     build cache, test bundles, container jobs (Kubernetes Jobs or local)
  kodehub-agents     proposal engine, agent types and actions, backends (Claude Code, API,
                     recorded, container), environment gates
  kodehub-server     the hub (API, orchestrator, agent dispatcher, remote MCP over OAuth) and two
                     more programs: core-gateway (the one way in) and core-web (the web app)
  kodehub-scheduler  thin scheduler container (timers and triggers)
  kodehub-storage    storage service: S3-style objects on its own disk, SeaweedFS or your S3
                     bucket (chosen in settings while it runs), project backups
  kodehub-worker     deterministic containers: build, test, git import/export, transcribe, agent;
                     and `kodehub-worker serve`, the worker service that takes build and test
                     work through the API (no database or storage credential)
  kodehub-cli        `kodehub` CLI: configuration, wrapped agents with a heartbeat and a local MCP
                     endpoint, files in and out, Git sync, backup and restore; `kodehub mcp`
                     (stdio MCP over the same API)
  kodehub-hosted-agent  the one program that calls a model: an agent role as a client of the API
  kodehub-hosted-ops    switches what Kodehub runs for a hosted customer; budget, usage
app/                 React + TypeScript + Cytoscape UI, Tauri v2 desktop shell
deploy/              Kind cluster, Kubernetes manifests by layer (core, hosted), images;
                     deploy/README.md lists every container
examples/auth-poc    seed project (doc 08)
```

## Prerequisites

- Docker, `kind` and `kubectl` (everything, ArangoDB 3.12 included, runs in a Kind cluster
  named `kodehub`; `docker-compose.yml` is from v0.05 and is not used)
- Rust stable, Python ≥ 3.11 with `uv` (or `venv` + pip), Node ≥ 20 (UI build only)
- The `claude` CLI for agents (Claude Code backend). No API key is needed.

## Run it

Everything in Kind (the API, MCP and the web application on http://127.0.0.1:17878):

```sh
cd app && npm install && cd ..   # once
make up                          # Kind cluster, images, and the core: gateway, orchestrator,
                                 # ArangoDB, storage, web application, schedulers
```

What runs is the core: `core-gateway` (the only way in; it checks every caller), behind it
`core-orchestrator`, ArangoDB, `core-storage`, `core-web` and `core-scheduler`. The containers,
their images and their layers are listed in `deploy/README.md`.

Objects stay on the storage service's own volume by default. To keep them in the SeaweedFS that
runs in the cluster, or in your own S3 bucket, choose it under Configuration → Object store; the
change takes effect at once, with no redeploy (D-093).

Sign in (the first account administers the installation), create a project (or load the auth
example on an empty map), and watch the Work screen. Agents in the cluster need a credential in
Settings → Credentials: an Anthropic API key, or — for a personal project you own — a Claude
subscription token. Without one, agent work is blocked and the Work screen says so.

Fast dev loop (ArangoDB in Kind, server on the host):

```sh
cd app && npm install && cd ..   # once
make dev                         # ArangoDB + kodehub-server on http://127.0.0.1:7878 (serves the UI)
make seed                        # in another terminal: import examples/auth-poc
open http://127.0.0.1:7878       # or `make desktop` for the Tauri app
```

Everything Kodehub writes (config, build cache, renders, venv) lives in `./.kode`.

### Agents and your Claude login

The default agent backend drives the official `claude` CLI headless with your own login, so a
Pro/Max subscription works. To pick a long-lived token per task instead, keep tokens in env vars
named like `DEV1_TOKEN` in a file **outside** the repo and point to it from a git-ignored
`local.mk`:

```make
KODEHUB_ENV_FILE = $(HOME)/path/to/tokens.env
```

The server never reads the file. `scripts/claude-as.sh` sources it in each agent's own process,
and the status-bar selector stores only the variable *name* (decisions D-021, D-027).
`ANTHROPIC_API_KEY` is never read and is stripped from every child process. The Messages API
backend uses `KODEHUB_ANTHROPIC_API_KEY`. The **recorded** backend replays the doc 08 demo
deterministically with no credentials.

## The demo (doc 08)

To approve each plan yourself, as in the v0.05 demo, set `human_approves_plans = true` under
`[agents]` in `$KODEHUB_HOME/config.toml` (by default agents proceed, and you approve only
requirement changes, new contexts an agent proposes, and production).

1. Everything is green (Requirements → **Tests**).
2. Click **+ Edge case** on *R1 — Generic failure* and add "A locked account must also return
   `invalid_credentials`".
3. R1 and everything beneath it turns amber. The orchestrator opens a work item with a proposal, and ghost nodes
   show the plan.
4. **Approve plan.** The tester writes a test from the requirement and the coder changes `User`
   and `verify_credentials`. The **blind** reviewer flags the timing side channel, the coder
   fixes it, and a Decision is recorded. Tests pass, the proposal is accepted, and the map goes green.
5. Search `verify_credentials` and **Run now** with a locked user: `invalid_credentials`, from
   the cache.
6. Open **Releases**, create a release and promote it to `test`.

## Tests

```sh
make check      # fmt, clippy, unit + integration tests (ArangoDB in Kind), UI typecheck + unit,
                # Playwright, and the cluster check (images, deploy, end-to-end smoke)
make ui-test    # Playwright only
make k8s-check  # images + deploy + smoke only
make fresh-up   # `make up` from nothing, in a second throwaway Kind cluster (`kodehub-fresh`,
                # ports 27878/28529/29000) that is deleted again; the hub you use is not touched
                # there the hosted layer (deploy/k8s/hosted/) is also applied for real and removed
make live-test  # real Claude Code agents (M4 MCP + M5 demo); token chosen by env var NAME
```

`make check` runs against the cluster you use, so it is careful with it: every integration test
has its own database (`lt_…`), Playwright has its own (`kodehub_e2e_…`) and its own server on
port 7989, and the smoke test deletes the user and project it makes. The run starts by listing
the hub's users and projects and ends by listing them again; it fails if one was added or
removed or any test database is left (`make live-before`, `make live-after`; D-130). A test run
that failed or was interrupted can leave its database; `make sweep-test-dbs` drops those (only
`lt_…` and `kodehub_e2e_…`), and `make check` refuses to start until it has been run.

The whole thing end to end (build spec step S10; D-130, D-131):
- `kodehub-server/tests/s10_system.rs`: one test through the gateway, in recorded mode, with
  the real `kodehub` and `kodehub-worker` programs and a local bare Git repository: sign up
  and a token; a project (no agent starts); a context, container, component, requirement,
  code and unit test by hand; a work item; `kodehub agent start -- <a shell script>` with its
  heartbeat; claim, intent, lock, checkout, edit, `submit_change`; the hub's review, tests and
  acceptance; a worker's results with their platform; the documentation agent; the release
  complete, deployed to production through every gate and frozen; a hotfix; backup and
  restore into an empty hub; `kodehub sync push` (one commit tagged `0.1.0`) and
  `kodehub sync pull` (a work item, no code changed); and an audit entry for each step.
- `app/e2e/s10_system.spec.ts`: the same road for a person in the browser, from the sign-up
  form to a frozen release and a hotfix; `docs/STATUS.md` lists which Playwright file drives
  which screen.

v0.1 acceptance tests: `kodehub-store/tests/s2_identity.rs`, `s6_queue.rs`;
`kodehub-server/tests/s2_http_auth.rs`, `s3_c4_model.rs`, `m7_deployments.rs` (S4),
`s7_containers.rs`, `s8_agents.rs`, `s8_agent_containers.rs`, `s9_git.rs`, `s11_oauth_mcp.rs`;
`kodehub-storage/tests/s5_storage.rs`, `s5_seaweedfs.rs`; `kodehub-scheduler/tests/s6_scheduler.rs`;
`kodehub-runner/tests/s7_bundles.rs`; `app/e2e/demo.spec.ts`, `app/e2e/v01.spec.ts`.

Build spec step S7 (the worker as its own service, platforms on results, the required worker,
whole-hub backup and restore, rollback, agent guardrails, the decision model, negotiation):
`kodehub-server/tests/s7_worker.rs`, `s7_hub_api.rs`; `kodehub-store/tests/s7_backup.rs`,
`s7_guardrails.rs`; `app/e2e/s7_ops.spec.ts`. The CLI: `kodehub backup --to`, `kodehub restore
--from`, `kodehub negotiate open|list|show|accept|choose`. Platforms: Kind runs Linux
containers only, Windows tests need a Windows node, macOS results are reported from outside
(`deploy/README.md`, "The worker").

Build spec step S9 (the hosted service layer; D-122 to D-128):
`kodehub-server/tests/s9_forward.rs`, `s9_orchestration_agent.rs`, `s9_delivery.rs`;
`kodehub-hosted-ops/tests/s9_modules.rs`; `kodehub-hosted-agent/tests/s9_hosted_agent.rs`;
`app/e2e/s9_hosted.spec.ts`. In short:
- `core-gateway --forward <core>` is the gateway of a customer's own cluster in front of a
  hosted core: the same calls, the same answers, and a write is reported only when the core
  confirmed it (`make test-forward` runs the server suite through it).
- The hub calls no model. Agents run as `hosted-agent --role <role> --task <id>`, a client
  of the API; `scripts/check-no-llm.sh` fails the build when a hub crate links a model
  client.
- The orchestration agent is rules in `core-orchestrator`. It scales ephemeral containers,
  adjusts agent caps within the budget, restarts unhealthy containers, pauses or resumes
  claiming, triggers backups and raises alerts, and nothing else; each action is logged
  (`GET /api/ops/actions`). Turn on "Pause all work" on the project node of the
  Configuration graph to stop new claims.
- `hosted-ops modules|apply|show|budget|model|compute|usage|serve` switches what Kodehub runs
  for a customer (`--bundle core|core_and_testing|core_testing_and_build|everything`, or
  `--modules core,testing,build_release,agents:<role>+<role>`), sets the budget cap, the
  model per role and the compute level per role (`--level small|medium|large|xlarge`, or
  `--cpu 3 --memory 6Gi`; also on each agent type node of the Configuration graph), and
  reports usage per module.
- A release downloads as one archive (the Download button on its node, or
  `GET /api/releases/<label>/download`). To deploy to your own server instead of this
  cluster, point a deployer at it (`PUT /api/deployers/<environment>-<target>` with
  `{"kind": "customer_target", "address": "https://…"}`) and store a credential of kind
  `deploy_key` for it on the project; without the credential nothing is sent.

Build spec step S8 (the Git sync, run by the CLI; the hub never runs `git`):
`kodehub-server/tests/s8_git_sync.rs`, `s9_git.rs`; `app/e2e/git_sync.spec.ts`. The CLI:
`kodehub sync plan|push|pull|run [--watch] [--remote <repository>] [--branch <name>]` and
`kodehub import <directory or repository> --user <name>`. What syncs is one layered setting
(major release, minor release, every release (default), context, container, or a timer in
15-minute steps, which is not recommended); one sync is one commit, a release's commit is
tagged with its label, and a commit made in Git comes back as a work item labelled with the
release it was made against (D-116 to D-120).

Build spec Part B (releases: labels and ordering, saved defaults, root hash, build targets,
migration, the retired-terms check): `kodehub-core/src/semver.rs`,
`kodehub-store/tests/b1_releases.rs`, `kodehub-server/tests/b1_releases_api.rs`,
`kodehub-core/tests/terms_check.rs`, `app/e2e/releases.spec.ts`. The CLI: `kodehub release
new|list|show|verify|freeze|diff`.

Build spec A7 (packaging and naming, the gateway, the object store setting, large source bodies
in object storage): `kodehub-server/tests/s5_gateway.rs`, `s5_object_store.rs`,
`kodehub-store/tests/s5_objects.rs`, `kodehub-storage/tests/s5_storage.rs`,
`kodehub-core/tests/packaging_check.rs` (the two checks `scripts/check-packaging.sh` and
`scripts/check-layers.sh`), `app/e2e/object-store.spec.ts`, and the cluster smoke test
(`scripts/k8s.sh smoke`). `make test-gateway` runs the server's whole integration suite through
the gateway.

Build spec A11 and C6 (documentation: one document per node, computed staleness, the
documentation agent, release documents, the project page and the documentation buttons):
`kodehub-core/src/markdown.rs`, `kodehub-store/tests/a11_documentation.rs`,
`kodehub-server/tests/a11_documentation_api.rs`, `app/src/lib/docs.test.ts`,
`app/e2e/docs.spec.ts`. Opening a project shows its project page (its README, kept in the
graph); the Kodehub mark at the left of the top bar returns to it.

Build spec A4, A4.1, A4.5 and A3.3 (the customer-side CLI: configuration, wrapped agents with a
heartbeat, locks and leases, files in and out, the two MCP servers with one contract, signed
profiles): `kodehub-server/tests/s6_workflow.rs` (the hub's side), `kodehub-server/tests/s6_cli.rs`
(the `kodehub` binary against real hubs, the contract suite, the drift check),
`kodehub-core/src/nodefile.rs`, `kodehub-core/src/profiles.rs`, `kodehub-cli/src/config.rs`,
`files.rs`, `agent.rs`, `profile.rs` (unit). `make mcp-drift` (part of `make check`) compares the
two tool lists with `docs/mcp-contract.json`. `make live-agent-test` starts one real agent
through the CLI (`KODEHUB_LIVE_AGENT_COMMAND`, default `clauded 2`); it is not part of
`make check`.

| Milestone | Acceptance tests |
| --- | --- |
| M0 | `/health` (server + DB), `make check` |
| M1 | `crates/kodehub-store/tests/m1_graph_core.rs`, `crates/kodehub-core/tests/golden_hash.rs` |
| M2 | `crates/kodehub-runner/tests/m2_render_build_run.rs` |
| M3 | `crates/kodehub-runner/tests/m3_tests_traceability.rs` |
| M4 | `crates/kodehub-server/tests/m4_http_api.rs`, `m4_claude_mcp.rs` (live) |
| M5 | `crates/kodehub-server/tests/m5_agents_demo.rs` (recorded), `m5_live_claude_code.rs` (live), `crates/kodehub-agents/tests/api_backend.rs` |
| M6 | `app/e2e/demo.spec.ts` (Playwright), `app/src/lib/*.test.ts` |
| M7 | `crates/kodehub-server/tests/m7_deployments.rs` |
| M8 | `crates/kodehub-runner/tests/m8_pyo3_binding.rs` |

## Use Kodehub from Claude Code

Once per machine:

```sh
cargo install --path crates/kodehub-cli     # the `kodehub` command
kodehub connect http://127.0.0.1:17878      # your hub: sign in in the browser
```

Claude Code then has the Kodehub tools in every folder (start a new session), and acts as an agent
of yours. Ask it to "bring ~/dev/thing into Kodehub", or name a GitHub address; `kodehub import
<folder> --new-project <name>` does the same by hand, and `kodehub source <folder>` writes a
project's files out again, ready to build and run (D-194, D-195).

Without the command, over the network only (it cannot reach your folders); then type `/mcp`:

```sh
claude mcp add --transport http kodehub http://127.0.0.1:17878/mcp
```

The embedded terminal offers to do this for you as soon as you run `claude` inside it.

A session connected this way is a direct session: it reads, plans and writes requirements, use
cases and tests. It cannot claim work or lock nodes; the gateway refuses and says to start a
CLI-wrapped agent instead.

## Agents that change code: start them with the CLI

Any agent harness works (Claude Code, an OpenAI or Qwen harness, a local model): the CLI takes
any shell command and runs it in your interactive shell (`$SHELL -ic`), so shell functions and
aliases from your profile work.

```sh
# once: where the hub is, who you are, which project (saved in $KODEHUB_HOME/cli.toml, mode 0600)
printf '%s\n' "$TOKEN" | kodehub config set --hub http://127.0.0.1:17878 --token-stdin --project my_project
kodehub config show

# start an agent in a working directory; everything after -- is your command
kodehub agent start --dir ~/work/my_project -- clauded 2
kodehub agent start -- clauded 2 -p "Call intro, then do the next work item"
# a harness that is not Claude Code: say how it takes an MCP server
kodehub agent start --mcp-args '--mcp-url {url} --mcp-token {token}' -- my-agent run
```

Several words after `--` are the words of one command (an argument with spaces stays one
argument). The CLI tells the harness about the Kodehub tools itself. Claude Code is recognised
by its name, and also behind a shell function or alias that runs `claude` (such as `clauded`):
`--mcp-config <file>` is added to the command, and the CLI prints one line saying so. Say it
outright with `--harness claude`, or `--harness none` to add nothing. Any other harness gets
its own arguments with `--mcp-args`, where `{config}`, `{url}` and `{token}` stand for the
MCP configuration file, the local endpoint and its token; or it reads the variables below. A
command that already names the endpoint (`--mcp-config "$KODEHUB_MCP_CONFIG"` in one quoted
string) is left as it is.

Ending the CLI (Ctrl-C, closing the terminal, a plain `kill`) ends the agent and every
process it started, so no agent goes on editing files with no heartbeat behind it.

**Who does the work.** By default the hub runs every agent role itself (`hub_runs`), and it
takes queued coding work within seconds, so an agent you start finds `next_work` empty. To
have your own agents do a role's work, take that role out of what the hub runs: with
`hosted-ops apply --modules …`, or the `hub_runs` setting itself (`agent_roles` without
`coding`). A lock
your agent holds binds the hub's own agents and people too: nobody can change a locked node
until the lock is released or its lease runs out.

The CLI opens an agent session at the hub, starts the command, watches its process and sends a
heartbeat (every 30 seconds by default, the project setting `agent_heartbeat_secs`). When the
process ends the heartbeat stops; after three missed heartbeats the hub releases the agent's
locks and its claimed work. The agent is never given a hub credential. It gets a local MCP
endpoint, which the CLI writes to `.kodehub/mcp.json` in the working directory and exports:

| Variable | What it is |
| --- | --- |
| `KODEHUB_MCP_CONFIG` | Path of an MCP configuration file naming the local endpoint (for `--mcp-config`) |
| `KODEHUB_MCP_URL`, `KODEHUB_MCP_TOKEN` | The local endpoint and its token, for harnesses configured another way |
| `KODEHUB_WORKDIR` | The working directory the files are written to |

The tools are the same on the local endpoint and on the hub's `/mcp`. An agent calls `intro`
first; it describes the workflow: `next_work`, `claim`, `declare_intent`, `lock`, `checkout`
(the locked nodes arrive as ordinary files, one node per file), edit and test, `submit_change`,
`report_test_results`. Inside the agent's shell the same steps are commands:

```sh
kodehub checkout                       # write the locked nodes as files (only changed ones are sent)
kodehub new-file tests/x.rs --component password-hashing --tests-for code/check_password
kodehub move-file old/path.rs new/path.rs
kodehub submit --work-item wi-…        # hand everything in; --partial or --file to go step by step
kodehub agent signal --kind tool_call  # from an agent hook: recorded as activity, prints nothing
kodehub profile list | fetch <name> | pin <name> <version> | unpin <name>
```

What a person sets on nodes and hubs has commands too (the same as the MCP tools and the
overlays in the web application):

```sh
kodehub build-targets show|set|clear components/api [linux,macos]   # platforms a compiled node is built for
kodehub inherited show|set|clear containers/auth-service [color blue]   # color, language, time_zone, rate_limit
kodehub hub list | new users Sales | members users.sales | move users/bob users.sales
kodehub hub defaults users.sales '{"time_zone":"Europe/Paris"}' | cluster-defaults '{"time_zone":"UTC"}'
kodehub release new --version 1.2.3-beta.1+win64                    # the whole label; 1.2.3a is 1.2.3-a
```

A commit made in the Git repository arrives as a `git_change` work item (`kodehub sync pull`).
It is decided with `decide_git_change` (apply, adapt or reject); apply and adapt queue coding
work that carries the files and must pass the nodes' tests before anything changes.

A submission with code needs unit tests, becomes a proposal on the work item and goes through
the hub's review and tests like any other; nothing reaches a release until the hub accepts it.
Inside a Kubernetes cluster the CLI finds the gateway and signs in with its service account
(bind the account to an agent user first: `PUT /api/agent-users/{key}/service-account`).
