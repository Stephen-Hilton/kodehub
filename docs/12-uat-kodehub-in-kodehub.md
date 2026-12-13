# 12 — UAT: Kodehub in Kodehub

_Plan step S12, run on 2026-12-12 against the Local stack in the Kind cluster `kodehub`
(`make up`; hub at http://127.0.0.1:17878). This is the state after the step's fix round: an
independent verifier rejected the first pass, and what it found is fixed here (section 9, the
rows marked "fix round"). Nothing is committed by the step; a verifier checks the live hub,
reruns `make check` and commits._

The acceptance test: create a project named **KodeHub** in the deployed hub, through the
product's own paths only (API, CLI, web application; no database writes), whose graph is this
repository; round-trip it through the CLI; let a real agent do one piece of work in it; drive
it in the web application; back the hub up and restore it; and leave it intact after
`make check`.

## 1. Result in short

| Part | Result |
| --- | --- |
| Project KodeHub (`kodehub_2`) in the live hub | Done. 12,072 nodes and 30,656 edges, no orphan code, the ontology's invariants hold. |
| Import through `kodehub import` | Done. 3,118 units: 2,578 Rust and Python items decomposed, 144 files in other languages whole, 396 tests. 4 contexts, 14 containers, 156 components. |
| Philosophy, requirements, use cases, decisions, later work, documents | Done: see section 3. All 166 decisions of `docs/decisions.md` are in the project. |
| First release | `0.1.0`, open, root hash `6290d70c342318d9ebd9aeaaf4ba0fb970b0c4b90d877f88e11fc21dc9cd1873`, with its release document. |
| **One code change accepted into the release** | Done, end to end (section 6): a live `clauded 2` coding agent handed the change in through the CLI; the hub queued its review for the project's own review agent; a second live `clauded 2` session claimed that review and passed it; the project's worker reported the test of the change; the hub accepted the change into release 0.1.0, all or nothing. |
| Repository and release | The same: 3,119 units and 397 tests in both (`kodehub import . --dry-run` against the project's counts). |
| C-8 round trip | Done. 3,119 files checked out, submitted with no edit: 0 changed, counts and root hash identical. |
| A harness that is not Claude | Done (first pass, section 5). |
| Web application (Playwright) | 4 tests passed, 14 screenshots in `docs/img/uat/`, retaken after the header and the overlays have settled. |
| Backup and restore (H-30) | Done. Backup in `.kode/backups/uat-2026-12-12-fix-round` (959 MB); restored into an empty hub; the project is identical. |
| `make check` after everything | Green ("make check: all green", exit 0, 15:07 to 16:45). KodeHub's counts and root hash are byte-identical before and after it. |

What does not work yet is in section 10. The most important: the hub still cannot build or
test this repository from its graph (D-153, D-166). Its tests are run with cargo in the
repository and reported to the hub by the project's worker; with those results a change now
passes the acceptance gate.

## 2. How the project was made

Everything is repeatable with the scripts in `scripts/uat/` (they call the API and the CLI,
nothing else):

```sh
make up                                   # the hub, http://127.0.0.1:17878
cargo build -p kodehub-cli                # target/debug/kodehub
scripts/uat/create-kodehub.sh             # account, project, import, content, agent users
```

`create-kodehub.sh` does, in order:

1. Registers the account `uat` (once; its generated password is kept in
   `.kode/uat/credentials`, mode 600, outside Git) and signs in.
2. `POST /api/projects {"name": "KodeHub"}`.
3. `PUT /api/scopes/project:<id>/settings/hub_runs` to
   `{testing: false, build_release: false, agent_roles: []}` (D-158), and `test_cadence` to
   `{code: on_landing, component_hours: off, container_hours: off, context_hours: off,
   project_hours: 24}` (D-163: no timer for a level nobody here would run). Shares the
   project with the owner's account (`stephen`) as admin.
4. `kodehub import . --dry-run` (what the import would send), `scripts/uat/mapping.py` (the C4
   mapping, from the real architecture), `kodehub import . --user uat --mapping <file>`
   (D-151). The hub places every unit in one request; no agent is asked.
5. `scripts/uat/populate.py`: philosophy, requirements, use cases, decisions, later work,
   documents (section 3). The two figures of `README.md` are rendered from SVG to PNG first
   (`app/uat/svg-to-png.mjs`), because a document's pictures are PNG, JPEG, GIF or WebP.
6. Three agent users with a token each, for this project only: `uat-agent` (the identity
   coding agents work under; CLI home `.kode/uat/agent-cli`), `uat-review` (the project's
   own review agent; CLI home `.kode/uat/review-cli`) and `uat-ci`, flagged worker, which
   reports test results from outside (O-7).
7. Prints the counts (`scripts/uat/counts.py`).

**Which project is in the hub.** The first pass made the project at 06:32. In the fix round
the product changed (new code and ten new Rust tests), and a repository already imported
cannot be imported again (409, D-050). So the project was deleted through
`DELETE /api/projects/kodehub_2` and made again with the script above from the final code,
at 15:03; the hub gave it the same id. Before that, the first pass's open proposal
(`wi-5e97ed31552f`) was rejected through `POST …/proposal/reject` with the reason recorded
(its test had been registered under its short name, defect 15 below, and its edit was
already in the repository the project was about to be made from). The project was imported
from the repository as it is, less the two-line change the live agent then made in it
(section 6), so that the change is a real change to the graph and the graph ends equal to
the repository. `.kode/uat/create.log` is the script's output. Sections 4, 6, 7, 8 and 12
were all run again on this project; section 5 was not (it does not depend on the project's
content).

### The C4 structure

`scripts/uat/mapping.py` maps files to components by crate and module, containers by what is
deployed (`deploy/README.md`, build spec A1.1 and A7):

| Context | Containers (components) |
| --- | --- |
| Core hub | core-gateway (1), core-orchestrator (84), core-storage (7), core-web (7), core-scheduler (2), kodehub-core (17) |
| Customer side | kodehub-cli (9), core-worker (15), kodehub-desktop (1) |
| Hosted service | hosted-agent (4), hosted-ops (2) |
| Delivery | deploy (4), checks (2), examples (1) |

A Rust item is one code node named `package::module::Item`; a file in another language
(TypeScript, shell, YAML, TOML, JSON, CSS, HTML, Dockerfile, Makefile) is one code node of kind
`module` (D-152). Calls and `depends_on` are inferred from the names a body uses. A test hangs
by `tested_with` from the code it calls, or from the component it exercises.

## 3. What is in the project

From `scripts/uat/counts.py kodehub_2` on the live hub after everything in this document
(`.kode/uat/counts-live.json`):

**Nodes: 12,072**

| Type | Count | | Type | Count |
| --- | ---: | --- | --- | ---: |
| import_staging | 3,118 | | work_items | 16 |
| code_versions | 2,723 | | containers | 14 |
| code | 2,722 | | use_cases | 10 |
| requirement_versions | 527 | | agents | 9 |
| requirements | 527 | | deployers | 5 |
| test_logs | 400 | | environments | 5 |
| test_versions | 397 | | container_images | 4 |
| tests | 397 | | contexts | 4 |
| component_versions | 312 | | schedules | 2 |
| container_versions | 185 | | deploy_targets | 1 |
| doc_versions | 180 | | philosophy | 1 |
| context_versions | 179 | | projects | 1 |
| docs | 176 | | releases | 1 |
| components | 156 | |  |  |

**Edges: 30,656**

| Type | Count | | Type | Count |
| --- | ---: | --- | --- | ---: |
| contains | 11,464 | | documents | 176 |
| calls | 7,191 | | relates_to | 37 |
| has_version | 4,503 | | exercises | 19 |
| depends_on | 3,321 | | has_work_item | 16 |
| member_of | 1,003 | | has_deployer | 10 |
| tested_with | 984 | | runs | 5 |
| owns | 735 | | intends_changes | 2 |
| applies_to | 609 | | targets | 2 |
| logs_to | 400 | | has_release | 1 |
| summarizes | 178 | |  |  |

**Code by language and kind:** Rust 2,217 functions, 282 classes (structs), 48 enums, 4 traits; Python 27 functions and 1 module; whole files: TypeScript 74, YAML 21, TOML 14, shell 12, JSON 11, Dockerfile 7, Makefile 1, JavaScript 1, HTML 1, CSS 1. **Tests:** 397, all Rust.

`GET /api/orphans` answers `[]`; `GET /api/invariants` answers `{"ok": true, "problems": []}`.

**What people decide** (`scripts/uat/populate.py`):

- **Philosophy:** `docs/00-vision.md` from its core principle on, then the hard rules, the
  credential rules and the product shape from `CLAUDE.md`.
- **Requirements (527):** 124 from the build spec and 66 from the v0.1 spec, each carrying
  its id (`A3.4`, `C-8`, `H-30`, `§13.1`, …); the 9 hard rules and 6 credential rules of
  `CLAUDE.md` (`hr-1` …, `cr-1` …); 166 decisions (`GET /api/decisions` lists them): every
  `## D-` heading of `docs/decisions.md`, D-167 included. (The first pass had 158 for 160
  headings: D-161 was written after the project was made, and the file has two decisions
  numbered D-065, of which the second was dropped as a repeat of the first. It is now kept
  under the key `d-065-2`. The numbers D-026 and D-032 were never used, so the highest
  number, 167, is not the count.) And 156 that the import itself makes, one per component
  ("Preserve imported behaviour: <component>").
- **Use cases (10)**, with 37 `relates_to` edges to their requirements.
- **Later work (8 queued work items, priority 10, `task.release: "after 0.1"`):** O-10 (the
  outage reservoir), H-27, N-16 (remove a hub), DOC-10, C-2, F-4, build and test Kodehub's
  own code from the graph (D-153), and what a checked-out file does not carry (section 10).
  The two items the first pass queued for D-159 and D-160 are gone: both are built now. One
  release stream has one open release (D-142), so there is no future release node to attach
  them to.
- **Documents (176):** the project document is `README.md` with its two figures; every
  context, container and component has a node document (what it is, what is inside).
- **Release:** `0.1.0`, open and current, root hash `6290d70c342318d9ebd9aeaaf4ba0fb970b0c4b90d877f88e11fc21dc9cd1873`, with a release document.

**Test results.** The hub does not test this project (it cannot, D-153). The whole Rust suite
ran in the green `make check` of section 12, on the final code (`.kode/uat/tests/make-check.log`), and
`scripts/uat/report-tests.py kodehub_2 .kode/uat/tests/make-check.log` reported each result
to `POST /api/test-results` with the token of the worker `uat-ci`: 397 test nodes in the
project, 397 matched by name, 397 recorded as formal passes from `macos`, 0 refused, 0
without a node, 0 not run. The header of the web application then reads "328/361
passing" and "33 at risk" (361 is the requirements without the 166 decisions). With the 3 results reported for the change in section 6 the
project holds 400 test logs.

## 4. C-8 round trip

```sh
KODEHUB_HOME=$PWD/.kode/uat/agent-cli target/debug/kodehub agent start --name round-trip \
  --dir $PWD/.kode/uat/round-trip -- $PWD/scripts/uat/round-trip.sh <work item> \
  contexts/kodehub_2.core-hub contexts/kodehub_2.customer-side \
  contexts/kodehub_2.delivery contexts/kodehub_2.hosted-service
```

`round-trip.sh` runs inside the wrapper: intro, claim, lock the four contexts, `kodehub
checkout`, `kodehub submit --work-item <key> --partial` with no edit. Run on the project as
it is now, after the accepted change (`.kode/uat/round-trip.log`):

- 3,119 files written under `.kode/uat/round-trip/src` and `…/tests`; 21 of them carry `~2`
  in the name (two nodes of one component whose names differ only in case, D-155).
- `submit: accepted true, changed 0, flagged 0, questions 0`.
- `counts.py --json` before and after (`.kode/uat/counts-before-round-trip.json`,
  `…-after-…`) are byte-identical: every node count and edge count by type, the release's
  root hash and tree revision, orphans and invariants.

The round-trip work item (`wi-1d196a07f35b`) was then cancelled. Its four locks (taken
without naming a work item, and nothing was handed in) ended with the session's lease, about
two minutes after the command ended (D-164).

## 5. A harness that is not Claude

Run in the first pass, against the project as it was then; not repeated.

```sh
KODEHUB_HOME=$PWD/.kode/uat/agent-cli target/debug/kodehub agent start --name plain-shell \
  --dir $PWD/.kode/uat/harmless/work -- \
  'kodehub tool intro "{}" > ../intro.json && kodehub tool next_work "{}" > ../next.json && sleep 70'
```

The command is plain shell. It found `kodehub` on its PATH (the wrapper puts itself there,
D-156), read the intro and saw the next work item. `GET /api/agent-sessions` showed session
`as-03c9965ccdf5`, name `plain-shell`, 3 heartbeats 30 s apart. It claimed nothing and
changed nothing.

## 6. A change by live agents, accepted into the release

Two real agents, each the owner's own shell command, headless, each wrapped by the CLI
(`.kode/uat/live-change/run.sh coder|reviewer`):

```sh
KODEHUB_HOME=$PWD/.kode/uat/agent-cli target/debug/kodehub agent start --name live-coder \
  --dir $PWD/.kode/uat/live-change/coder-work -- \
  "clauded 2 -p '<prompt>' --mcp-config \"\$KODEHUB_MCP_CONFIG\""
```

and the same with `.kode/uat/review-cli`, `--name live-reviewer` and the reviewer's prompt.
The wrapper runs the command through the interactive shell, so the `clauded` function of the
owner's profile is found. No token was read, set or printed by the UAT. The two sessions are
two agent users (`uat-agent`, `uat-review`) with their own working directories and their own
context; the reviewer was told nothing about the change.

**The work item** (`wi-2f1f982e4f8c`, priority 90, queued through `POST /api/work-items`):
`kodehub_core::model::Kind::is_type` had no test. Add one comment saying why a module is not
a type, and one unit test `only_classes_traits_and_enums_are_types`. The hub gave the item 6
acceptance tests by default (the requirements of the component, its container and its
context; the first pass's item had 180, D-165). The prompts
(`.kode/uat/live-change/coder-prompt.txt`, `reviewer-prompt.txt`) say only: read the intro,
take the next work of your type, claim it, follow its instructions, report.

What happened, from the hub (`proposal-final.json`, `hub-observations.jsonl`, polled every
10 s) and the agents' own reports (`coder.out`, `reviewer.out`); times are UTC:

| Time | Who | What |
| --- | --- | --- |
| 23:03:20 | CLI | `kodehub agent start`: session `as-64ab06d1850b` (`live-coder`), heartbeat seen by the hub |
| 23:03:30 | coding agent | `intro`, `next_work`, `claim`, `declare_intent` (answer `proceed`, no overlap), `lock` on `components/kodehub_2.core-model`; the hub shows the claim and the lock |
| 23:03:38 | coding agent | `kodehub checkout`; one comment line added in `kodehub_core__model__Kind__is_type.rs`; `kodehub new-file tests/…/kodehub_core__model__tests__only_classes_traits_and_enums_are_types.rs --component core-model --tests-for code/kodehub_2.kodehub_core-model-Kind-is_type`; `kodehub submit`: accepted, 2 changed, no questions, state `reviewing` |
| 23:03:38 | hub | Work item `in_review`; **the lock is gone** (released at the hand-in, D-164); the new test is named `kodehub_core::model::tests::only_classes_traits_and_enums_are_types`, as an import would name it (D-165); activity: "This installation does not run the review role for this project: review queued for the project's own review agent (work item wi-0242aedfd3be)" |
| 23:03:43 | CLI | Session `as-45e9e4f593e9` (`live-reviewer`) |
| 23:04:04 | review agent | `next_work` with `agent_type: review`, `claim` of `wi-0242aedfd3be`, `get_proposal`, two `get_symbol` reads, `submit_review`: 2 findings (one `info`, one `minor`); answer `passes: true`, source `project_reviewer` |
| 23:04:04 | hub | "Blind review by the project's own review agent (uat-review): 2 finding(s), 0 need rework"; proposal `testing`; "This installation does not run this project's tests: waiting for the project's own worker to report 1 of 1 affected test(s) for this change (POST /api/test-results with work_item)" |
| 23:05:09 | the project's worker | The repository holds the same two-line edit (`crates/kodehub-core/src/model.rs`; compared with the files the agent handed in: the same). `cargo test -p kodehub-core --lib model`: 3 passed. `scripts/uat/report-tests.py kodehub_2 --work-item wi-2f1f982e4f8c <log>` with the token of `uat-ci`: 3 recorded as formal results for the proposed versions, 0 refused |
| 23:05:09 | hub | "1 of 1 affected test(s) pass (formal results reported by the project's worker)"; proposal `ready` |
| 23:05:09 | hub | **`accepted`: "every candidate accepted into the release in one transaction"**; work item `done`; release 0.1.0 has a new root hash and tree revision 176 |

Each agent ran about 25 seconds, so the hub counted one heartbeat for each (the first pass's
agent ran three minutes and the hub counted six).

After it: `GET /api/workflow/locks` is empty; the code node has two versions and the release
holds the new one; the test node exists with one version; no run "on landing" was queued for
versions the worker had just tested (D-163). Three `documentation` items and one
`test_author` item were queued by the acceptance for the project's own agents (the hub runs
no agent roles for KodeHub); nobody has taken them yet.

The same flow was run three times before on the project's earlier instances in this fix
round (12:25, 12:48 and 13:24 local; evidence in `.kode/uat/live-change-rehearsal`,
`live-change-rehearsal-2` and `live-change-prev`), with the same result each time: accepted.
The project was made again after each, because a fix to the product or to a test had
changed the repository since (section 2). Those runs found two more defects: a run "on
landing" queued for versions the worker had just tested (part of defect 14) and defect 17.

**The first pass's run** (section 6 of the first version of this document): one `clauded 2`
agent, 08:02 to 08:05, six heartbeats, claimed `wi-5e97ed31552f`, locked, checked out, edited,
submitted, ran and reported five tests. Its proposal then stopped at `reviewing` with "blind
review round 1: failed" and "no Claude subscription token is configured": the hub had started
its own review agent (D-159). That is what the fix round changed (D-162). Evidence:
`.kode/uat/live-agent/`.

## 7. The web application

`app/uat/kodehub.spec.ts` drives the live project with Playwright (it reads, and writes
nothing):

```sh
cd app && KODEHUB_URL=http://127.0.0.1:17878 KODEHUB_SESSION_FILE=../.kode/uat/session \
  KODEHUB_PROJECT=kodehub_2 npx playwright test -c uat/playwright.config.ts
```

4 passed (30.7 s), last run at 16:46 local, after the whole suite had been reported:

1. The project page shows the project document and the release.
2. The Design graph goes from contexts and containers down to components and code.
3. A node's document and its requirements open on the Design graph.
4. The Configuration graph shows agents, schedules, backups and releases.

The verifier found the first pass's screenshots 01 to 03 taken while the header still read
"No philosophy document yet", "0/0 passing", "0 tests" and "0 open proposals", and
screenshot 10 taken while the overlay was fading in. Two changes:

- **The product:** until the map, the requirements and the proposals have each arrived, the
  header shows "Loading the project…" and "…" in place of each figure, and is marked
  `aria-busy` (`data-loaded="false"`). A count that is not known is never shown as 0, and a
  philosophy that is not loaded is never said to be missing. Tests:
  `app/src/components/MissionBanner.test.tsx` and the Playwright test "the banner shows a
  loading state, never zeros, until the project's figures arrive" in `app/e2e/s3_ui.spec.ts`
  (it holds the three reads back and looks at the header meanwhile).
- **The drive:** every screenshot waits for the header to be loaded with a real test count,
  and for every running CSS animation on the page to finish.

| Screenshot | Shows |
| --- | --- |
| ![](img/uat/01-project-page.png) | `01-project-page.png`: the project document (README with its figure) |
| ![](img/uat/02-explore-the-code.png) | `02-explore-the-code.png` |
| ![](img/uat/03-release-document.png) | `03-release-document.png`: releases listed, 0.1.0 and its document |
| ![](img/uat/04-design-containers.png) | `04-design-containers.png`: the four contexts and their containers; a project this size opens folded (D-154) |
| ![](img/uat/05-design-components.png) | `05-design-components.png` |
| ![](img/uat/06-design-container-unfolded.png) | `06-design-container-unfolded.png` |
| ![](img/uat/07-design-code.png) | `07-design-code.png`: a component unfolded to its code |
| ![](img/uat/08-code-node.png) | `08-code-node.png` |
| ![](img/uat/09-node-document.png) | `09-node-document.png`: a node's document overlay |
| ![](img/uat/10-node-requirements.png) | `10-node-requirements.png`: a node's requirements overlay |
| ![](img/uat/11-configuration-graph.png) | `11-configuration-graph.png`: agent types, backups, credentials, Git sync, external agents, releases, the test schedule, environments |
| ![](img/uat/12-configuration-releases.png) | `12-configuration-releases.png` |
| ![](img/uat/13-configuration-release.png) | `13-configuration-release.png`: the release with its root hash |
| ![](img/uat/14-configuration-backups.png) | `14-configuration-backups.png` |

## 8. Backup and restore (H-30)

```sh
export KODEHUB_PASSWORD=...        # the uat account's, from .kode/uat/credentials
KODEHUB_HOME=$PWD/.kode/uat/cli target/debug/kodehub backup \
  --to $PWD/.kode/backups/uat-2026-12-12-fix-round --user uat
```

"backed up … 93 collections, 255446 documents, 7290 objects" (17 s, 959 MB; `db/`,
`objects/`, `manifest.json`). It was taken at 16:47 local, after everything else in this
document, so it holds the project as section 3 counts it. `.kode` is not in Git; the folder
stays on this machine. (`.kode/backups/uat-2026-12-12` is the first pass's backup, of the
project as it was then; it is kept.)

The proof of restore: an empty hub was started on the host (`kodehub-server` on
127.0.0.1:17997 with its own new database `uatrestore_1797122849` and its own empty disk), a
first account was registered in it (a restore needs a system admin), and

```sh
target/debug/kodehub --server http://127.0.0.1:17997 restore \
  --from $PWD/.kode/backups/uat-2026-12-12-fix-round --user restorer
scripts/uat/compare-restore.sh http://127.0.0.1:17878 http://127.0.0.1:17997
```

"restored the backup of 2026-12-13T00:47:07.409Z: 93 collections, 255446 documents, 7290
objects" (24 s), then, signed in to the restored hub as `uat` (the account came with the
backup; `.kode/uat/restore-compare.txt`):

```
nodes: 12072 in 27 types; edges: 30656 in 19 types; release 0.1.0 root 6290d70c342318d9
restored hub and live hub: identical
```

The comparison covers every node and edge count by type, code and tests by language and kind,
the release (label, state, root hash, tree revision), orphans and invariants. The restored
hub also served the two pictures of the project document from its own object store (407,164
and 451,500 bytes, the same as the live hub). The scratch hub was stopped and its database
dropped afterwards; ArangoDB holds `_system` and `kodehub` again.

## 9. Defects found, and what was done

Fixed in the product, each with a test:

| # | Defect | Fix | Test |
| --- | --- | --- | --- |
| 1 | An import had no way to take a mapping from the person importing; it needed an agent and a model | `kodehub import --mapping`, applied by the hub in the same request (D-151) | `s9_git.rs` |
| 2 | Names repeated across the workspace's packages collided; files in other languages stayed in staging and never became nodes; ignored files were read | `package::module::Item` names, kind `module` for whole files, `git ls-files` (D-152) | `s9_git.rs`, `kodehub-cli/src/import.rs` |
| 3 | About 1,700 false call edges from method names such as `map` and `collect` | A stop list and nearest-module resolution (D-152) | `infer.rs` (`a_dot_call_names_only_a_method_and_never_a_standard_one`) |
| 4 | Importing 3,000 units took over ten minutes; `GET /api/map` 142 s; the Design graph drew one row of 3,000 nodes | Batched acceptance, indexed map and health reads, a map that opens folded (D-154). Now: import about 10 s, map 1.1 s | `mapModel.test.ts`, `e2e/import_large.spec.ts` |
| 5 | On macOS a checkout silently lost 21 files whose names differ only in case | `~2` in the file name (D-155) | `s9_git.rs` |
| 6 | A wrapped agent could not find `kodehub` unless it was installed on the PATH | The wrapper puts itself on the agent's PATH (D-156) | `s6_cli.rs` |
| 7 | Nothing could make a second system admin; the owner's account could not back up the hub | `PUT /api/users/{user}/admin` (D-157) | `s2_http_auth.rs` |
| 8 | Tests of imported code cannot build; scheduled runs queued 181 `fix_failure` items of priority 100 within ten minutes | A bundle that never built is not a regression (D-153) | `s7_containers.rs` |
| 9 | `kodehub submit` asked about every file in the working directory it did not know, also files that are not source | An unregistered file in a language that is not decomposed is left alone | `files.rs`, `s6_cli.rs`, `s10_system.rs` |
| 10 | Pausing a schedule lasted only until the cadence was planned again | A person's pause is kept (D-160) | `s6_queue.rs` |
| 11 | The Configuration graph was unreadable with 61 schedules in one row | One node per level above 12 schedules (D-160) | `settingsMeta.test.ts`, `e2e/import_large.spec.ts` |
| 12 | The S3 check left two buckets a run; 93 of them had filled the Docker disk (648 GB) and SeaweedFS refused all writes, which failed `make check` at the smoke test | The check removes its buckets before and after (D-161); the 93 were removed and SeaweedFS restarted once | The check itself: 28 volumes before and after |
| 13 (fix round) | After `kodehub submit` the hub started its own review agent although `hub_runs.agent_roles` was empty, recorded "blind review: failed" for a review that never ran, and no change handed in through the CLI could be accepted in a project the hub does not test | The engine asks `hub_runs` at each step: the review is a queued `review` work item for the project's own agent, answered with `POST /api/work-items/{key}/proposal/reviews`; rework goes back to the project's coding agent with the change checked out; with `hub_runs.testing` off the gate takes the formal results the project's worker reports for the proposed versions (`POST /api/test-results` with `work_item`); an agent that could not start is "not run" (D-162) | `kodehub-server/tests/s12_handoff.rs` (7 tests), and section 6 |
| 14 (fix round) | With `hub_runs.testing` off the hub planned 63 schedules; the daily project run queued one `test_run` a day that nobody took | A cadence level can be `"off"`; a schedule whose run still waits queues no other; a full report from the project's worker finishes the waiting project run; no run "on landing" for versions the worker just tested (D-163). `pause-schedules.py` is removed. KodeHub has 2 schedules: the daily project run and the backup | `s6_queue.rs`, `s12_handoff.rs`, `settings.rs`, `settingsMeta.test.ts`, `e2e/s3_ui.spec.ts` |
| 15 (fix round) | The lock of a submitted change stayed while it was in review; a new test registered with `kodehub new-file` got its short name; a new work item listed about 180 acceptance tests | Locks taken for a work item end at its hand-in (D-164); a file named like its neighbours gives the whole name; the default list stops at the context (D-165) | `s12_handoff.rs`, `s6_workflow.rs`, `nodefile.rs` |
| 16 (fix round) | The header showed zeros and "No philosophy document yet" while the project loaded | A loading state (section 7) | `MissionBanner.test.tsx`, `e2e/s3_ui.spec.ts` |
| 17 (fix round) | After the project was deleted and made again under the same id, the scheduler kept reading the earlier project's release tree from its cache and failed with "bad code node" every ten minutes; the project got no schedules | A cached tree is tied to the creation time of its release (D-167) | `kodehub-store/tests/b1_releases.rs` |

Changed in the UAT's own scripts, not the product: the project document showed two broken
pictures (the README links SVG files of the repository; they are now rendered and uploaded);
the philosophy banner showed the vision document's title line (the text now starts at the
core principle); `populate.py` dropped the second of the two decisions numbered D-065;
`report-tests.py` takes `--work-item`; `create-kodehub.sh` sets the cadence and makes the
review agent's user.

