# Kodehub v0.1 — build status

_Last updated by the build agent on 2026-12-11._

`make check` is green: fmt, clippy `-D warnings`, unit and integration tests against ArangoDB in
a local Kind cluster, UI typecheck and unit tests, the Playwright end-to-end suite, and the
cluster check (image builds, deploy, smoke: health, storage round trip, an end-to-end *Test now*
through scheduler → orchestrator → build Job → test Jobs, an agent task in its own container,
and speech transcribed by Whisper in the cluster), and the storage service's S3 path against
SeaweedFS in the cluster.

The plan and acceptance criteria are in `docs/09-v0.1-audit-and-plan.md`; every decision is in
`docs/decisions.md` (D-041 … D-054 for v0.1).

**Build spec step S1 (Part B, releases)** is built on top of the state described below: the
project-level snapshot is a *release* (collection `releases`, edge `has_release`, routes
`/api/releases`), labelled by semantic versioning with saved defaults, carrying a `root_hash`;
build targets and `platform` on builds; a start-up migration; a retired-terms check in
`make check` (D-076 to D-081, plan `docs/11-build-spec-audit-and-plan.md`). The paragraphs below
are the v0.1 status as written then and keep the names used then.

**Build spec step S3 (Part C, the UI review)** is built: every setting on the Configuration graph
has a help icon that states what it does and its default, agent caps and the test cadence are
rows, a new project starts no agents, the tabs are Design, Requirements, Work and Configuration
(the two graph names live in `app/src/lib/labels.ts`), every node of both graphs is edited in an
overlay beside it, and the Design graph's right-click menu adds children, tests, requirements,
use cases and edges (D-087; tests in `app/e2e/s3_ui.spec.ts`).

**Build spec step S4 (A11 documentation with C6)** is built: documents are graph data (`docs`,
`doc_versions`, `documents`, `summarizes`), one per node and read by key; staleness is computed
from `written_against`; a ninth default agent type, `documentation`, with its own cheap model
setting, documents one stale node per run after a work item is accepted and never the code it
wrote itself; a person's revision is never replaced, only proposed on top of; release documents
are written by the hub and frozen with the release, pinning every child revision. In the UI the
project page is the front page, with releases newest first and children that load one at a
time; every context, container, component, the project node and each release node carries a
documentation button that opens the document beside the node (D-089, D-090; tests in
`kodehub-core/src/markdown.rs`, `kodehub-store/tests/a11_documentation.rs`,
`kodehub-server/tests/a11_documentation_api.rs`, `app/src/lib/docs.test.ts`,
`app/e2e/docs.spec.ts`).

**Build spec step S5 (A7 packaging and naming, the gateway)** is built: every image and
workload is named `core-…` or `hosted-…` and labelled `kodehub/layer`; the running core is
`core-gateway`, `core-orchestrator`, ArangoDB, `core-storage`, `core-web` (and `core-scheduler`,
SeaweedFS); the gateway is the only way in for the API and MCP and checks every caller, person
or agent, and the orchestrator serves only what came through it; manifests are split into
`deploy/k8s/core/` and `deploy/k8s/hosted/` and Local applies only the first; the object store
(the hub's disk, SeaweedFS in the cluster, or a customer's S3 bucket) is chosen on the
Configuration graph and changes without a redeploy; source bodies above
`source_inline_max_bytes` live in object storage with their hash and location in the graph;
`scripts/check-packaging.sh` and `scripts/check-layers.sh` run in `make check`; the smoke test
deletes the user and project it creates (D-091 to D-095; container list in `deploy/README.md`;
tests in `kodehub-server/tests/s5_gateway.rs`, `s5_object_store.rs`,
`kodehub-store/tests/s5_objects.rs`, `kodehub-core/tests/packaging_check.rs`,
`app/e2e/object-store.spec.ts`, and the server's whole integration suite once more through the
gateway with `make test-gateway`).

