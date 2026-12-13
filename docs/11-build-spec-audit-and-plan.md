# 11 — Build spec audit and build plan

Audit of the code on branch `build/offerings-ontology-releases-ui` (commit `b30dfc0`) against
`docs/Kodehub Build Spec - Tiers, Ontology, Releases and UI.md` (the build spec), and the step
plan used to layer it on the working v0.1 system. It follows the pattern of
`docs/09-v0.1-audit-and-plan.md`.

Status column: ✅ exists · 🟡 partial / needs refit · ❌ missing · ⚠️ conflicts with the spec.

Rules for every step: layer, do not rewrite; the system keeps running; `make check` is green
before the next step starts; no test is weakened, skipped or ignored; every new behaviour has a
Rust test and, when visible, a Playwright test; tests pass in recorded-response mode with no
model credential; choices go to `docs/decisions.md` (next free number: D-076).

## 0. Baseline

`make check` was run on the untouched tree before any step.

- **First run: not green.** The only failure was in `make ui-test`: the Chromium build that
  the installed Playwright expects (Playwright 1.65.0, Chromium build 1254) was not on this
  machine, so the two Playwright tests could not launch a browser. Format, clippy, the Rust
  unit and integration tests and the UI unit tests were not the cause.
- **Fix (environment, not product code).** The `ui-test` target in the `Makefile` now runs
  `cd app && npx playwright install chromium` before `npx playwright test`. It does nothing
  when the browser is already there. Recorded in D-074. No test was changed.
- **Re-run: green.** `make check` exits 0 and prints "make check: all green": 51 Rust test
  binaries (0 failed, 0 ignored), 15 UI unit tests in 4 files, 2 Playwright tests, the
  in-cluster check ("k8s smoke: ok") and the SeaweedFS storage check. The independent
  verifier's run (Dec 10, 20:20 to 20:26 PST) and the fixer's run after this document was
  completed gave the same result.
- **Known noise.** Vite prints "ws proxy error" lines during the Playwright run. They fail
  nothing.
- **The tree at the baseline.** Besides this document, the working tree differs from commit
  `b30dfc0` by the `Makefile` line above, D-074 and D-075 in `docs/decisions.md`, and one
  addition to the build spec: N-22 with the drawing `docs/img/ontology-drawing-2026-11.png`
  (see D-075 for where it came from and how it is treated). No product code changed.

## 1. Audit by spec section

### Part A — the hub (A3)

| Id | Topic | Code today | Status |
| --- | --- | --- | --- |
| H-1 | Identity nodes with immutable versions | `contexts/containers/components/code/tests` + `*_versions`, `has_version` (`crates/kodehub-store/src/tree.rs`, `c4.rs`); `IMMUTABLE_COLLECTIONS` in `kodehub-core/src/model.rs` | ✅ |
| H-2 | Versions link to child versions; a release is one pointer | `contains` version tree, `TreeIndex`, `apply_tree_changes` (`tree.rs`); the root is `project_versions` | ✅ (name wrong, see Part B) |
| H-3 | Whole source files in object storage, hash in the graph | Build artifacts are in storage by `closure_hash` (`deploy.rs::record_build`); code bodies and opaque imported modules (`import_staging`) are stored in the graph | 🟡 |
| H-4 | Everything recorded in history, undo by moving back | `audit_log` on every mutating call (`store/src/audit.rs`), timeline per project version (`/api/timeline`), environment rollback (`deploy.rs::rollback_target`). No undo of one agent's work | 🟡 |
| H-5 | Priority queue with claim and lease | `store/src/queue.rs` (`claim_next`, `try_claim`, `heartbeat`), used by the in-process orchestrator only; no API route lets an outside agent claim | 🟡 |
| H-6 | Every item names a target node and acceptance tests, checked deterministically | Items carry `target`; acceptance tests are not required or checked at enqueue | 🟡 |
| H-7 | Tools may flag nodes, which queues an item | New failures queue rework items (`orchestrator.rs`); no "flag this node" call | 🟡 |
| H-8 | Agents lock nodes, others see the holder | No lock records. Coordination is by intents (`store/src/intents.rs`), which are not locks | ❌ |
| H-9 | Hash comparison before download | None | ❌ |
| H-10 | Leases: 30 s heartbeat owned by the CLI, expiry after three misses | `lease_secs` setting defaults to 900 s; the heartbeat is sent by the in-process orchestrator; no CLI heartbeat | ⚠️ |
| H-11, H-12 | Negotiation record, five outcomes | `intents.rs::negotiate` with `agent_chats` threads; outcomes today are absorb, sequence, shared end state | 🟡 |
| H-13 | Decision model picks; two rounds; priority default | `negotiation_rounds` setting, after which an architect *agent* (an LLM) decides | ⚠️ |
| H-14 | Submit all at once or one file at a time | Proposals on work items (`store/src/proposals.rs`, `routes/proposals.rs`), driven by the in-process engine; remote agents are refused (`server/src/auth.rs::remote_agent_may_write`) | 🟡 |
| H-15 | Coding agent submits unit tests and flags for the next level | Tests-before-code exists in the kickoff chain (`agents/src/engine.rs`); no explicit "needs next level" flag | 🟡 |
| H-16 | A release always builds and runs; markers to return to | Open/frozen project versions, hotfix, rollback (`deploy.rs`) | ✅ |
| H-17 | Semantic-versioning labels and ordering | Releases have `name` (`r1`, `r2`) and `number`; no major/minor/patch | ❌ |
| H-18 | One stream, no branches | No branch or line collections | ✅ |
| H-19, H-20 | Rollback: walk downstream, flag and retest (default) or revert | `impact` query (`store/src/queries.rs`) finds dependants; nothing rolls back an agent's work | ❌ |
| H-21 | RBAC for agents as for people | Sessions, PATs, `has_access`, agent permissions (`store/src/identity.rs`, `agents.rs`, `server/src/auth.rs`) | ✅ |
| H-22 | Every claim, lock and submission validated | Proposal gates validate submissions; there are no outside claims or locks yet | 🟡 |
| H-23 | Write quotas, rate limits, circuit breaker | None (grep finds no quota, rate limit or circuit breaker) | ❌ |
| H-24, H-25 | Decision-model interface with a rules backend | None; priority is a static number, overlap a Jaccard rule | ❌ |
| H-26 | Measure decision-model latency | Nothing to measure yet | — (deferred) |
| H-27 | Cloud durability of the hosted core | Not built | — (deferred by the spec) |
| H-28 | Platforms are build targets of one release | `builds` has a `target` in its index (`schema.rs`), `deploy_targets` exist; no `build_targets` on components, no `platform`, no per-target completeness | ❌ |
| H-29 | `root_hash` on every release | `tree_hash` per C4 version (`tree.rs::tree_hash`); none on the release | ❌ |
| H-30 | Backup and restore of the whole hub | Per-project JSON dump and restore-as-new-project (`store/src/backups.rs`, `routes/queue.rs::backup/restore`), per-project object bundles (`storage/src/backup.rs`). No whole-database dump, no restore into an empty hub, not in the CLI | 🟡 |

### Part A — the customer-side CLI (A4)

| Id | Topic | Code today | Status |
| --- | --- | --- | --- |
| C-1 | Heartbeat by watching the agent's pid; hook signals | None | ❌ |
| C-2 | Small MCP server: intro, next work, claim, intent, lock, check out, submit, report | `kodehub mcp` (stdio, `crates/kodehub-cli/src/mcp.rs`) exposes the graph API catalogue of `kodehub-core/src/tools.rs` (26 tools: read, proposals, releases, deploy). None of the eight workflow tools exist | ⚠️ |
| C-3, C-6, C-7, C-8 | Checkout as files, manifest, new-file and move-file, unknown-file matching, round trip | None. The renderer (`kodehub-render`) writes files for builds and `orchestrator.rs::export_files` writes them for Git export, one way | ❌ |
| C-5 | Signed, versioned, pinnable public agent profiles | Prompts are files in `crates/kodehub-agents/prompts/` copied into each project's `agents` nodes; no signature, version or fetch | ❌ |
| C-22 | Config: hub address, credentials, project | `--server` / `KODEHUB_SERVER_URL` / `config.toml` (`cli/src/lib.rs::server_url`), `KODEHUB_TOKEN`; no project in the config, no `kodehub config` | 🟡 |
| C-23 | CLI is narrow; the local worker is separate | `kodehub-worker` is a container entrypoint started by the orchestrator, not a customer-side service | 🟡 |
| C-24 | CLI starts and wraps the agent; agent talks only to the CLI's MCP | None. Agents are started by the server (`agents/src/backend/claude_code.rs`, `scripts/claude-as.sh`) | ❌ |
| C-25 | In-cluster detection | None | ❌ |
| C-26, C-27 | Direct Claude Code session for additive work | Works today: remote agent + PAT + `kodehub mcp`, or the HTTP `/mcp` endpoint with OAuth (`routes/oauth.rs`) | ✅ |
| C-28 | Gateway refuses lock and claim from unwrapped sessions | No lock or claim calls exist to refuse | ❌ |
| C-29 | Identical tool signatures, contract test, drift check | One catalogue (`tools.rs`) feeds both the stdio MCP and `/mcp`, so the lists cannot drift today; the workflow tools and the contract test do not exist | 🟡 |
| C-4, C-19 | Bidirectional Git sync run by the CLI | Import and export are container jobs started by the **server** (`worker/src/git.rs`, `routes/queue.rs::git_import/git_export`) — the server reaches into Git | ⚠️ |
| C-9 – C-13 | Granularity setting, completeness, timer, warning, tag | `git_export` setting `{repo_url, branch, every_hours}` only | ❌ |
| C-14 – C-18 | Fixed repository layout | Export writes the renderer's layout (crate / package files), not `src/<context>/<container>/<component>/` | ⚠️ |
| C-20, C-21 | Pull as a work item against the exact release; skip unchanged path+hash | Import stages units for an import agent to map onto C4; no release label, no path+hash memory | 🟡 |

### Part A — Hosted (A5, A6), packaging (A7)

| Id | Topic | Code today | Status |
| --- | --- | --- | --- |
| O-1, O-9 | One private core per customer, many people, audited | Multi-user, orgs, audit exist; nothing is "hosted" | 🟡 |
| O-2, O-12 | Orchestration agent: fixed action list, metadata only | `orchestrator.rs::sysadmin_check` reads CPU load and queue depth deterministically, then queues a `sysadmin` **LLM agent** to change caps (`set_caps`). Not the O-12 list, not rules only, no access-control proof | ⚠️ |
| O-3 | Deterministic coordination in the core | Queue, overlap and gates are deterministic; negotiation falls back to an LLM architect (see H-13) | 🟡 |
| O-4, O-6 | Customer-side worker builds and tests, reports through the API | The orchestrator starts build and test Jobs itself and reads results from storage (`runner/src/jobs.rs`); no result-upload API | ❌ |
| O-5 | The gateway | None. `kodehub-server` is API, MCP, auth, orchestrator and static UI in one process | ❌ |
| O-7, O-8 | `platform` and worker identity on results; policy | `test_logs` have neither | ❌ |
| O-10 | Outage reservoir | Not built | — (deferred by the spec) |
| O-11 | Known limit | Nothing to build | — |
| F-1 – F-3, F-6 – F-8 | Modules, first-party agents, model per role, delivery | Agents run inside the server process or as Jobs with internal tokens; `agent_model` setting with per-type override | 🟡 |
| F-5 | Budget cap stops new claims, running work finishes | `budget_usd`, `queue.rs::project_at_budget`, `metering.rs` (tested in `s8_agents.rs`) | ✅ |
| F-4, F-9 | Pricing, marketplace | Not built | — (open / future) |
| A2 | The hub never calls a generative LLM | ⚠️ `kodehub-server` links `kodehub-agents` and, with the `local` runtime, runs agent backends in-process (`server/src/lib.rs`, `routes/agents.rs` chat); the architect resolves negotiations | ⚠️ |
| P-1 | `core-` / `hosted-` names and `kodehub/layer` label | Workloads `kodehub-server`, `kodehub-scheduler`, `storage`; images `kodehub/kodehub:dev`, `kodehub/agent:dev`, `kodehub/test-*`; no label (`deploy/k8s/*.yaml`) | ❌ |
| P-2, P-6 | Code in the lowest layer; five-container core | One server image plays every role; no gateway, no web container | ❌ |
| P-3 | Manifests by layer | One flat `deploy/k8s/` | ❌ |
| P-4 | Build check: core never depends on hosted | No hosted code, no check | ❌ |
| P-5 | CLI and worker are core | Crates exist (`kodehub-cli`, `kodehub-worker`) | 🟡 |
| A7 storage | S3-compatible, SeaweedFS or the customer's bucket, chosen in settings | `kodehub-storage` (local / cloud / hybrid modes, D-054) chosen by a ConfigMap at deploy time (`scripts/k8s.sh storage_profile`), not in the web app | 🟡 |

### Part A — ontology (A10)