Found and not fixed: section 10.

## 10. What does not work yet

1. **The hub cannot build or test this repository from its graph (D-153, D-166).** The render
   makes one flat crate; a real workspace needs its files' `use` lines, constants, macros and
   its dependencies. So `hub_runs.testing` is off for KodeHub. Its tests are run with cargo
   in the repository and reported by the project's worker, and the hub trusts that worker's
   identity: it cannot check that a result for a change really came from code with the
   change applied. Queued in KodeHub as later work.
2. **The edit has to be made twice.** Because of item 1, a change an agent hands in through
   the CLI must also be made in the repository before its tests can run there. In section 6
   the repository already held the edit and the two were compared by hand. Nothing in the
   product copies a proposal into a working tree of the repository.
3. **Blindness of the project's own reviewer is by session.** The hub refuses the review to
   the session that handed the change in. It cannot see whether two sessions on one machine
   share anything else (D-162).
4. **`kodehub-worker` does not test a change that is still a proposal** (D-162): it takes
   `test_run` items of the release. A change's results come through `POST /api/test-results`.
5. **Work for roles the hub does not run waits.** After the accepted change, three
   `documentation` items and one `test_author` item are queued for KodeHub's own agents. No
   such agent has been started; they wait, and say so.
6. **What a checkout file does not carry.** Doc comments, attributes and visibility of an
   item are not in the file an agent checks out. Queued as later work.