**Build spec step S9 (the hosted service layer, A5 and A6)** is built, as settings on the same
software: `core-gateway --forward <core>` sends every API and MCP call to a hosted core and
reports a write only when the core confirmed it; the hub calls no model (every model call is
made by `hosted-agent`, one image run with a role, a client of the API with no database or
storage access; `scripts/check-no-llm.sh` keeps it so); the orchestration agent is rules in
`core-orchestrator` with exactly six logged actions and a token that reads operational
metadata only, and the setting "Pause all work" stops and resumes claiming; `hosted-ops`
switches the modules (Core, Testing, Build and release, Agents by role, Everything, four
bundles) and refuses anything else, usage is metered per module, and at the budget cap new
claims stop while running work finishes; a release downloads as one archive, and deploying
to a customer's own target happens only with their stored credential (D-122 to D-128; tests
in `kodehub-server/tests/s9_forward.rs`, `s9_orchestration_agent.rs`, `s9_delivery.rs`,
`kodehub-hosted-ops/tests/s9_modules.rs`, `kodehub-hosted-agent/tests/s9_hosted_agent.rs`,
`app/e2e/s9_hosted.spec.ts`). Not built, on purpose: the outage reservoir (O-10), pricing
(F-4), licensing limits, the marketplace (F-9), Kodehub's own backup of a hosted core
(H-27); see D-128. The v0.1 `sysadmin` agent type is replaced by the orchestration agent's
rules (D-125).

**Build spec step S8 (bidirectional Git sync, A4.2 to A4.4)** is built: the Kodehub CLI keeps
a Git repository in step with a project in both directions (`kodehub sync plan|push|pull|run`),
and the hub never runs `git` (the server-side import and export jobs are removed; the one-time
import is `kodehub import`); one layered setting picks what syncs (major release, minor
release, every release by default, context, container, or a 15-minute-step timer with a
"not recommended" warning); nothing syncs before it is complete, one sync is one commit and a
release's commit is tagged with its label; the repository has the fixed layout of A4.3 with a
committed manifest mapping every path to its node; and a commit made in Git becomes a work
item labelled with the exact release it was made against, with unchanged files skipped and
the hub's own code never overwritten (D-116 to D-120; tests in
`kodehub-server/tests/s8_git_sync.rs`, `s9_git.rs`, `app/e2e/git_sync.spec.ts`). Limits: tested
against local bare repositories, not GitHub itself; see D-120.

**Build spec step S7 (the local worker, backup and restore, platforms on results)** is built:
`core-worker` is its own service that takes build and test work through the API with no
database or storage credential, and does the test runs in the Kind cluster; every test result
and artifact records its platform, the worker that made it and the closure hash; a release
target passes only with a result from its own platform, results can be reported from outside,
and a project can require one worker before promotion; `kodehub backup` and `kodehub restore`
dump and load the whole database and object store (a folder or an S3-compatible store), and
the backup schedule writes the same dump where the Backups node says; an agent's accepted work
can be rolled back, with dependants flagged and retested or put back too; agents have a rate
limit, a write quota and a circuit breaker; one decision-model interface with a rules backend
sits behind queue priority, lock recommendation, negotiation outcome and anomaly score; and a
blocked agent negotiates with the holder over five outcomes, settled by priority after two
rounds, with no model involved (D-105 to D-115; tests in `kodehub-server/tests/s7_worker.rs`,
`s7_hub_api.rs`, `kodehub-store/tests/s7_backup.rs`, `s7_guardrails.rs`,
`app/e2e/s7_ops.spec.ts`, and the cluster smoke test). Limits: Kind runs Linux containers
only; Windows tests need a Windows node; macOS results are reported from outside.

*Project page speed (C6.4), measured by `app/e2e/docs.spec.ts` on 2026-12-11:* time from the
start of navigation to the project document being rendered, five loads in Chromium against the
Vite development server and a local hub on this machine: **204, 178, 179, 182, 199 ms (median 182 ms, slowest 204
ms)**; the test fails if the slowest reaches 1000 ms. Before that moment the browser had
requested only `/api/me`, `/api/projects` and `/api/projects/{id}/document`; with the graph's
data held back by 1.5 s the text was on the page while the graph request was still open. The
server answers the document with one read through the primary index (asserted from the query
statistics in `a11_documentation_api.rs`). This is a local measurement: it shows the page costs
one small request and does not wait for the graph, not what a slow remote link would add.

**Ontology v2** (`docs/ontology.md`, plan `docs/10-ontology-plan.md`, D-055 … D-063) is in
place: shared collections, project-version trees, proposals on work items, project versions as
releases with deployments, requirement versions with tags, per-project agent types. The Kind
database was wiped and re-created by the server (74 collections, one named graph `kodehub`).
106 Rust tests, 15 UI unit tests and both Playwright specs pass.

### Manual pass on the deployed cluster (2026-11-25)