| Id | Topic | Code today | Status |
| --- | --- | --- | --- |
| N-1 | Ontology stored in the graph, readable by API and MCP | Constants in `kodehub-core/src/model.rs` (`DOCUMENT_COLLECTIONS`, `EDGE_COLLECTIONS`, `edge_definitions`) | ❌ |
| N-2 | Write-boundary enforcement | Edge endpoint pairs are enforced by the named graph (`schema.rs`), tenancy by the store (`arango.rs`). No property, type or unknown-collection checks; no ArangoDB schema validation | 🟡 |
| N-3 – N-5 | `req` / `fill` / `inh` / `opt` / `sys`; saved fills; read-time inheritance | Not modelled. Layered **settings** resolve app → user/org → project (`store/src/settings.rs`), which is a different mechanism | ❌ |
| N-6, N-7, N-8 | Edges over properties; immutable versions; `_key`, `project`, `created_at`, `created_by` | Holds in the main (`o1_tenancy.rs`, `o3_version_tree.rs`); `created_by` is not on every document | 🟡 |
| N-9, N-10, N-12 | `releases`, label fields, `root_hash`, candidate = open | See Part B | ❌ |
| N-11 | `color`, `language`, `build_targets` inherited; `platform` on builds | None | ❌ |
| N-13 | Property lists and defaults on every node | Properties are whatever the code writes | ❌ |
| N-14 – N-21 | `hubs` collection, `has_hub`, `has_member`, defaults, `member_count` | D-056 made the collection the hub; no hub documents | ⚠️ |
| N-22 | Plural hub → singular member type (`users` --1:M--> `user`), shown in the stored ontology, `docs/ontology.md`, API, MCP and UI | No stored ontology and no hub nodes, so nothing presents the pair. Type names are the plural collection names everywhere: `DOCUMENT_COLLECTIONS` in `kodehub-core/src/model.rs`, the collection tables of `docs/ontology.md`. No singular type label exists | ❌ |
| A10.2 | Nodes and edges | All collections exist except `hubs`, `docs`, `doc_versions`, `releases`; edges missing: `has_hub`, `has_member`, `has_release`, `documents`, `summarizes`. The code also has `interacts_with` and `exercises` (D-065 UI review) which A10.2 does not list, and work-item states (`queued, claimed, done, failed, blocked, cancelled`) that differ from the A10.2 enum | 🟡 |

### Part A — documentation (A11)

| Id | Topic | Code today | Status |
| --- | --- | --- | --- |
| DOC-1 – DOC-16 | `docs`, `doc_versions`, edges, staleness, documentation agent, roll-up, depth, release documents, markdown, child directive, caching | Nothing. The only prose is the `philosophy` document and `description` fields | ❌ |

### Part B — releases and versions

| Item | Code today | Status |
| --- | --- | --- |
| B1 / B4.5 rename | `project_version` / `project_versions` in 32 files under `crates/` and `app/src` (179 occurrences on 164 lines, by `grep -rE 'project_versions?'`; other spellings such as `ProjectVersion` and `project-versions` are extra): collection, `has_version` from the project, `has_work_item`, `has_deployment`, `based_on`, routes `/api/project-versions…`, MCP tools `list_project_versions`, `new_project_version`, `freeze_project_version`, CLI `kodehub version`, UI type `ProjectVersion` and strings, `projects.current_version` | ❌ |
| B2 keep | Stable identity, full child lists, one transaction with compare-and-set on `tree_rev` (`tree.rs::apply_tree_changes_in`), one walk to read, hotfix `based_on` | ✅ |
| B3 one stream | No branch collections | ✅ |
| B4.6 label | `name` + `number` only | ❌ |
| B4.7 defaults | `next_version_number` (max + 1) | ❌ |
| B4.8 root hash | None on the release | ❌ |
| B4.9 candidate / frozen | `open` / `frozen` stored; version states candidate / accepted / discarded on `has_version`, live and retired computed (`docs/ontology.md`) | 🟡 (decision to record) |
| B4.10 platforms | See H-28 | ❌ |
| B4.11 concurrency | In place, tested in `o3_version_tree.rs`, `o4_work_item_proposals.rs` | ✅ |
| B4.12 sync hook | A release exposes `state`; no label, no "all tests and use cases passed" | ❌ |
| "changeset" wording | 26 files still say it: `agents/src/engine.rs` (20), prompts `coder.md`, `reviewer.md`, `orchestrator.md`, `app/src/components/MissionBanner.tsx`, `NodePanel.tsx`, `AgentsPanel.tsx`, `App.tsx`, `theme.css`, `lib/api.ts`, server routes and tests | ⚠️ |
| Old-terms check | None | ❌ |

### Part C — UI

The UI review was applied once already (decision "D-065 UI review of Dec 1", top of
`docs/decisions.md`; tests `crates/kodehub-server/tests/s12_ui_review.rs`,
`app/e2e/v01.spec.ts`). Each item was checked against the code again:

| Item | Code today | Status |
| --- | --- | --- |
| C1.1 password manager | Secrets use a masked text field with `autoComplete="off"` and distinct `name`s (`ConfigurationScreen.tsx` Credentials, `kh-*` names); `type="password"` only in `SignIn.tsx`. No test asserts it | 🟡 (test missing) |
| C1.2 engagement selector | Gone from UI, registry and readers. The only two matches for `human_engagement` in `crates/` and `app/src` are the tests that assert its absence: `crates/kodehub-server/tests/s12_ui_review.rs:156` (resolved settings) and `crates/kodehub-store/src/settings.rs:512` (registry) | ✅ (Rust tests exist; Playwright test to add) |
| C1.3 Recorded backend | Labelled "Recorded (demo and tests)" with help (`lib/settingsMeta.ts`) | ✅ (test to add) |
| C1.4 rework label | Exact text in `settingsMeta.ts` | ✅ (test to add) |
| C1.5 help icons | `components/Help.tsx`; every entry of `PROJECT_SETTINGS` has help, but several `Help` icons have no test id, and settings in the server registry with no UI row (`test_levels_up`, `agent_caps_hard_limit`, `overlap_absorb_threshold`, `negotiation_rounds`, `parent_ready_requires_children`, `lease_secs`, `agent_model`, session and token lifetimes, `open_registration`) are neither shown nor explained | 🟡 |
| C1.6 row editors | Cadence rows (`SchedulesBody`), cap on each agent type (`AgentBody`); stored shapes unchanged and validated (`settings.rs::validate_value`) | ✅ (per-item test to add) |
| C1.7 kickoff | Default `false`; `POST /api/projects/{id}/kickoff` starts it (`routes/identity.rs`), tested in `s12_ui_review.rs` | ✅ |
| C2.1 Configuration graph | `ConfigurationScreen.tsx` draws a Cytoscape graph: project, agent types, schedules, backup, Git, credentials, releases, environments. Worker / test-container nodes on a schedule are not drawn | 🟡 |
| C2.2 caps on agent types | Done | ✅ |
| C2.3 releases in the graph | Release nodes and a releases overlay exist, using project versions (names, not labels) | 🟡 (Part B model) |
| C2.4 use cases on the Design graph | Done (`exercises` edge, `DesignMenu.tsx`); tabs are Design, Requirements, Work, Configuration | ✅ |
| C2.5 overlays next to the node | `NodeOverlays.tsx`, `DesignMenu.tsx` and the code detail (`NodePanel.tsx` inside a `Popover`, `App.tsx`) open at the node. No test asserts the position | ✅ (test to add) |
| C2.6 Design label | `DESIGN_LABEL` in `App.tsx` | ✅ |
| C3.1 context menu | `DesignMenu.tsx` (add child, test, requirement, use case, connect); the requirement pill overlay has "+ Add requirement" | ✅ (tests per action to add) |
| C3.2 requirements overlay | Overlay next to the node with a "Philosophy (used as tiebreaker)" link | ✅ |
| C3.3 "path of" pill | Help icon on the pill (`App.tsx`, `help-path`); the spec asks for a tooltip and a consistent close / reopen | 🟡 |
| C3.4, C3.5 | Find, layout, time slider, status bar, terminal kept; human-defined nodes placed at once | ✅ |
| C6.1 – C6.9 | Nothing | ❌ |

### Test and environment hygiene

| Topic | Today | Status |
| --- | --- | --- |
| Integration tests use their own databases | `store/src/testutil.rs::temp_store` creates `lt_<prefix>_<uuid>` and drops it | ✅ |
| Playwright uses its own database | `app/playwright.config.ts` starts a host server on port 7989 with database `kodehub_e2e_<time>`, dropped in `e2e/teardown.ts` | ✅ (S10: the address comes from `app/e2e/arango.ts` for both, default `127.0.0.1:18529`; the teardown lists the databases and fails if its own is left) |
| In-cluster smoke | `scripts/k8s.sh smoke` signs up a `smoke<time>` user and a `smoke` project in the hub it is pointed at, and deletes both again (S5); on a hub nobody has signed up to it is the first account and can still remove itself (S10, D-131) | ✅ |
| The live hub is not a test's | `make check` lists the live hub's users and projects before and after and fails on a difference or a left-over test database (`scripts/check-live-hub.sh`, S10, D-130) | ✅ |
| `make deploy` | Restarts the workloads; never drops the live database | ✅ |

## 2. Architecture decisions for the layering

Recorded as D-074 and D-075 (N-22) in `docs/decisions.md`. Summary:

- **Requirement ownership.** Each requirement id has one owning step (section 4). Where part of
  it is delivered earlier, the earlier step says so, and the owning step closes it.
- **Processes.** The Rust workspace stays. The five-container core is reached by naming and by
  adding one binary (`core-gateway`), not by splitting crates for tidiness (P-2). The
  orchestrator kept the in-process model clients until S9 moved every model call out of the
  hub, into `hosted-agent` (D-124).
- **One tool catalogue.** The workflow tools (C-2) are added to the single catalogue in
  `kodehub-core/src/tools.rs`, so the CLI's MCP and the gateway's MCP are generated from the
  same definitions, and the contract test proves it.
- **Tests never touch the live hub.** Rust tests keep `temp_store`; Playwright keeps its own
  database; the cluster smoke test cleans up what it creates (S5) and later runs in its own
  project that it deletes (S10).

## 3. Build plan

Each step ends with `make check` green and every acceptance criterion covered by an automated
test named in the step's report.

### S1 — Part B: releases and versions

**Status: built** (decisions D-076 to D-081). Tests: `kodehub-core/src/semver.rs` (unit),
`kodehub-store/tests/b1_releases.rs`, `kodehub-server/tests/b1_releases_api.rs`,
`kodehub-core/tests/terms_check.rs`, `app/src/lib/releases.test.ts`,
`app/e2e/releases.spec.ts`. Open: locks in criterion 7 arrive with S6; the wording of hard
rule 1 in `CLAUDE.md` is left to the owner (D-081).

Covers: B1, B2, B3, B4.5 – B4.12, every B5 check, H-1, H-2, H-16, H-17, H-18, H-28, H-29, N-9,
N-10, N-12, A12 question 1.

- Rename the collection `project_versions` → `releases`; the project's edge `has_version` →
  `has_release`; `projects.current_version` → `default_release`; routes `/api/project-versions…`
  → `/api/releases…`; MCP tools `list_releases`, `new_release`, `freeze_release`; CLI
  `kodehub release new|list|freeze|diff`; UI types and strings; docs (`docs/ontology.md`,
  `README.md`, `CLAUDE.md` hard rule 1 wording).
- A start-up migration renames an existing `project_versions` collection and rewrites
  `has_version` edges from `projects/*`, `_from` / `_to` of `contains`, `based_on`,
  `has_work_item`, `has_deployment`, and stored references, then updates the named graph.
- Label fields with saved fill defaults, semantic-versioning ordering in one function in
  `kodehub-core`, `root_hash`, `build_targets` on containers and components, `platform` on
  `builds`, release completeness, and the sync hook fields.
- Remove "changeset" from prompts, UI strings, engine and route names.
- `scripts/check-terms.sh` wired into `make check`.

**Accept:**
1. (B5.1, N-9) After bootstrap and after migrating a database created by the previous build,
   no `project_versions` collection exists; `releases` and `has_release` hold the data; the
   named graph has no edge definition naming `project_versions`. Test migrates a fixture
   database and compares release, edge and deployment counts before and after.
2. (B5.2, B4.6, H-17) Unit tests: `1.2.9 < 1.2.10`, `1.2.3a < 1.2.3b`, `1.2.3-beta.1 < 1.2.3`,
   `1.2.3+win` equals `1.2.3` for ordering; `GET /api/releases` returns newest first by that
   order; `label` is computed (`major.minor.patch[-prerelease][+build_metadata]`) and a client
   cannot set it.
3. (B5.3, B4.7, N-10) Creating a release with no numbers saves the previous major, minor and
   patch + 1; with only `minor` given, patch is 0 (recorded choice); the saved numbers do not
   change when an earlier release is later relabelled.
4. (B5.4, B4.8, H-29) Every release has `root_hash`; changing one code node changes the root
   hash of the open release and of no frozen or earlier release; two releases with identical
   trees have equal root hashes; a `verify` API call recomputes it from the tree and matches.