7. **An agent that just stops keeps its locks for the lease** (three missed heartbeats, about
   two minutes): by design (H-10, D-164).
8. **Call edges are inferred by name** (D-152): a call through a trait object or a macro is
   not seen. The gate's "affected tests" follow those edges, so they can miss a test.
9. **A project's schedules appear up to ten minutes after it is made** (the scheduler plans
   every ten minutes; saving the cadence or "Re-plan now" plans at once).
10. **SeaweedFS allocates 1 GB per volume** (D-161): the product's three buckets cost 21 GB of
    Docker disk on a laptop. One bucket of an earlier verifier run (`verif-s7-1797000832`,
    7 GB) was left as found.
11. **Checks that failed on the way.** First pass: the first `make check` failed at the
    cluster smoke test (defect 12). Fix round: the first full `make check`
    stopped at its first step, `live-before`: test databases were left in ArangoDB by this
    round's own test runs that had failed while the fixes were being written (swept with
    `make sweep-test-dbs`). The second (13:29 to 14:59) passed every check and failed at
    its last step, `live-after`: a test added in this round
    (`a_scheduled_run_that_still_waits_is_not_queued_again` in `s6_queue.rs`) did not drop
    its database. It now does. The third is the green one in section 12.

## 11. For the owner: start working tomorrow