Driven through the deployed API at `127.0.0.1:17878` with a human session (the same requests the
app makes), every step checked:

- sign up; a new project has one open, current project version; seed the auth example (22
  code/test nodes, map levels and `tested_with` / `calls` edges, two tagged requirements, the
  decision as a requirement of kind `decision`, eight agent types with permissions, invariants)
- all 9 tests pass, coverage green
- edit R1 (new requirement version) → the orchestrator plans a proposal on a work item (ghost
  node on the map) → approve → tests first, code, blind review with rework, decision recorded,
  accepted (4 versions) on recorded responses in agent containers → work item done, coverage
  green
- deploy r1 DEV → TEST (r1 frozen) → QA → PRE-PROD → PROD (waits for and gets a human
  approval); run in PROD uses r1
- hotfix of r1 through a proposal driven by hand; it differs from r1 only in
  `verify_password`; deployed straight into PROD with approval; the next release stays current
  and open
- rollback of PROD to r1 (waits for approval, then runs r1)
- backup and restore as a new project (same code, invariants hold)
- timeline stops, the map of an earlier project version, invariants
- a remote agent may add a work item but may not deploy or accept a proposal

Git export in the cluster was not exercised by hand (it needs a repository reachable from the
cluster); `s9_git` covers import, export round trip and restore.

| Step | Status | Evidence |
| --- | --- | --- |
| S1 Audit and plan | ✅ | `docs/09-v0.1-audit-and-plan.md` |
| S2 Identity, tenancy, settings, credentials, audit | ✅ | `kodehub-store/tests/s2_identity.rs`, `kodehub-server/tests/s2_http_auth.rs` |
| S3 SCD versions at every C4 level, philosophy, requirements, use cases, lifecycle | ✅ | `kodehub-server/tests/s3_c4_model.rs`, `m1_graph_core.rs` |
| S4 Project versions and deployments (open/frozen, hotfix, five environments, rollback, bisect) | ✅ | `kodehub-server/tests/m7_deployments.rs`, `kodehub-store/tests/o5_deployments.rs` |
| S5 Kind, images, storage service (local / cloud / hybrid, per-project backups) | ✅ | `kodehub-storage/tests/s5_storage.rs`, `scripts/k8s.sh smoke` |
| SeaweedFS as the optional S3 cold tier (D-054) | ✅ | `kodehub-storage/tests/s5_seaweedfs.rs` via `scripts/k8s.sh seaweed-check` |
| S6 Claim and lease, work queue, scheduler, intents and negotiation | ✅ | `kodehub-store/tests/s6_queue.rs`, `kodehub-scheduler/tests/s6_scheduler.rs` |
| S7 Build and test containers, shell test bundles, formal runs, baseline | ✅ | `kodehub-runner/tests/s7_bundles.rs`, `kodehub-server/tests/s7_containers.rs`, in-cluster smoke |
| S8 Agents: types, dispatcher, kickoff chain, tests before code, escalation, blockers, budgets, agent containers | ✅ | `kodehub-server/tests/s8_agents.rs`, `s8_agent_containers.rs`, `m5_*` |
| S9 Git import (import agent mapping) and export, graph backups | ✅ | `kodehub-server/tests/s9_git.rs` |
| S10 UI: screens, in-node badges and overlays | ✅ | `app/e2e/demo.spec.ts`, `app/e2e/v01.spec.ts` |
| S11 Speech transcription, remote MCP over OAuth 2.1 | ✅ | `kodehub-server/tests/s11_oauth_mcp.rs`, in-cluster smoke |
| §11.4–11.5 Cluster care (rules of the orchestration agent since build spec S9, D-125), test budget → cadence | ✅ | `kodehub-server/tests/s11_sysadmin_budget.rs` |

## Not done / known limits

- Live agents in the cluster need a stored credential (an API key, or a personal subscription
  token on a user-owned project). CI-style runs use the recorded backend.
- The orchestration agent reads the health of the namespace's own containers and the hub's
  queue, locks, budgets and backups. It reads no per-node CPU or memory metrics, adds no
  cluster nodes, and cannot move work between machines (D-128).
- Opaque (non-Rust/Python) imported code stays staged, not decomposed.
- Hash-only referencing inside code bodies, multi-cluster deployment and IDE-grade editing remain
  out of scope.
- `docker-compose.yml` is obsolete (everything runs in Kind) but still in the tree.