5. (B5.5) A test reads release N with 1 and with 30 releases present and asserts the same
   number of documents and edges read (counted through the store's query statistics).
6. (B5.6, B4.11) Changing one code node writes exactly one new version per ancestor level
   plus their `contains` edges and moves the release's root edge, in one transaction; a
   concurrent writer with a stale `tree_rev` is refused and retried.
7. (B5.7) Requirements (`applies_to`), intents (`intends_changes`) and, once S6 adds them,
   locks attach to identity nodes and are unchanged after three new versions of the node.
8. (B4.9, N-12) `state` is `open` or `frozen`; the API reports `candidate: true` while open
   and not all tests have passed; freezing on the first deployment beyond the lowest
   environment still holds; a frozen release refuses edits; a hotfix is a new release
   `based_on` the frozen one. The reconciliation of candidate / live / retired / discarded is
   recorded in `docs/decisions.md`.
9. (B4.10, H-28) A container may set `build_targets`; a component without its own inherits
   the container's; an interpreted component has none. A build records `platform`. A release
   reports `complete: false` until every declared target has a build and passing tests, and
   `true` for a release with no targets whose tests pass.
10. (B4.12) `GET /api/releases/{key}` returns `label`, `state`, `tests_passed`,
    `use_cases_passed` and `complete`.
11. (B3, H-18) A test asserts no collection named for branches or lines exists.
12. `scripts/check-terms.sh` fails on `project_version`, `changeset`, `validFrom` / `validTo` /
    `valid_from` / `valid_to`, and release membership by `supports` edges, outside an explicit
    allow-list (decision log, historical docs 00 – 10, the migration, the check itself); a
    test plants each term in a temporary file and sees the check fail.
13. Playwright: the Configuration graph shows release nodes by label; creating a release
    shows the next label; no visible text says "project version" or "changeset".

### S2 — A10: the stored, enforced ontology

**Status: built** (decisions D-083 to D-086). Tests: `kodehub-core/src/ontology.rs` (unit,
including the comparison with the A10.2 tables and with `docs/ontology.md`),
`kodehub-store/tests/a10_ontology.rs`, `kodehub-server/tests/a10_ontology_api.rs`,
`app/src/lib/ontology.test.ts`, `app/e2e/ontology.spec.ts`. Open, for the owner: A10.2 property
names differ from the stored names in many places and are carried as `spec_name` (D-083);
ArangoDB on its own refuses an edge that leaves its graph but not every disallowed pair inside
it (D-084).

Covers: N-1 – N-8, N-11, N-13 – N-22, the node and edge tables of A10.2.

- One ontology definition in `kodehub-core` (node types, edge types, properties with type,
  rule and default) written to the graph at bootstrap as `ontology_node_types`,
  `ontology_edge_types` (properties embedded or as nodes — choose and record), served by
  `GET /api/ontology` and an MCP tool `get_ontology`. The same definition generates the
  ArangoDB collection schema validation and the API validator.
- `hubs`, `has_hub`, `has_member`; `docs`, `doc_versions`, `documents`, `summarizes` as
  ontology entries (behaviour in S4).
- Reconcile: `interacts_with` and `exercises` (kept as ontology entries, recorded),
  work-item states, system collections (listed as system types, outside the graph), D-056.

**Accept:**
1. (N-1) `GET /api/ontology` and MCP `get_ontology` return every node type and edge type of
   A10.2 with properties, types, rules and defaults; a test compares the stored documents
   with the in-code definition and with the collections that exist (no collection without an
   ontology entry, no entry without a collection).
2. (N-2) Through the API and directly against ArangoDB: an unknown node type, an unknown
   property, a wrong type and an edge with a disallowed endpoint pair are each rejected. The
   direct write is rejected by collection schema validation or the named graph.
3. (N-3, N-4) A `req` property left out is rejected; a `fill` property left out is saved
   with its computed value and does not change when its source changes later; an `opt`
   property left out is absent from the stored document (no null); a client write to a `sys`
   property is rejected.
4. (N-5, N-11) Inheritance at read time: a component with no `color` reads its container's;
   changing the container changes the component's read value with no write to the component
   (its `_rev` is unchanged); setting the component's own value overrides; clearing restores.
   The full chain is tested in order: node, `contains` parent, project, nearest hub, parent
   hubs, owner org, cluster. `language` and `build_targets` use the same resolver (replacing
   the S1 fallback). The API marks each inherited value with where it came from.
5. (N-6, N-7, N-8) Every project-scoped document written by the seed has `_key` starting
   `<project>.`, `project`, `created_at`, `created_by`; version collections refuse updates.
6. (N-13) Every node and edge in A10.2 exists with the listed properties; a table-driven
   test creates one of each with only its `req` properties.
7. (N-14, N-15) Bootstrap creates the six top hubs hanging from `meta/cluster` by `has_hub`;
   a new user, org, remote agent, project, work item and audit entry each belongs to exactly
   one hub of its kind, the top hub when none is named; a second membership is refused.
8. (N-16, N-17, N-18) A child hub of the same kind can be created, of another kind not; a
   user in `sales` with no `time_zone` reads the sales hub's, then the top hub's, then the
   cluster's; hub `defaults` with a non-`inh` key or a wrong-typed value are rejected.
9. (N-19) `member_count` is a maintained counter (correct after 1,000 inserts and 10
   removals, without counting edges); the traversal and map APIs refuse to expand
   `work_queue` and `audit_logs` membership, and listing work items uses an indexed query
   (asserted from the query plan).
10. (N-20, N-21) Project contents hang from the project node as before; `docs/ontology.md`
    matches the stored ontology (a test compares the collection and edge names in the file
    with the definition); the D-056 reconciliation is recorded.
11. (N-22) Every node type in the stored ontology has a singular type label (`user`,
    `project`, `requirement`, `context`, `code_version`, …) and the plural name of the
    collection that stores it; the two are different fields and a table-driven test checks
    every type has both. For the six hub kinds the ontology holds a `has_member` entry from
    the plural hub to the singular member type with cardinality `1:M`: `orgs` → `org`,
    `users` → `user`, `remote_agents` → `remote_agent`, `projects` → `project`,
    `work_queue` → `work_item`, `audit_logs` → `audit_log`; project-scoped types read
    `project` --1:M--> type (N-20). Tests: `GET /api/ontology` and MCP `get_ontology` return
    the six pairs with both names and the cardinality, and equal each other; a member node
    read through the API reports the singular label as its type; the `docs/ontology.md`
    comparison of criterion 10 also checks the six pairs, the singular labels and a link to
    `docs/img/ontology-drawing-2026-11.png`; a Playwright test opens the ontology view in the
    web app and sees each hub drawn as two things (the plural hub and the singular member
    type) joined by `has_member` marked 1:M. Collection names, keys and routes do not change.
12. All earlier tests still pass with enforcement on (no enforcement switch that tests turn
    off).

### S3 — Part C: UI changes C1-C5

Covers: C1.1 – C1.7, C2.1 – C2.6, C3.1 – C3.5, C4 (order), C5 (conflicts recorded).

**Status: built** (decision D-087). Tests: `app/e2e/s3_ui.spec.ts` (one Playwright test per
item, named by its C number), `app/src/lib/settingsMeta.test.ts` and
`app/src/lib/labels.test.ts` (unit), `kodehub-store/src/settings.rs`
(`every_registry_setting_is_explained_or_listed_as_not_shown`, the registry walk of criterion
5), and the earlier `kodehub-server/tests/s12_ui_review.rs` and `app/e2e/v01.spec.ts`. What the
audit table above marks 🟡 was closed here: help icons with test ids on every node of the
Configuration graph and rows for four settings that had none; a cap can be added to and
removed from an agent type; a click on a context, container or component opens an overlay
beside it; the philosophy opens in its own overlay; overlays go to the node's left when the
right has no room. Open, recorded in D-087: three settings in the registry are read by no code
(`lease_secs`, `test_levels_up`, `agent_model`); they are listed as not shown, not wired.

Most items exist (audit above). This step closes the gaps and gives every item its own
Playwright test in `app/e2e/`.

**Accept (each is a Playwright test unless noted):**
1. (C1.1) Opening Configuration shows no `input[type=password]`; every secret field has
   `autocomplete` `off` or `new-password` and a distinct `name`; the sign-in form keeps
   `username` / `current-password`.
2. (C1.2) No engagement selector is rendered; the settings API has no `human_engagement`
   key (Rust test); a node no human defined is planned by agents in recorded mode.
3. (C1.3) The Recorded option's help says it calls no model and replays a recording.
4. (C1.4) The label reads exactly "Rework cycles before escalating to an architect agent".
5. (C1.5) Every setting shown has a help icon with a test id whose text states what it does
   and its default; a unit test walks the server's settings registry and fails if a
   project-level setting has neither a UI row with help nor an entry in a documented
   "not shown" list.
6. (C1.6) Agent caps: add, change and remove a cap on an agent type, including a custom
   type, with validation; cadence: add and remove rows with units; the stored `agent_caps`
   and `test_cadence` shapes are unchanged (asserted through the API).
7. (C1.7) Creating a project queues no work item and starts no agent (API assertion after
   creation); "Start the build" starts the chain; the help text describes the chain.
8. (C2.1, C2.2) The Configuration graph has a project node with agent type nodes (each
   showing its cap), schedule nodes with a worker / test-container node, and a backup node.
9. (C2.3) Releases are nodes on the Configuration graph with Part B labels; there is no
   Releases tab.
10. (C2.4) Use cases are nodes on the Design graph; there is no Use Cases tab.
11. (C2.5) Editing any node in either graph opens an overlay whose bounding box is adjacent
    to the node (asserted by geometry); the code-detail panel opens as an overlay too; the
    graph canvas and the time slider are still present and the node count is unchanged.
12. (C2.6) The tab reads "Design", from the one constant (unit test on the constant's use).
13. (C3.1) Right-click on a context, container and component offers the right child, add
    test, add requirement (business or technical), add use case and connect; each action
    creates what it says; the requirement pill offers add requirement.
14. (C3.2) The requirements overlay is next to the node, contains no philosophy text, and
    its Philosophy link opens the philosophy separately.
15. (C3.3) The "path of" pill has a tooltip explaining it; close then reopen gives the same
    state.
16. (C3.4, C3.5) Find, auto layout, time slider, status bar and terminal still work; a
    human-added context and container are placed at once and agents plan only below them.
17. (C5) The conflicts with the v0.1 spec are recorded (already in the UI-review decision;
    confirm and extend).

### S4 — A11 documentation with C6

Covers: DOC-1 – DOC-16, C6.1 – C6.9.

**Status: built** (decisions D-089 and D-090). Tests: `kodehub-core/src/markdown.rs` (unit:
rendering, sanitising, child directives), `kodehub-store/tests/a11_documentation.rs` (criteria
1, 2, 4, 5, 6, 7), `kodehub-server/tests/a11_documentation_api.rs` (criteria 3, 4, 5, 8, 9, 10
at the API and the agent dispatcher, in recorded mode), `app/src/lib/docs.test.ts` (the
browser's allow-list), `app/e2e/docs.spec.ts` (criteria 9 to 13 in the UI, with the speed
measurement recorded in `docs/STATUS.md`). The audit row for DOC-1 – DOC-16 above is closed by
this step. Left to the steps the plan already names: the signed delivery of the documentation
profile (S6) and exporting documents to a repository README (S8). Images for documents were
not built in this step; step S11 added them (kept in object storage, D-137). What is still
not built is their export on a Git push (see the deferred table in section 4).

**Accept:**
1. (DOC-1) `docs` and `doc_versions` with `documents`, `summarizes` and `has_version`; a
   node has at most one active document (a second is refused); revisions are immutable.
2. (DOC-4) A node document records `written_against`; after a new version of the node the
   API reports it stale with both versions; staleness is not stored.
3. (DOC-5) A `documentation` agent type is among the defaults with its own cheap model
   setting. In recorded mode: after a work item's tests pass it writes documents for the
   stale nodes only, one node per run; the coding agent's permissions do not include writing
   node documents (refused by the API); the work item's change log is in the agent's input.
4. (C6.5, DOC-5) A human edit writes a revision authored by the human; the documentation
   agent's next run does not replace it but adds a `proposed` revision on top.
5. (DOC-6, DOC-13, DOC-14) A container's document is built from its components' documents
   through `summarizes` (the agent's input contains child documents and no code); a parent
   body holds only its own text and a children placeholder; adding a context changes the
   project page's child list with no new project document revision.
6. (DOC-7) `documentation_depth` is a layered setting, default `components`: contexts,
   containers and components get documents, code nodes do not; setting `code` adds them.
7. (DOC-2, DOC-3, DOC-15) The project document exists from project creation, drawn from the
   philosophy. Creating a release creates its release document; freezing the release freezes
   the document and pins each child revision, so a later child revision does not change what
   the frozen release shows, while the open release follows the latest.
8. (DOC-8) The documents API is open to any authorised agent under the ontology rules; the
   public documentation profile is seeded (its signed delivery is closed in S6).
9. (DOC-9, C6.4) `GET /api/projects/{id}/document` reads by key (one document read, asserted
   from query statistics); rendered markdown is cached and the cache entry changes when a
   revision is written. Playwright measures the project page: usable in under one second,
   markdown visible before the first graph request completes; the number is written to
   `docs/STATUS.md`.
10. (DOC-10, DOC-11, C6.6) Bodies are Markdown; tables render; a Mermaid fenced block draws
    a diagram; `<script>`, `<iframe>`, `<style>` and `on*` handlers in a body are not in the
    rendered DOM (Playwright asserts no script ran) and the server sanitises on write.
11. (DOC-12, DOC-16, C6.7) Child directives render as accordions; opening one makes exactly
    one request and renders that child in place; a control opens it as its own page; the
    initial load requests only the project document; "explore the code" lists contexts, then
    containers, then components on demand.
12. (C6.1, C6.2) Opening a project lands on its project page with links to the Design and
    Configuration graphs; it lists releases newest first with labels; a frozen release shows
    its frozen document, an open one is marked "not final".
13. (C6.3, C6.8, C6.9) Every context, container, component, the project node and release
    nodes show a documentation button: quiet when current, a stale marker when stale, greyed
    when none; one click opens the overlay next to the node with the stale versions or the
    empty state; no new tab or side panel is added for documents.

### S5 — A7 packaging and naming, the gateway

Covers: P-1 – P-6, H-3, H-21, and the Local form of O-5 (O-5 is closed in S9).

**Accept:**
1. (P-1) Every Kodehub image and workload name starts with `core-` or `hosted-` and every
   workload has the `kodehub/layer` label; a script in `make check` parses the manifests and
   image tags and fails otherwise (ArangoDB and SeaweedFS are stock images, exempt).
2. (P-2, P-6, O-5 Local) The running core is `core-gateway`, `core-orchestrator`, ArangoDB,
   `core-storage` and `core-web`. The gateway is the only NodePort for API and MCP
   (`127.0.0.1:17878`); unauthenticated calls get 401 at the gateway; the orchestrator's
   service is not reachable from outside the cluster (smoke test asserts both). The same
   API and MCP calls return the same results as before (existing tests pass through it).
3. (H-21) Sessions, tokens and agent permissions are checked at the gateway for people and
   agents alike; an in-cluster caller without a credential is refused.
4. (A7 storage, H-3) The object store is chosen in settings in the web app (local SeaweedFS
   or the customer's S3 bucket) and the choice takes effect without redeploying; a source
   body above a size setting is stored in `core-storage` with only its hash and location in
   the graph, and reads return it unchanged.
5. (`core-worker`) Build and test containers start from one base image with a role.
6. (P-3) `deploy/k8s/core/` and `deploy/k8s/hosted/`; `make up` applies only `core/`; a
   test applies the hosted overlay with `--dry-run=server`.
7. (P-4) `scripts/check-layers.sh` in `make check` fails when a `core-` crate depends on a
   `hosted-` crate (tested with a planted dependency).
8. (P-5) The CLI and worker are built as core artefacts; the real container list is in
   `deploy/README.md`.
9. `make up`, the in-cluster smoke test and `make check` pass; the smoke test removes the
   user and project it creates.

### S6 — A4/A4.1/A4.5 and A3.3: the customer-side CLI

**Status: built** (decisions D-097 to D-104). Tests: `kodehub-server/tests/s6_workflow.rs`,
`kodehub-server/tests/s6_cli.rs`, unit tests in `kodehub-core/src/nodefile.rs`,
`kodehub-core/src/profiles.rs`, `kodehub-cli/src/config.rs`, `files.rs`, `agent.rs`,
`profile.rs`; `scripts/check-mcp-drift.sh` with `docs/mcp-contract.json`. Open (D-104): quotas
on CLI claims (S7), the TokenReview RBAC binding in the manifests (tested against a stand-in,
not the cluster), a screen for sessions and locks, and H-6's one exception for a person's
first request (D-098).

Covers: C-1, C-2, C-3, C-5, C-6, C-7, C-8, C-22, C-24 – C-29, H-5 – H-10, H-14, H-15, H-22,
and the A8 note on the MCP service.

**Accept:**
1. (C-22) `kodehub config set|show` holds hub address, credentials and project in a 0600
   file; every command uses it; nothing else changes when the address changes (a test runs
   the same commands against two hubs).
2. (C-25) Inside a cluster (service-account files present) the CLI uses the internal
   gateway address and its service identity; outside it uses the configured URL and token;
   the gateway authenticates both (unit test on detection, integration test on auth).
3. (C-24, C-1, H-10) `kodehub agent start -- <any shell command>` runs the string through
   the user's interactive shell (`$SHELL -ic`), so functions and aliases work; it records the
   pid and heartbeats every 30 s while the process is alive (interval is a setting; tests
   shorten it). Tests: a harmless command and a shell function defined in a temporary rc
   file both start; heartbeats arrive at the hub; after the process dies the heartbeat stops
   and the lease expires after three missed beats; a hook signal (`kodehub agent signal`)
   is recorded as activity without touching the conversation.
4. (C-2, C-29, A8) The catalogue has the eight workflow tools: `intro`, `next_work`,
   `claim` (with heartbeat), `declare_intent` (returns overlap), `lock` (and extend),
   `checkout`, `submit_change`, `report_test_results`. One contract test runs the same suite
   against the CLI's local MCP endpoint and the gateway's MCP; `scripts/check-mcp-drift.sh`
   in `make check` fails if either tool list (names, parameters, results) differs.
5. (C-28, C-26, C-27) A direct session (PAT or OAuth, not CLI-wrapped) can read, plan and
   write requirements, use cases and tests, and gets a refusal from the gateway on `claim`
   and `lock` whose text says to start a CLI-wrapped sub-agent; the same calls through the
   CLI succeed. Wrapping is proved by a credential the CLI obtains, not by a header a
   session could set.
6. (H-5, H-6, H-7) `next_work` returns the highest-priority claimable item; an item with no
   target node or no acceptance tests is refused at enqueue; a flag call on a node queues a
   follow-up item.
7. (H-8, H-22) Locks are lease records on identity nodes; the holder is visible to others;
   a second locker is refused and told who holds it; locks and claims of an agent that goes
   silent expire; a submission touching a node the agent has not locked is refused.
8. (H-9) The CLI sends a Merkle hash of its files; the hub answers which differ; only those
   are downloaded (asserted by counting transfers).
9. (C-3, A4.1) `checkout` writes locked nodes as ordinary files with the manifest, the
   extended-attribute hint, and inode tracking; a rename without the command is matched by
   inode, a delete-and-recreate by content similarity.
10. (C-6, C-7) `kodehub new-file` and `move-file` update the manifest; the intro text tells
    agents to use them; at submit an unrecognised file is matched or the submit stops with a
    question naming the file.
11. (C-8) Round trip with no edits: checkout then submit leaves the graph exactly the same
    (no new versions, edges or revisions; counts and hashes compared).
12. (H-14, H-15) Submit everything at once or one file at a time; a code submission without
    unit tests is refused; accepted nodes are flagged for the next test level.
13. (C-5) Agent profiles are served by the MCP server, versioned and signed (Ed25519, the
    public key shipped with the CLI); the CLI rejects a bad signature and honours a pinned
    version.
14. `make live-agent-test` (not in `make check`) starts a real agent with `clauded 2`
    through the CLI and shows its heartbeat and one claimed item.

### S7 — Local worker, backup and restore, platforms on results

**Status: built** (decisions D-105 to D-115). Tests: `kodehub-server/tests/s7_worker.rs` (the
worker binary with no database or storage credential, platforms, external results, the
required worker, the built-in worker token), `kodehub-server/tests/s7_hub_api.rs` (the CLI's
backup and restore across two hubs, the backup schedule, rollback and guardrails at the gate,
negotiation through the API), `kodehub-store/tests/s7_backup.rs` (dump, restore, compare every
collection and object, refusal of a hub that is not empty), `kodehub-store/tests/s7_guardrails.rs`
(rollback in both modes, quota, rate limit, circuit breaker, the stub decision model at all
four call sites, the five negotiation outcomes and the two-round default),
`kodehub-store/tests/s6_queue.rs` (the default by priority), unit tests in
`kodehub-core/src/decision.rs`, `kodehub-storage/src/dump.rs`, `kodehub-worker/src/serve.rs`,
`kodehub-runner/src/jobs.rs`; `app/e2e/s7_ops.spec.ts`; and the cluster smoke test, where
`core-worker` does the test run. Open (D-114): a Windows or macOS worker in the cluster,
rework from externally reported failures, a screen for negotiations.

Covers: C-23, O-4, O-6, O-7, O-8, H-4, H-11, H-12, H-13, H-19, H-20, H-23, H-24, H-25, H-30.

**Accept:**
1. (C-23, O-4, O-6) `core-worker` runs as its own service: it takes build and test work
   from the hub through the API, runs it in ephemeral containers, and uploads artifacts (by
   `closure_hash`) and results through the API only. A test runs it with no database or
   storage credentials and a full build-and-test cycle still completes. No LLM is called in
   a test container (hard rule 7, existing assertion kept).
2. (O-7) Every test result has `platform`; a target passes only with a passing result from
   its platform (a Linux pass does not satisfy a macOS target); an externally reported
   result (`POST` by a worker or CI token) is accepted; the stated limits (Kind is Linux
   only, Windows needs a Windows node, macOS is reported from outside) are in the docs and
   the UI help.
3. (O-8) Each uploaded result and artifact records the authenticated worker identity,
   platform and `closure_hash`; with the project policy `required_worker` set, promotion is
   refused until a result from that worker exists.
4. (H-28 through O-7) A release with targets linux and macos is complete only after a
   passing result from each.
5. (H-30) `kodehub backup` dumps the whole database and the object store to a local folder
   or an S3-compatible store; `kodehub restore` loads it into an empty hub and refuses a
   non-empty one; the `schedules` node of kind `backup` drives it and the Configuration
   graph's backup node edits it. Test: seed, dump, restore into an empty database and
   storage, compare every collection (documents and edges) and every object.
6. (H-4, H-19, H-20) Rolling back an agent's work walks downstream from its nodes, flags
   the dependants and queues retests, keeping them (default); with the `rollback_mode`
   setting on `revert` they are reverted too; the action is in the audit log and the
   timeline.
7. (H-23) Per-agent write quota and rate limit refuse the call over the limit; an agent
   whose changes fail tests N times in a window is suspended and its recent changes rolled
   back by criterion 6. No LLM is involved.
8. (H-24, H-25) One `DecisionModel` trait returning a choice, a score or yes / no, with a
   rules backend; queue priority, lock recommendation, negotiation outcome and anomaly score
   call it (tests swap in a stub backend and see each use).
9. (H-11, H-12, H-13) A blocked agent sees the holder and opens a negotiation record; the
   five outcomes are selectable; after two rounds without agreement the higher-priority
   item goes first; no LLM is called.

### S8 — A4.2-A4.4: bidirectional GitHub sync

Covers: C-4, C-9 – C-21.

**Accept (against local bare repositories, no network):**
1. (C-4, C-19) `kodehub sync push|pull|run` runs on the CLI's side; the server-side Git
   jobs and routes are removed or refuse; a test asserts no hub process runs `git`.
2. (C-9) `git_sync_granularity` is a layered setting with the six levels, default every
   release; user, org and project layers resolve as other settings.
3. (C-10) A release that is open, incomplete or has a failing test or use case does not
   sync; it syncs once complete; with `context` granularity a passing context syncs while a
   failing one waits.
4. (C-11, C-12) The timer accepts 15, 30, 45 … and refuses 10 and 20; each run commits
   what changed since the last run minus the overlap buffer; the UI shows a "not
   recommended" warning on the timer (Playwright); there is no per-change option.
5. (C-13) One sync is exactly one commit; a release sync tags it with the label.
6. (C-14, C-15, C-16) The repository has `README.md` (project document), `docs/<label>.md`,
   `src/<context>/<container>/<component>/` with `README.md` at each level and code files,
   `tests/` mirroring `src/`; child directives are plain relative links; the top README
   links "explore the code" to the contexts.
7. (C-17, C-18) Each node is written at one path; no symlink is created; a generated copy
   is marked and an edit to it is rejected on pull; the manifest maps every path to its
   node and survives a rename.
8. (C-20) A commit made in the remote becomes a work item labelled with the release it was
   based on; the hub's code is unchanged until the item is accepted through the normal
   gates. The spec's example is a test: push 1.2.0, edit in Git, the hub moves to 1.2.1,
   pull creates an item labelled 1.2.0.
9. (C-21) 200 files with 2 changed produce an item naming exactly 2 files and no new
   version for the other 198.
10. Push then pull with no edits changes nothing in either system.

**Status: built** (decisions D-116 to D-120). Tests: `kodehub-server/tests/s8_git_sync.rs`
(criteria 1 to 10, one test or more each, against local bare repositories, and the `kodehub`
command itself), `kodehub-server/tests/s9_git.rs` (the one-time import through the CLI and
the round trip), `kodehub-core/src/gitsync.rs` and `kodehub-cli/src/sync.rs` (unit tests),
`app/e2e/git_sync.spec.ts` (the Git sync node: six levels, the timer warning, 10 and 20
refused, what the CLI pushed and pulled). What it does not do is in D-120.

### S9 — A5/A6: the hosted service layer

Covers: O-1, O-2, O-3, O-5, O-9, O-12, F-1, F-2, F-3, F-5, F-6, F-7, F-8, A2 (no LLM in the
hub).

**Accept:**
1. (O-5) A gateway in forward mode sends every API and MCP call to a second hub and returns
   the same results as a local gateway (the S6 contract suite runs against it); locks and
   claims are granted only by the core; a write is reported successful only after the core
   confirms (a test kills the core mid-call and the client gets an error and nothing is
   stored).
2. (O-1, O-9) One core serves several people and agents under their roles, and every action
   is in the audit log.
3. (O-2, O-12) The orchestration agent is deterministic rules in `core-orchestrator` with
   exactly six actions; each is logged; setting "pause all work" in the web app stops new
   claims and clearing it resumes. Its credential can read operational metadata and is
   refused (403) on code, diffs, prompts, documents and test output — tested per endpoint.
4. (O-3, A2) No hub crate links a generative-model client: `scripts/check-no-llm.sh` in
   `make check` fails if `core-gateway` or `core-orchestrator` depend on the agent backends;
   coordination tests run with no model configured.
5. (F-1) `hosted-ops` switches Core, Testing, Build and release, Agents by role and
   Everything, and the standard bundles; an unknown module is refused.
6. (F-2, F-3, F-8) `hosted-agent` is one image run with a role; it uses a token with no
   more access than a customer's agent (a direct database or storage call from it fails);
   the model is chosen per role; the kickoff, cadence and escalation behaviour of v0.1 is
   unchanged (existing tests).
7. (F-5) Metering per module; at the cap new claims stop and running agents finish.
8. (F-6, F-7) A finished release and its artifacts can be downloaded; deploy-to-target
   runs only with a stored customer credential, which is encrypted, never logged and given
   to the deploy container only for its run.

**Status: built** (decisions D-122 to D-129). Tests, by criterion:
1. `kodehub-server/tests/s9_forward.rs` (the same answers as the core's own gateway; locks
   and claims by the core alone; a write the core did not confirm is an error and nothing is
   stored), and the whole server suite through a forwarding gateway (`make test-forward`).
2. `s9_forward.rs`, `one_core_serves_several_people_and_agents_under_their_roles_and_audits_each_action`.
3. `kodehub-server/tests/s9_orchestration_agent.rs` (every route of the router refused to
   the agent's token, by each method; pause and resume from the setting; each of the six
   actions carried out and logged), the rules' unit tests in `kodehub-server/src/ops.rs`,
   `kodehub-store/src/ops.rs`, `app/e2e/s9_hosted.spec.ts` (the setting in the web
   application), and the cluster check `scripts/k8s.sh` `ops`.
4. `scripts/check-no-llm.sh` with planted dependencies in
   `kodehub-core/tests/packaging_check.rs`; the coordination suites run with the recorded
   backend and no model credential.
5. `kodehub-hosted-ops/tests/s9_modules.rs` and the crate's unit tests.
6. `kodehub-hosted-agent/tests/s9_hosted_agent.rs`, `kodehub-runner` (the agent job is given
   a role and no private access), and unchanged `kodehub-server/tests/s8_agents.rs`,
   `m5_*`, `s8_agent_containers.rs` (moved to the API hand-off).
7. `kodehub-hosted-ops/tests/s9_modules.rs`,
   `usage_is_metered_per_module_and_the_budget_cap_stops_new_claims`.
8. `kodehub-server/tests/s9_delivery.rs`, and the Download button in
   `app/e2e/s9_hosted.spec.ts`.

What it does not do is in D-128.

### S10 — System test hardening

**Status: built** (decisions D-130 and D-131). By criterion:
1. `make fresh-up` (`scripts/fresh-up.sh`): `make up` against a second Kind cluster that did
   not exist, green, then that cluster is deleted; `make check` green on the live cluster.
   The live cluster itself was not deleted, on purpose (D-130).
2. `app/e2e/s10_system.spec.ts` (one person's road from the sign-up form to a frozen release
   and a hotfix) on top of the per-step files; the table of screens and flows against
   Playwright files is in `docs/STATUS.md`. No screen exists for agent sessions and locks
   (open since S6, D-104), so there is nothing to drive there.
3. `kodehub-server/tests/s10_system.rs`, `the_whole_workflow_from_sign_up_to_git_and_back`,
   steps (a) to (n) in order, plus a hotfix and a backup restored into an empty hub.
4. `scripts/check-live-hub.sh` as `make live-before` and `make live-after`, the first and
   last steps of `make check`; `app/e2e/arango.ts` and `app/e2e/teardown.ts`.
5. `README.md`, `docs/STATUS.md`.
Defects found and fixed on the way are listed in D-131.

No new features. **Accept:**
1. `make up` from a deleted cluster, then `make check`, both green.
2. Playwright drives every screen and flow added by S1 – S9 against the real server.
3. One API-level end-to-end test (Rust, recorded mode, its own database, a local bare Git
   repository) runs this sequence through the gateway and asserts the stated result of each
   step: (a) sign up a user and create a personal access token; (b) create a project, which
   has its project document; (c) add a context, container, component and code node with a
   requirement and a unit test, and create release 0.1.0 (label and `root_hash` returned);
   (d) enqueue a work item with a target node and acceptance tests; (e) start an agent with
   `kodehub agent start -- <a scripted shell command>` and see its heartbeat at the hub;
   (f) through the CLI's MCP: `intro`, `next_work`, `claim`, `declare_intent`, `lock`;
   (g) `checkout` writes the files and manifest; (h) the script edits one file and calls
   `submit_change` with a unit test; (i) the worker builds and runs the tests and reports
   results with `platform`; the item is accepted and the release's `root_hash` changes;
   (j) the documentation agent (recorded) writes the stale node's document; (k) the release
   reports `complete`, is deployed beyond the lowest environment and is `frozen`;
   (l) `kodehub sync push` makes exactly one commit tagged `0.1.0` with the fixed layout;
   (m) a commit made in the bare repository and `kodehub sync pull` create a work item
   labelled `0.1.0` and change no code until it is accepted; (n) the audit log holds an
   entry for every step above.
4. Integration tests, Playwright and the smoke test leave the live hub database at
   `127.0.0.1:17878` without new users or projects (a test lists both before and after).
   `app/e2e/teardown.ts` takes its ArangoDB address from the same source as
   `app/playwright.config.ts` instead of the wrong default `127.0.0.1:8528`, and after a
   Playwright run with `KODEHUB_ARANGO_URL` unset no `kodehub_e2e_*` database is left
   (asserted by listing databases).
5. `README.md` and `docs/STATUS.md` describe the system as built, with evidence per step.

### S11 — Completeness review

**Status: done** (decisions D-133 to D-141). Independent reviewers listed 26 gaps; each was
checked against the code, fixed with a test, or recorded as not built. The fixes and their
tests: `kodehub-server/tests/gaps_api.rs` (9 tests), `kodehub-store/tests/gaps_hub_repair.rs`
(3), `every_open_release_document_summarizes_its_contexts` in `a11_documentation.rs`,
`a_lock_stays_on_the_identity_node_across_new_versions` and
`a_lock_binds_the_hubs_own_agents_and_people` in `s7_guardrails.rs`,
`ending_the_cli_ends_the_agent_and_its_children` in `s6_cli.rs`, the `hosted-ops compute` part
of `s9_modules.rs`, unit tests in `kodehub-cli/src/agent.rs`, `kodehub-core/src/markdown.rs`,
`kodehub-core/src/ontology.rs`, `kodehub-runner/src/jobs.rs` and `kodehub-store/src/settings.rs`,
eleven Playwright tests at the end of `app/e2e/s3_ui.spec.ts`, the in-cluster CLI and terminal
part of the cluster smoke test (`scripts/k8s.sh`, `in_cluster_cli`), and the hosted layer in
`make fresh-up`. The record this step's criterion asks for is in section 4: "Every id, with
its test" marks each id done with the name of a test, and "Deferred or not built, with reason"
holds everything else, including what this step itself left open. An id marked "done, with a
limit" is built and tested, and the part of it that is not is a row of the deferred table.
`make check` results are in `docs/STATUS.md`.

**Accept:** every id in section 4 is checked against the code and its test; each is marked
done with the test's name, or moved to the deferred list with a reason; gaps found are fixed
and `make check` is green.

### S12 — UAT

Covers: the A9 milestone (Kodehub in Kodehub).

**Accept:** in the deployed hub a project named KodeHub exists whose graph represents this
repository (contexts, containers, components and code from the real crates and the app,
requirements from the specs, the project document, a first release with label and root
hash); an agent is started through the CLI with the shell command `clauded 2`, its
heartbeat is seen by the hub, and it claims and submits one work item; the project survives
a later `make check`.

**Done on 2026-12-12, in two passes:** `docs/12-uat-kodehub-in-kodehub.md` says exactly what
was done and seen. The first pass was rejected by the verifier: the live agent's change
stopped at `reviewing` (the hub started its own review agent, D-159), no code change had
been accepted into the project, and five smaller defects were open. The fix round built
what was missing (D-162 to D-167): a submitted change goes to the project's own review
agent and its worker's test results when the hub runs neither; a cadence level can be off
and a waiting run is not queued again; locks end at the hand-in; a new file carries its
whole name; a new work item lists the requirements up to its context; the header shows a
loading state. Then, on the project made again from the final code: a live `clauded 2`
coding agent handed a change in through the CLI, a second live `clauded 2` session
reviewed it as the project's own review agent, the project's worker reported its test, and
the hub accepted it into release 0.1.0. The criteria above are met: the project exists
with its graph, requirements, document and release; the agent's heartbeat was seen and it
claimed and submitted one work item; the project had the same counts and root hash before
and after the last `make check`. Still not built: the hub cannot build or test this
repository from its graph (D-153, D-166), so its tests are run in the repository and
reported by the project's worker.

## 4. Requirement ownership

Every id has one owning step.

| Ids | Step |
| --- | --- |
| B1 – B3, B4.5 – B4.12, B5 (seven checks), H-1, H-2, H-16, H-17, H-18, H-28, H-29, N-9, N-10, N-12 | S1 |
| N-1 – N-8, N-11, N-13 – N-22 | S2 |
| C1.1 – C1.7, C2.1 – C2.6, C3.1 – C3.5, C4, C5 | S3 |
| DOC-1 – DOC-16, C6.1 – C6.9 | S4 |
| P-1 – P-6, H-3, H-21 | S5 |
| C-1, C-2, C-3, C-5, C-6, C-7, C-8, C-22, C-24 – C-29, H-5 – H-10, H-14, H-15, H-22 | S6 |
| C-23, O-4, O-6, O-7, O-8, H-4, H-11, H-12, H-13, H-19, H-20, H-23, H-24, H-25, H-30 | S7 |
| C-4, C-9 – C-21 | S8 |
| O-1, O-2, O-3, O-5, O-9, O-12, F-1, F-2, F-3, F-5, F-6, F-7, F-8 | S9 |

Parts delivered before the owning step: O-5's Local form in S5; the CLI half of C-23 in S6;
`build_targets` with a plain container fallback (N-11) in S1; the seeded documentation
profile (DOC-8) is signed in S6; documents are exported (DOC-10) in S8.

### Every id, with its test (the S11 record)

Written in step S11 (D-133 to D-141). Each id of the table above was checked against the code
and the test that exercises it. "Done" means built and covered by the tests named. "Done, with
a limit" means the same, and the part that is not built is a row of "Deferred or not built,
with reason" below, under the decision named. No id of the table above is left without one of
the two.

How tests are named here. A Rust test is its function name; the file is given once per row.
Files under `tests/` are named without their crate: `b1_releases.rs`, `a10_ontology.rs`,
`a11_documentation.rs`, `s5_objects.rs`, `s6_queue.rs`, `s7_backup.rs`, `s7_guardrails.rs`,
`gaps_hub_repair.rs`, `o3_version_tree.rs`, `o5_deployments.rs` and `m1_graph_core.rs` are in
`crates/kodehub-store/tests/`; `packaging_check.rs` and `terms_check.rs` in
`crates/kodehub-core/tests/`; `s9_modules.rs` in `crates/kodehub-hosted-ops/tests/`;
`s9_hosted_agent.rs` in `crates/kodehub-hosted-agent/tests/`; every other `*.rs` named without
a path is in `crates/kodehub-server/tests/`. Unit tests are named with their source file. A
Playwright test is its title in quotation marks, with its file in `app/e2e/`; a long title is
cut with "…".

#### S1: releases (Part B)

| Id | Result | Test |
| --- | --- | --- |
| B1 (words) | done | `terms_check.rs`: `every_retired_term_fails_the_check`, `the_repository_itself_is_clean`; `releases.spec.ts` "releases are labelled, ordered and shown on the Configuration graph" |
| B2 (keep what the repo does) | done | `o3_version_tree.rs`: `the_version_tree`; `m1_graph_core.rs`: `a_node_appears_once_per_release`; `kodehub-core/tests/golden_hash.rs`: `golden_hashes_are_stable` |
| B3, H-18 | done (D-142: one open release at the head of the stream, hotfixes beside it, work in flight follows a freeze) | `b1_releases.rs`: `there_are_no_branch_or_line_collections`; `gaps_pass2.rs`: `the_stream_has_one_open_head_and_hotfixes_stand_beside_it`, `work_in_flight_follows_the_stream_when_its_release_freezes`; `gaps_pass2_api.rs`: `one_stream_through_the_api_and_work_in_flight_follows_it`; the hotfix in `m7_deployments.rs`: `releases_deploy_freeze_hotfix_rollback_diff_bisect`. The second head of B3 is deferred by the spec (below) |
| B4.5, B5.1, N-9 | done | `b1_releases.rs`: `a_database_from_the_previous_build_is_migrated`; `kodehub-store/src/migrate.rs`: `references_and_field_names_are_rewritten`; `terms_check.rs`: `the_repository_itself_is_clean` |
| B4.6, B5.2, H-17, N-10 | done | `kodehub-core/src/semver.rs`: `numeric_segments_compare_as_numbers`, `other_segments_compare_alphabetically`, `a_prerelease_orders_before_the_plain_number`, `build_metadata_is_ignored_when_ordering`; `b1_releases.rs`: `labels_are_filled_saved_ordered_and_computed`; `b1_releases_api.rs`: `releases_api_labels_order_defaults_and_computed_fields`; `gaps_api.rs`: `a_release_takes_its_whole_label_and_refuses_what_it_does_not_know`; `s3_ui.spec.ts` "H-17 a release takes a pre-release suffix and build metadata in the UI, and an open release is relabelled" |
| B4.7, B5.3 | done | `kodehub-store/src/releases.rs`: `first_release_and_patch_plus_one`, `a_new_minor_or_major_starts_at_zero`; `b1_releases.rs`: `labels_are_filled_saved_ordered_and_computed` |
| B4.8, B5.4, H-29 | done | `b1_releases.rs`: `the_root_hash_follows_the_tree_and_only_the_tree`; `kodehub-store/src/releases.rs`: `root_hash_is_order_free_and_content_bound` |
| B4.9, N-12 | done | `b1_releases.rs`: `candidate_complete_and_build_targets`; `m7_deployments.rs`: `releases_deploy_freeze_hotfix_rollback_diff_bisect` |
| B4.10, H-28 | done | `b1_releases.rs`: `candidate_complete_and_build_targets`; `kodehub-store/src/releases.rs`: `build_targets_are_normalised`; `s7_worker.rs`: `results_carry_their_platform_and_worker_and_a_release_needs_each_target` |
| B4.11, B5.6 | done | `b1_releases.rs`: `one_code_change_writes_one_version_per_level_and_nothing_else`; `o4_work_item_proposals.rs` (store): `acceptance_that_meets_another_writer_is_made_again_and_lands_once` |
| B4.12 | done | `b1_releases_api.rs`: `a_release_exposes_label_state_and_whether_everything_passed` |
| B5.5 | done | `b1_releases.rs`: `reading_a_release_costs_the_same_however_many_exist` |
| B5.7 | done | `b1_releases.rs`: `requirements_and_intents_attach_to_identity_nodes_across_versions`; `s7_guardrails.rs`: `a_lock_stays_on_the_identity_node_across_new_versions` (the lock half, added in S11, D-138) |
| H-1 | done | `o3_version_tree.rs`: `the_version_tree`; `a10_ontology.rs`: `fill_is_saved_once_opt_is_never_null_and_versions_are_immutable`; the two tests of B5.7 |
| H-2 | done | `b1_releases.rs`: `one_code_change_writes_one_version_per_level_and_nothing_else`, `reading_a_release_costs_the_same_however_many_exist` |
| H-16 | done | `b1_releases.rs`: `candidate_complete_and_build_targets`; `m7_deployments.rs`: `releases_deploy_freeze_hotfix_rollback_diff_bisect` (back to an earlier release); `o5_deployments.rs`: `deployments_promote_freeze_supersede_and_retry` |

#### S2: the stored, enforced ontology (A10)

| Id | Result | Test |
| --- | --- | --- |
| N-1 | done | `a10_ontology.rs`: `the_ontology_is_stored_and_matches_the_definition_and_the_collections`; `a10_ontology_api.rs`: `the_ontology_reads_the_same_through_the_api_and_mcp` |
| N-2 | done, with a limit (D-084, D-133) | `a10_ontology.rs`: `the_store_refuses_what_the_ontology_does_not_define`, `arangodb_itself_refuses_the_same_writes`; `a10_ontology_api.rs`: `the_api_refuses_what_the_ontology_does_not_define`; `gaps_hub_repair.rs`: `documents_an_earlier_build_wrote_are_brought_into_line_with_the_ontology`; `gaps_api.rs`: `a_release_takes_its_whole_label_and_refuses_what_it_does_not_know` |
| N-3, N-4 | done | `a10_ontology.rs`: `fill_is_saved_once_opt_is_never_null_and_versions_are_immutable`; `kodehub-core/src/ontology.rs`: `insert_rules`, `patches_and_client_writes` |
| N-5 | done, with a limit (D-135; D-143: one resolver for an agent's model) | `gaps_pass2.rs`: `an_agents_model_has_one_resolver`; `gaps_pass2_api.rs`: `the_api_reports_the_model_an_agent_runs_on`; `a10_ontology.rs`: `inherited_properties_resolve_up_the_chain_at_read_time`; `a10_ontology_api.rs`: `hubs_and_inherited_values_through_the_api`; `gaps_api.rs`: `inherited_properties_are_read_where_they_are_used`; `s3_ui.spec.ts` "N-5 a colour and build targets are set on a node and inherited by what it contains" |
| N-6, N-7, N-8 | done | `a10_ontology.rs`: `fill_is_saved_once_opt_is_never_null_and_versions_are_immutable` (keys, stamps, versions refuse updates); `kodehub-core/src/ontology.rs`: `project_documents_are_stamped`, `edges_connect_only_allowed_pairs` |
| N-11 | done | `a10_ontology.rs`: `inherited_properties_resolve_up_the_chain_at_read_time` (`color`, `language`, `build_targets`); `b1_releases.rs`: `candidate_complete_and_build_targets` (`platform` on builds); `s3_ui.spec.ts` "N-5 a colour and build targets are set on a node…" |
| N-13 | done, with a limit (D-083, D-133; D-145: the optional and system properties have a way in) | `gaps_pass2_api.rs`: `optional_and_system_properties_of_a10_2_have_a_way_in`, `created_by_names_a_node_or_system`; `kodehub-core/src/ontology.rs`: `every_a10_2_node_edge_and_property_is_defined`; `a10_ontology.rs`: `one_of_each_node_and_edge_with_only_required_properties` |
| N-14, N-15 | done | `a10_ontology.rs`: `six_top_hubs_and_every_member_in_exactly_one`; `gaps_api.rs`: `a_node_is_created_in_the_hub_that_is_named`; `gaps_hub_repair.rs`: `deleting_a_project_takes_its_work_items_out_of_the_hub` |
| N-16, N-17, N-18 | done, with a limit (D-135: a hub cannot be removed) | `a10_ontology_api.rs`: `hubs_and_inherited_values_through_the_api`; `kodehub-core/src/ontology.rs`: `hub_defaults_take_only_inherited_properties_of_the_member_kind`; `s3_ui.spec.ts` "N-16 the ontology view shows nested hubs, and the admin manages hubs, defaults and members there" |
| N-19 | done | `a10_ontology.rs`: `member_count_is_maintained_and_large_hubs_are_never_walked`; `gaps_hub_repair.rs`: `a_database_with_dangling_memberships_is_repaired_once` |
| N-20, N-21 | done (D-145: a context made through the node API hangs from the project) | `gaps_pass2_api.rs`: `a_context_made_through_the_node_api_hangs_from_the_project`; `kodehub-core/src/ontology.rs`: `docs_ontology_md_matches_the_definition`; `a10_ontology.rs`: `the_ontology_is_stored_and_matches_the_definition_and_the_collections`, `six_top_hubs_and_every_member_in_exactly_one` |
| N-22 | done | `kodehub-core/src/ontology.rs`: `every_type_has_a_singular_label_and_a_collection`, `six_hub_kinds_pair_a_plural_hub_with_a_singular_member`; `a10_ontology_api.rs`: `nodes_report_their_singular_type_and_global_nodes_are_not_read_generically`; `ontology.spec.ts` "the ontology view draws each hub as a plural hub and a singular member type" |

#### S3: the UI review (Part C, C1 to C5)

All Playwright titles in this table are in `app/e2e/s3_ui.spec.ts`.

| Id | Result | Test |
| --- | --- | --- |
| C1.1 | done | "C1.1 no field invites the browser's password manager" |
| C1.2 | done | "C1.2 the engagement selector is gone; what no person defined is planned by agents"; `app/src/lib/settingsMeta.test.ts` "no key is listed twice, and the engagement selector is gone" |
| C1.3 | done | "C1.3 the Recorded backend is explained"; "C1.3 the status bar shows the backend the project's agents follow, with the same name and an explanation"; `gaps_api.rs`: `the_hub_wide_agent_configuration_is_the_admins` |
| C1.4 | done | "C1.4 the rework setting has the reviewed label" |
| C1.5 | done | "C1.5 every setting has a help icon that explains it"; "C1.5 every control of the Git sync, Credentials and Object store nodes has its own help"; `kodehub-store/src/settings.rs`: `every_registry_setting_is_explained_or_listed_as_not_shown` |
| C1.6 | done (D-146: a new agent type's name is validated) | "C1.6 agent caps and the test cadence are rows to add, change and remove"; "C1.6 C2.1 a new agent type's name is checked in the form before anything is sent"; `gaps_pass2_api.rs`: `a_new_agent_types_name_is_validated` |
| C1.7 | done | "C1.7 creating a project starts nothing; a person starts the build"; `s12_ui_review.rs`: `design_graph_editing_and_explicit_kickoff` |
| C2.1, C2.2 | done | "C2.1 C2.2 Configuration is a labeled property graph around the project node" |
| C2.3 | done | "C2.3 releases are nodes on the Configuration graph; there is no Releases tab" |
| C2.4 | done | "C2.4 use cases are nodes on the Design graph; there is no Use Cases tab" |
| C2.5 | done | "C2.5 every node of both graphs is edited in an overlay next to it"; "C2.5 an overlay stays inside the window when its node is off screen" |
| C2.6 | done | "C2.6 the graph of what is built is called Design"; `app/src/lib/labels.test.ts` "are typed in one place only: everything else reads the constants"; "the new-project form calls the graph by its name" |
| C3.1 | done | "C3.1 the context menu creates children, tests, requirements, use cases and edges" |
| C3.2 | done | "C3.2 requirements open next to the node, with a link to the philosophy instead of its text"; "C3.2 C6.9 a requirement opens in an overlay next to its node, never a side panel, and Escape closes it"; "the requirements overlay names the level a requirement is inherited from" |
| C3.3 | done (D-146) | "C3.3 the \"path of\" pill explains itself and closes and reopens the same way"; "C3.3 the path pill is cleared with × while the requirement's editor is open, and stays cleared" |
| C3.4, C3.5 | done (D-146: badges scale with the graph; the graph ends above the Start the build bar) | "C3.4 C3.5 find, layout, time slider, status bar and terminal are kept; people define the top, agents plan below"; "C3.1 C6.8 small nodes keep their badges and documentation button, drawn no smaller than legible"; "C3 the Start the build bar does not cover the graph" |
| C4 | done; an order of work, nothing a test can show | The order was followed in S3 (D-087). There is no behaviour in C4 and so no test |
| C5 | done; a record, nothing a test can show | The conflicts with the v0.1 spec are written down in D-087. There is no behaviour in C5 and so no test |

#### S4: documentation (A11, C6)

| Id | Result | Test |
| --- | --- | --- |
| DOC-1 | done | `a11_documentation.rs`: `one_document_per_node_with_immutable_revisions` |
| DOC-2, DOC-3, DOC-15 | done | `a11_documentation.rs`: `project_and_release_documents` |
| DOC-4 | done (D-145: `written_against` must be a version of the node) | `gaps_pass2_api.rs`: `the_documents_api_checks_written_against`; `a11_documentation.rs`: `staleness_is_computed_from_written_against`; `kodehub-store/src/docs.rs`: `staleness_is_computed_from_the_versions` |
| DOC-5 | done | `a11_documentation_api.rs`: `the_documentation_agent_documents_stale_nodes_one_at_a_time`, `recorded_mode_documents_without_scripted_answers`; `gaps_api.rs`: `the_coding_agent_never_writes_the_document_and_the_documentation_item_closes` |
| DOC-6 | done | `a11_documentation.rs`: `depth_rollup_and_children_from_the_graph`, `every_open_release_document_summarizes_its_contexts` |
| DOC-7 | done | `a11_documentation.rs`: `depth_rollup_and_children_from_the_graph` |
| DOC-8 | done | `a11_documentation_api.rs`: `documents_api_project_page_safety_and_authorship`; `gaps_api.rs`: `the_coding_agent_never_writes_the_document_and_the_documentation_item_closes`; `kodehub-core/src/profiles.rs`: `every_shipped_profile_is_signed_by_the_shipped_key_and_matches_its_source` |
| DOC-9 | done | `a11_documentation_api.rs`: `documents_api_project_page_safety_and_authorship` (one read by key); `docs.spec.ts` "the project page is the front page: fast, text before graphs, safe, children on demand" |
| DOC-10 | done, with a limit (D-137: images are not exported) | `kodehub-core/src/markdown.rs`: `tables_and_fenced_diagrams_render`; `s8_git_sync.rs`: `a_complete_release_is_pushed_as_one_tagged_commit_in_the_fixed_layout` (a README in each folder) |
| DOC-11 | done, with a limit (D-137: images are not exported) | `kodehub-core/src/markdown.rs`: `tables_and_fenced_diagrams_render`, `scripts_iframes_styles_and_handlers_never_render`, `an_object_reference_becomes_an_image_served_by_the_hub`, `image_types_are_read_from_the_bytes`; `gaps_api.rs`: `a_documents_image_is_kept_in_object_storage`; `s3_ui.spec.ts` "DOC-11 an image added to a document is kept in object storage and shown to the signed-in reader" |
| DOC-12 | done | `kodehub-core/src/markdown.rs`: `child_directives_become_empty_markers`; `docs.spec.ts` "the project page is the front page: fast, text before graphs, safe, children on demand" |
| DOC-13, DOC-14 | done | `a11_documentation.rs`: `depth_rollup_and_children_from_the_graph` |
| DOC-16 | done | `docs.spec.ts` "the project page is the front page: fast, text before graphs, safe, children on demand" |
| C6.1, C6.2, C6.4, C6.6, C6.7 | done | `docs.spec.ts` "the project page is the front page: fast, text before graphs, safe, children on demand"; for C6.6 also `app/src/lib/docs.test.ts` "removes scripts, iframes, styles and everything inside them" and `kodehub-core/src/markdown.rs`: `writing_removes_raw_html_but_keeps_code_samples` |
| C6.3, C6.5 | done | `docs.spec.ts` "every documentable node has a documentation button that opens its document beside it"; for C6.5 also `a11_documentation.rs`: `an_agent_proposes_on_top_of_a_human_revision` |
| C6.8 | done | `docs.spec.ts` "every documentable node has a documentation button that opens its document beside it"; `s3_ui.spec.ts` "C6.8 with many releases every release node and the project node keep their documentation button" |
| C6.9 | done, with a limit (D-149: the Requirements tab stays; for the owner) | `docs.spec.ts` "every documentable node has a documentation button that opens its document beside it"; `s3_ui.spec.ts` "C3.2 C6.9 a requirement opens in an overlay next to its node, never a side panel, and Escape closes it" |

#### S5: packaging, naming, the gateway (A7)

| Id | Result | Test |
| --- | --- | --- |
| P-1 | done | `packaging_check.rs`: `this_repository_follows_the_naming_rules`, `every_broken_naming_rule_fails_the_check`; `kodehub-runner/src/jobs.rs`: `jobs_are_named_and_labelled_by_layer_and_started_with_a_role` |
| P-2 | done | `packaging_check.rs`: `this_repository_keeps_core_free_of_hosted_code`; `s5_gateway.rs`: `api_mcp_and_events_work_through_the_gateway`, `the_web_application_is_served_through_the_gateway`; the cluster smoke test (`scripts/k8s.sh`) |
| P-3 | done, with a limit (D-139) | `packaging_check.rs`: `a_crate_without_a_layer_and_a_core_manifest_with_a_hosted_image_fail`; the cluster smoke test applies `deploy/k8s/hosted/` with `--dry-run=server` and checks nothing hosted is deployed; applied for real by `scripts/fresh-up.sh` (`hosted_layer`) |
| P-4 | done | `packaging_check.rs`: `a_core_crate_that_depends_on_a_hosted_crate_fails_the_check`, `hosted_code_may_use_core_code_and_core_may_use_core` |
| P-5 | done | `packaging_check.rs`: `this_repository_follows_the_naming_rules`, `every_worker_image_is_built_on_the_one_worker_base`; `s5_objects.rs`: `default_test_images_are_named_core_worker` |
| P-6 | done, with a limit (D-139) | `s9_forward.rs`: `a_forwarding_gateway_answers_as_the_cores_own_gateway_does` (the same core containers behind a forwarding gateway); `s9_modules.rs`: `serve_keeps_the_hub_in_step_with_the_hosted_modules_settings`; the hosted containers on top of a running core only in `scripts/fresh-up.sh` |
| H-3 | done | `s5_objects.rs`: `a_large_source_body_lives_in_object_storage_and_reads_back_unchanged`, `a_large_proposed_body_is_offloaded_and_accepted_unchanged`; `s5_object_store.rs`: `the_object_store_is_chosen_in_settings_and_takes_effect_at_once`; `object-store.spec.ts` "the system admin chooses the object store on the Configuration graph" |
| H-21 | done | `s5_gateway.rs`: `the_gateway_itself_refuses_people_and_agents`, `the_orchestrator_serves_only_what_came_through_the_gateway`; `object-store.spec.ts` "the hub is reached only through its gateway" |

#### S6: the customer-side CLI (A4, A4.1, A4.5, A3.3)

| Id | Result | Test |
| --- | --- | --- |
| C-1 | done | `s6_cli.rs`: `the_cli_wraps_any_shell_command_heartbeats_while_it_lives_and_the_lease_ends_after`, `a_shell_function_and_an_alias_from_the_users_profile_start_an_agent` (the hook signal), `ending_the_cli_ends_the_agent_and_its_children` |
| C-2 | done, with a limit (D-138, D-150: the surface is not small; for the owner) | `s6_cli.rs`: `one_contract_suite_passes_on_the_local_endpoint_and_on_the_gateways_mcp` (the eight workflow tools) |
| C-3 | done | `kodehub-cli/src/files.rs`: `checkout_writes_ordinary_files_with_manifest_tag_and_inode`, `an_edited_file_is_the_only_one_submitted`, `a_rename_without_the_command_is_matched_by_inode`, `a_delete_and_recreate_is_matched_by_content_similarity`; `s6_cli.rs`: `checkout_and_submit_through_the_cli_round_trip_rename_and_new_file` |
| C-5 | done | `s6_workflow.rs`: `profiles_are_served_signed_through_the_api_and_the_mcp_service`; `s6_cli.rs`: `the_cli_fetches_verifies_and_pins_profiles`; `kodehub-cli/src/profile.rs`: `a_shipped_profile_passes_and_a_tampered_or_wrong_one_is_refused`, `a_pin_accepts_that_version_only` |
| C-6 | done | `kodehub-cli/src/files.rs`: `new_file_and_move_file_keep_the_manifest`; `s6_cli.rs`: `a_shell_function_and_an_alias_from_the_users_profile_start_an_agent` (the intro names `kodehub new-file`) |
| C-7 | done | `kodehub-cli/src/files.rs`: `an_unknown_file_stops_the_submission_with_a_question_naming_it`, `a_deleted_file_is_asked_about_not_taken_as_a_deleted_node`; `s6_workflow.rs`: `submit_all_at_once_or_one_file_at_a_time_and_code_needs_unit_tests` |
| C-8 | done | `s6_workflow.rs`: `a_round_trip_with_no_edits_leaves_the_graph_exactly_the_same`; `s6_cli.rs`: `checkout_and_submit_through_the_cli_round_trip_rename_and_new_file` |
| C-22 | done | `s6_cli.rs`: `one_configuration_and_the_same_commands_against_two_hubs`; `kodehub-cli/src/config.rs`: `the_file_is_private_and_round_trips` |
| C-24 | done, with a limit (D-138, D-147: the hub's own agents are not wrapped sessions, and who does a role's work is chosen on the agent type node; D-140: no live session run) | `s6_cli.rs`: `the_cli_wraps_any_shell_command_heartbeats_while_it_lives_and_the_lease_ends_after`, `a_shell_function_and_an_alias_from_the_users_profile_start_an_agent`; `kodehub-cli/src/agent.rs`: `the_harness_is_told_where_the_endpoint_is`, `a_shell_function_that_runs_claude_is_recognised`, `the_command_string_goes_through_the_interactive_shell_unchanged` |
| C-25 | done | `kodehub-cli/src/config.rs`: `inside_a_cluster_the_internal_address_and_service_identity_are_used`, `outside_a_cluster_the_configuration_is_used`; `s6_workflow.rs`: `a_cli_inside_the_cluster_signs_in_with_its_service_identity`; the cluster smoke test (`scripts/k8s.sh`, `in_cluster_cli`: the real CLI in a pod, the cluster's own TokenReview) |
| C-26, C-27, C-28 | done | `s6_workflow.rs`: `a_direct_session_plans_and_defines_but_only_a_wrapped_one_claims_and_locks`, `the_gateway_is_what_refuses_claim_and_lock` |
| C-29 | done | `s6_cli.rs`: `one_contract_suite_passes_on_the_local_endpoint_and_on_the_gateways_mcp`, `the_drift_check_fails_when_either_tool_list_differs`; `scripts/check-mcp-drift.sh` in `make check` |
| H-5, H-6, H-7 | done | `s6_workflow.rs`: `next_work_is_by_priority_and_an_item_needs_a_target_and_acceptance_tests` (H-6's one exception, a person's first request, is D-098); `gaps_pass2_api.rs`: `a_work_items_target_is_of_a_known_type` (D-148: the target's type is checked, its existence is not) |
| H-8, H-10, H-22 | done (D-144: an ended lease is written down; D-147: shown in the UI) | `gaps_pass2_api.rs`: `records_follow_a_lease_that_has_ended`; `s3_ui.spec.ts` "H-8 H-10 H-11 the Work tab shows the agents connected through the CLI, their locks and negotiations; a lock is drawn on its node"; `s6_workflow.rs`: `locks_are_visible_exclusive_leases_that_end_when_the_heartbeat_stops`, `intent_reports_who_else_declared_or_locked_the_nodes`; `gaps_api.rs`: `a_lock_refuses_another_sessions_change_through_the_api`; `s7_guardrails.rs`: `a_lock_binds_the_hubs_own_agents_and_people` |
| H-9 | done | `s6_workflow.rs`: `checkout_sends_only_the_files_that_differ`; `kodehub-core/src/nodefile.rs`: `the_root_changes_when_any_file_changes` |
| H-14, H-15 | done | `s6_workflow.rs`: `submit_all_at_once_or_one_file_at_a_time_and_code_needs_unit_tests`; `kodehub-cli/src/files.rs`: `one_file_at_a_time` |

#### S7: the worker, backup and restore, platforms

| Id | Result | Test |
| --- | --- | --- |
| C-23, O-4, O-6 | done | `s7_worker.rs`: `a_worker_with_no_database_or_storage_credential_builds_and_tests_through_the_api`, `the_installations_own_worker_token_opens_the_worker_routes_and_nothing_else`; `kodehub-worker/src/serve.rs`: `a_worker_names_every_database_and_storage_credential_as_forbidden`; the cluster smoke test, where `core-worker` does the test run |
| O-7 | done, with a limit (Linux only in Kind, below) | `s7_worker.rs`: `results_carry_their_platform_and_worker_and_a_release_needs_each_target`; `s7_ops.spec.ts` "O-7 O-8 workers, platforms and the required worker are set and explained on the External agents node" |
| O-8 | done | the two tests of O-7 |
| H-4, H-19, H-20 | done | `s7_guardrails.rs`: `a_rollback_flags_and_retests_dependants_or_reverts_them`; `s7_hub_api.rs`: `a_person_rolls_an_agent_back_and_guardrails_refuse_at_the_gate`; `s7_ops.spec.ts` "H-19 H-20 accepted work is rolled back from its card, and the rollback is a stop on the time slider" |
| H-11, H-12, H-13 | done, with a limit (D-140: not started by itself for a change from Git) | `s7_guardrails.rs`: `a_blocked_agent_negotiates_and_after_two_rounds_priority_decides`; `s7_hub_api.rs`: `a_blocked_agent_negotiates_through_the_api`; `kodehub-core/src/decision.rs`: `the_five_outcomes_are_the_ones_the_spec_lists`; `kodehub-store/src/negotiation.rs`: `the_default_is_the_higher_priority_first_and_the_holder_on_a_tie` |
| H-23 | done | `s7_guardrails.rs`: `quota_rate_limit_and_the_circuit_breaker`; `s7_hub_api.rs`: `a_person_rolls_an_agent_back_and_guardrails_refuse_at_the_gate`; `s7_ops.spec.ts` "H-23 H-13 the guardrail settings are on the project node, with the limits the server enforces" |
| H-24, H-25 | done | `s7_guardrails.rs`: `every_fast_decision_goes_through_the_one_decision_model`; `kodehub-core/src/decision.rs`: `the_rules_backend_answers_each_use_with_its_kind_of_decision`, `a_backend_is_held_to_the_bounds_of_the_question` |
| H-30 | done | `s7_backup.rs`: `a_full_dump_restored_into_an_empty_hub_gives_the_same_graph_and_objects`, `a_hub_with_content_or_another_user_is_not_empty`, `a_damaged_or_unfinished_dump_is_refused_and_changes_nothing`; `s7_hub_api.rs`: `the_cli_backs_up_a_hub_and_restores_it_into_an_empty_one`, `the_backup_schedule_drives_the_whole_hub_backup`; `s7_ops.spec.ts` "H-30 the Backups node says where whole-hub backups go, and backs the hub up" |

#### S8: Git sync in both directions (A4.2 to A4.4)

All Rust tests in this table are in `s8_git_sync.rs` unless a file is named.

| Id | Result | Test |
| --- | --- | --- |
| C-4, C-19 | done | `the_hub_never_runs_git`, `kodehub_sync_and_import_are_commands_of_the_cli`, `the_sync_runs_under_the_cli_s_token_and_stays_inside_its_project`; `git_sync.spec.ts` "C-19, C-20 what the CLI pushed and what came back from Git show on the Git sync node" |
| C-9 | done | `granularity_is_one_layered_setting_with_six_levels_and_a_fifteen_minute_timer`, `major_and_minor_granularity_let_through_only_their_releases`; `kodehub-core/src/gitsync.rs`: `six_levels_and_no_per_change_level` |
| C-10 | done | `a_complete_release_is_pushed_as_one_tagged_commit_in_the_fixed_layout`, `a_finished_context_syncs_while_an_unfinished_one_waits`, `a_context_or_container_waits_for_a_use_case_that_has_not_passed` |
| C-11 | done | `the_timer_commits_what_changed_since_the_last_run_with_an_overlap`; `kodehub-core/src/gitsync.rs`: `the_timer_moves_in_fifteen_minute_steps` |
| C-12 | done | `git_sync.spec.ts` "C-9, C-11, C-12 one granularity setting, six levels, and a warning on the timer"; `kodehub-core/src/gitsync.rs`: `six_levels_and_no_per_change_level` |
| C-13, C-14, C-15 | done | `a_complete_release_is_pushed_as_one_tagged_commit_in_the_fixed_layout` (one commit, the tag, `README.md`, `docs/<label>.md`, and `src/<context>/<container>/<component>/` with a README at each level) |
| C-16 | done | `a_complete_release_is_pushed_as_one_tagged_commit_in_the_fixed_layout`; `kodehub-core/src/gitsync.rs`: `a_child_directive_becomes_a_plain_link_and_comes_back`, `links_are_relative_to_the_file` |
| C-17, C-18 | done | `a_complete_release_is_pushed_as_one_tagged_commit_in_the_fixed_layout` (no symlink, one path per node, the manifest), `the_nine_ten_eleven_noon_example` (a rename keeps its node; a generated copy and a symlink are refused); `kodehub-core/src/gitsync.rs`: `a_generated_readme_is_marked` |
| C-20 | done, with a limit (D-140: the A3.4 negotiation is not started by itself) | `the_nine_ten_eleven_noon_example`; `gaps_api.rs`: `a_change_from_git_is_decided_and_carried_to_coding_work` |
| C-21 | done | `two_hundred_files_two_changed_make_an_item_of_two` |

#### S9: the hosted service layer (A5, A6)

| Id | Result | Test |
| --- | --- | --- |
| O-1, O-9 | done | `s9_forward.rs`: `one_core_serves_several_people_and_agents_under_their_roles_and_audits_each_action` |
| O-2, O-12 | done | `s9_orchestration_agent.rs`: `its_credential_reads_operational_metadata_and_is_refused_everything_else`, `pause_all_work_stops_new_claims_and_clearing_it_resumes`, `each_of_the_six_actions_is_carried_out_and_logged`; `kodehub-server/src/ops.rs`: `the_rules_use_only_the_six_actions`; `kodehub-store/src/ops.rs`: `exactly_the_six_actions_of_o12`; `s9_hosted.spec.ts` "pause all work stops new claims, clearing it resumes; a release is downloaded" |
| O-3 | done | `packaging_check.rs`: `this_repositorys_hub_links_no_model_client`, `a_hub_crate_that_links_a_model_client_fails_the_check`, `a_model_endpoint_in_hub_source_and_a_core_crate_marked_llm_fail_the_check` |
| O-5 | done | `s9_forward.rs`: `a_forwarding_gateway_answers_as_the_cores_own_gateway_does`, `locks_and_claims_are_granted_by_the_core_alone`, `a_write_the_core_did_not_confirm_is_an_error_and_nothing_is_stored`; the Local form in `s5_gateway.rs`: `api_mcp_and_events_work_through_the_gateway`; `make test-forward` |
| F-1 | done | `s9_modules.rs`: `modules_and_bundles_switch_what_kodehub_runs_and_anything_else_is_refused`, `serve_keeps_the_hub_in_step_with_the_hosted_modules_settings`; `kodehub-hosted-ops/src/lib.rs`: `the_menu_is_the_whole_menu`, `the_standard_bundles` |
| F-2 | done, with a limit (D-138: the hub's own agents hold no session and take no locks) | `s9_hosted_agent.rs`: `one_program_run_with_a_role_takes_its_task_and_answers_through_the_api`, `its_token_reaches_no_more_than_a_customers_agent_and_no_database_or_storage`; `s7_guardrails.rs`: `a_lock_binds_the_hubs_own_agents_and_people` |
| F-3 | done | `s9_hosted_agent.rs`: `the_model_is_chosen_per_role`; `kodehub-runner/src/jobs.rs`: `an_agent_job_gets_the_compute_it_was_given`; `kodehub-store/src/settings.rs`: `compute_levels`; `s3_ui.spec.ts` "F-3 the compute level of an agent type is chosen on its node" |
| F-5 | done | `s9_modules.rs`: `usage_is_metered_per_module_and_the_budget_cap_stops_new_claims` |
| F-6, F-7 | done | `s9_delivery.rs`: `a_release_is_downloaded_and_deployed_to_a_customer_target_only_with_their_credential`; `s9_hosted.spec.ts` "pause all work stops new claims, clearing it resumes; a release is downloaded"; for F-6 (the interface alone) `s10_system.spec.ts` "a new person signs up and follows a project from nothing to a frozen release and a hotfix" |
| F-8 | done | `s8_agents.rs`: `kickoff_chain_tests_first_escalation_blockers_budget`; `s11_sysadmin_budget.rs`: `cluster_care_is_rules_and_budget_thins_the_cadence`; `s8_agent_containers.rs`: `agent_tasks_run_in_their_own_container` |

### Deferred or not built, with reason

| Id | Reason |
| --- | --- |
| H-26 | A measurement of an external decision model (Jev). Only the rules backend is built; there is nothing to measure. |
| H-27 | The spec: "after the first working release". |
| O-10 | The spec: "to be built after version one" (D-073, D-128). |
| O-11 | A stated limit, nothing to build; kept in the docs. |
| F-4 | Pricing is open (A12 question 2). Metering is built in S9; prices are not (D-128). |
| F-9 | The spec: "future, not now". |
| A9 licensing limit, A12 questions 2 – 5 | Open in the spec. |
| B3 second head | The spec: "do not build it now". |
| C6.9: the Requirements tab | Kept: it lists every requirement of the project, and the spec names the tabs it removes without naming this one. A judgement for the owner (D-149). |
| A10.2: a UI for `users.email`, `remote_agents.profile` and `secrets.expires_at` | Set through the API only (D-145). |
| Windows and macOS test clusters (part of O-7) | Kind runs Linux only; results for other platforms are reported from outside, as the spec states. |
| N-13, N-2 / A10.2: property names, types and enumerations | The stored ontology differs from the A10.2 tables in about 31 property names, carried as `spec_name` (D-083), and in the 24 recorded entries of `TYPE_DIFFERENCES` in `kodehub-core/src/ontology.rs` (types and enumerations, among them the open-text `state` properties, whose values N-2 therefore does not check). The state vocabularies are written from many places and the full lists are not known; making them enumerations from a partial list would have the hub refuse its own writes. The test `every_a10_2_node_edge_and_property_is_defined` fails on any difference that is not recorded. The choice (adopt A10.2 with a migration, or amend A10.2) is the owner's (D-133). |
| N-2: every disallowed edge pair refused by ArangoDB alone | ArangoDB's named graph refuses an edge that leaves the graph, not every disallowed pair inside it. The API and the store refuse them all; a direct database write of such a pair is not refused (D-084). |
| F-2, C-24: the hub's own agents through the CLI wrapper, with their own locks | The engine in `core-orchestrator` claims for them and hands a prepared task to `hosted-agent`; they hold no agent session and take no locks. Locks bind them (their proposal on a node another session has locked is refused), which is the rule; the mechanism would be a rewrite of the engine and is not done in this build (D-138). Who does a role's work can now be chosen on the agent type node (D-147); the default and the engine are unchanged. |
| C-2: a small tool surface on the CLI's local MCP endpoint | The local endpoint serves the whole catalogue (62 tools), because C-29 requires the same tools on both endpoints and the drift check enforces it. `intro` names the eight workflow tools. One list was chosen over two (D-138). Raised again by the second review and left for the owner (D-150). |
| P-3, P-6: the hosted layer deployed in `make check` | In `make check` the hosted files are only applied with `--dry-run=server`: `hosted-ops` switches the whole hub as an administrator, which a test must not do to the hub in use. They are applied for real, on a running core, in the throwaway cluster of `make fresh-up`, which is not part of `make check` (D-139). |
| DOC-10, DOC-11: document images in the Git export | An image is kept in object storage and shown in the web application; the Git push does not export it, so a pushed README keeps its `object:` reference and shows no picture on GitHub. Not built in this step (D-137). |
| N-16: removing a hub | There is no API to remove a hub; hubs are created, changed and their members moved. Not built (D-135). |
| N-5: a UI for a remote agent's `rate_limit` and for an org's colour | Both are set through the CLI (`kodehub inherited`) and MCP (`set_account_inherited`) only; the web application has no control for them. The `language` of a container is likewise set only there. Not built (D-135). |
| A3.4 (H-11 to H-13) for a change from Git (C-20) | A `git_change` item is decided by one agent or one person (apply, adapt or reject); the negotiation is not started by itself. A second opinion is asked for with the ordinary negotiation tools (D-140). |
| C-24: a live `clauded 2` session | Done in step S12: real `clauded 2` sessions wrapped by the CLI claimed, locked, checked out and submitted a change, and reviewed it, against the KodeHub project; the change was accepted into its release (`docs/12-uat-kodehub-in-kodehub.md`, section 6). `make live-agent-test` itself was not run. |
| Building and testing code imported from a workspace | The hub renders one flat crate; this repository cannot be built from its graph (D-153, D-166). Its tests are run in the repository and reported by the project's worker, and with those results a change passes the acceptance gate (D-162). The render is queued in the KodeHub project. |
| `kodehub-worker` and a change that is still a proposal | Where the hub does not run a project's tests, a change's results reach it through `POST /api/test-results` with `work_item`; `kodehub-worker` takes `test_run` items of the release and is not asked to test a proposal (D-162). |
| C-1, H-10: ending the agent when the CLI is killed with `kill -9` | The signal cannot be caught. The lease then expires at the hub after three missed heartbeats, and the agent process is not ended. A limit of the operating system (D-140). |
| C-25: the TokenReview of a real cluster in a Rust test | The Rust test uses a stand-in TokenReview server; the real one is exercised by the cluster smoke test in `make check` (`in_cluster_cli`) (D-104, closed for the cluster by D-140). |
| H-6: acceptance tests on a person's first request | When a node has no tests and no requirements yet, a signed-in person's request for it is queued with an empty list of acceptance tests; the same request from an agent or a token is refused. Items the hub creates itself (kickoff, retries, rework, flags) are not checked (D-098). |
| C-4, C-19: GitHub itself | The sync is tested against local bare repositories with no network, not against GitHub (D-120). |
| S10 criterion 1: `make up` after deleting the cluster in use | Shown in a second cluster (`make fresh-up`); the cluster in use holds the owner's account and projects and was not deleted (D-130). |
| N-2: schema level `strict` in ArangoDB | The level stays `moderate` so documents of earlier builds stay readable; the one-time repair brings them into line, and raising the level is left to the owner (D-085, D-134). |
| C1.5: three settings in the registry that no code reads | `lease_secs`, `test_levels_up` and `agent_model` are listed as not shown and are not wired (D-087). |