**Open the hub.** http://127.0.0.1:17878 (after a restart of the machine: start Docker, then
`make up`; the data is in the cluster's volumes and survives it).

**Sign in** as `stephen` with your own password. KodeHub is shared with that account as
admin, and the account is a system admin (D-157). The project's owner is the account `uat`;
its password is in `.kode/uat/credentials` (mode 600, not in Git) if you want to sign in as
the owner. To make the project yours: `PATCH /api/projects/kodehub_2` as an admin (D-158).

**The CLI.** `cargo build -p kodehub-cli` gives `target/debug/kodehub`. Two CLI homes are
configured for KodeHub, each with a token for this project only (stored 0600):
`.kode/uat/agent-cli` (agent user `uat-agent`, for coding agents) and `.kode/uat/review-cli`
(agent user `uat-review`, for the review agent).

```sh
export KODEHUB_HOME=$PWD/.kode/uat/agent-cli
target/debug/kodehub config show        # hub, project; the credential is never printed
```

For your own: make an agent user and a token in Configuration → External agents, then
`kodehub config set --hub http://127.0.0.1:17878 --project kodehub_2 --token-stdin`.

**One change, start to finish** (what section 6 did):

1. Queue a work item (the Work tab, or `POST /api/work-items`).
2. Start a coding agent:

   ```sh
   mkdir -p ~/kodehub-work && KODEHUB_HOME=$PWD/.kode/uat/agent-cli \
     target/debug/kodehub agent start --name stephen-1 --dir ~/kodehub-work -- clauded 2
   ```

   Ask it to call `intro` and `next_work`. Headless:
   `-- "clauded 2 -p '<prompt>' --mcp-config \"\$KODEHUB_MCP_CONFIG\""`. It claims, locks,
   checks out, edits, and runs `kodehub submit`.
3. Start a review agent, in another directory, with the other CLI home:

   ```sh
   mkdir -p ~/kodehub-review && KODEHUB_HOME=$PWD/.kode/uat/review-cli \
     target/debug/kodehub agent start --name stephen-review --dir ~/kodehub-review -- clauded 2
   ```

   Ask it to call `next_work` with `agent_type` `review`, claim it, read the proposal and
   answer with `submit_review`. If it asks for changes, the coding work item is queued again
   with the findings in `task.rework`; the coding agent takes it and gets the change as it
   was handed in.
4. Make the same edit in the repository, run the tests there, and report them for the
   change:

   ```sh
   cargo test -p <crate> ... > change.log 2>&1
   KODEHUB_TOKEN_FILE=.kode/uat/ci-token scripts/uat/report-tests.py kodehub_2 \
     --work-item <work item key> change.log
   ```

   The proposal says which tests it still waits for (`missing_tests`). When every one has a
   pass, the hub accepts the change into the release.

To let the hub review with its own agent instead: give `hub_runs.agent_roles` the role
`review` and store a model credential in Configuration → Credentials. To go without a
review: turn `blind_review` off for the project.

**Report the whole suite** after a cargo run (this also finishes the daily project run when
one is waiting):
`KODEHUB_TOKEN_FILE=.kode/uat/ci-token scripts/uat/report-tests.py kodehub_2 <cargo test logs>`.

**Back up:** as in section 8. The backup of this UAT is `.kode/backups/uat-2026-12-12-fix-round`.

**Nine later-work items** wait in the queue (eight of priority 10, and the `test_author`
item), and three documentation items.

## 12. `make check`

Run last on the final code, 15:07 to 16:45 local, after the project was made and the live
agents' change was accepted: **"make check: all green", exit 0**
(`.kode/uat/tests/make-check.log`). In its log: 618 Rust tests passed in 152 result lines,
none failed, none ignored; the MCP drift check found 62 tools identical on both endpoints;
59 web unit tests in 10 files; 55 Playwright tests; the cluster smoke test and the SeaweedFS
check passed ("2 test bucket(s) removed"); "live hub after the checks: the same 32 user(s)
and 34 project(s); no test database left behind".

KodeHub across it: `counts.py --json` taken before and after the run
(`.kode/uat/counts-before-final-check.json`, `…-after-…`) are byte-identical: 11,675 nodes,
30,259 edges, 397 tests, release 0.1.0 with root hash `6290d70c…cd1873` at tree revision 176,
no orphans, invariants ok. The same held across the run before it (which failed only at
`live-after`, section 10).

After that run, in this order: the whole suite's results were reported to KodeHub from the
run's own log (section 3; this added 397 test logs and their 397 `logs_to` edges, nothing
else, which is the difference to the counts in section 3), the web application was driven
(section 7), and the backup was taken and restored (section 8). No code was changed after the
run started. Only documents were edited afterwards (`docs/11-…`, `docs/STATUS.md`, this
file); `make terms` was run on them and passed.

## 13. Where things are

- Scripts: `scripts/uat/` (`create-kodehub.sh`, `mapping.py`, `populate.py`, `counts.py`,
  `round-trip.sh`, `report-tests.py`, `compare-restore.sh`); `app/uat/` (the Playwright
  drive, `svg-to-png.mjs`).
- Evidence, outside Git: `.kode/uat/` (`create.log`, `import/`, `round-trip.log`,
  `counts-*.json`, `live-change/` for section 6, `live-change-rehearsal/`,
  `live-change-rehearsal-2/` and `live-change-prev/` for the three earlier runs of the same flow, `live-agent/` and
  `harmless/` from the first pass, `tests/`, `ui-drive.log`, `restore-compare.txt`),
  `.kode/backups/`.
- Decisions: D-151 to D-161 (first pass), D-162 to D-167 (fix round) in `docs/decisions.md`.
