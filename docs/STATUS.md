# Kodehub — build status

_Last updated by the build agent on 2026-12-12, after the fix round of step S12 (the UAT: Kodehub in Kodehub, `docs/12-uat-kodehub-in-kodehub.md`)._

This file says what is built and what shows it. The governing documents are the build spec
(`docs/Kodehub Build Spec - Tiers, Ontology, Releases and UI.md`), its audit and plan
(`docs/11-build-spec-audit-and-plan.md`), and the decisions (`docs/decisions.md`, newest
first, D-076 onwards for the build spec). The v0.1 pilot underneath is described further
down, as it was written then.

## Latest: an import that gives the repository back, and your own agent can do it (D-194, D-195), 2026-12-30

Etchy, read from GitHub by the deployed hub and written out by `write_source`, has the same Git tree
hash as GitHub's. From those files alone its 20 tests pass, its `.app` and `.dmg` build on a Mac, and
the app opens its window. `kodehub connect` was tried against the deployed hub.
Green: format, lint, terms, packaging, layers, no-model, MCP drift, 105 web unit tests, and 83 of the
workspace's Rust test binaries. Three fail as before (`s9_modules`, `a10_ontology`,
`o6_governance_agents`). Not run: `s7_containers`, `s8_agent_containers`, the live-model tests, `app/e2e`.
Not built: the hub building or testing an imported project itself (D-153, D-194).

## Before that: a Star layout, and an audit log without empty requests (D-192, D-193), 2026-12-30

Green: format, lint, terms, packaging, layers, no-model, MCP drift, 105 web unit tests, `s7_worker`,
`s9_orchestration_agent`, `s2_http_auth`, `s5_gateway`, `s10_system`, `gaps_api`, `a10_ontology_api`,
the store's `s2_identity`, and both crates' unit tests. Deployed to khk8s: the smoke test and all 60
browser tests (`app/cluster`) pass. 572,476 empty worker requests were deleted there with their edges.
Not run: the rest of the server's and store's suites, and `app/e2e`.

## Earlier: a new project from a Git repository (D-191), 2026-12-29

New project → From a Git repository. Green: format, lint, terms, packaging, layers, no-model, MCP
drift, web unit tests, the suites it touches (`s9_git`, `s8_git_sync`, `m7_deployments`, `admin_api`;
worker, runner, core and CLI), and its own browser test. Deployed to the hub: the smoke test and
all 57 browser tests (`app/cluster`) pass, one of them (it imports a public GitHub repository)
after the test was corrected. Not run
for this change: the rest of the server's suite and of `app/e2e`, the gateways' suites, the Kind check.

## Earlier: layered prompts, "What is Kodehub?", and groups of environments (D-188 to D-190), 2026-12-28

Green: format, lint, terms, packaging, layers, no-model, MCP drift, web unit tests, the server's
suite (135), and the browser tests of this change. Deployed to the hub: its smoke test passes, and
its 56 browser tests (`app/cluster`) pass, one of them after the test was corrected; a new one rolls
a release out to a group by a script in the cluster. Still failing, at the same places as before it:
24 older tests in `app/e2e`, and one each in `s9_modules`, `a10_ontology` and
`o6_governance_agents`. Not run: the suites through the two gateways and the Kind cluster check.

## Earlier: Configuration in boxes, and the Admin tab (D-187), 2026-12-28

Green: format, lint, terms, packaging, layers, no-model, unit tests, 89 web unit tests, and the
server's suite (113). In `app/e2e`, the tests of this change pass, and so do those it moved from
the graph to the Releases tab. 24 older Playwright tests still fail, all of which failed before
it. Deployed to the hub: its smoke test passes, and its 55 browser tests (`app/cluster`) pass, two
of them after the tests were corrected. Not run: the suites through the two gateways, the MCP
drift check and the Kind cluster check.

## Earlier: the timeline (D-186), 2026-12-26

Every suite of `make check` was run (in parallel, not as one `make check`) on this change. Green:
format, lint, terms, packaging, layers, no-model, MCP drift, 200 unit tests, 80 web unit tests,
the server's suite through the gateway and through the forwarding gateway (111 each), the Kind
cluster check. **Not green, and the same on the commit before it (`1a56326`):** three integration
tests (`s9_modules` usage metering, `a10_ontology` direct writes, `o6_governance_agents` agent
count) and 25 of the Playwright tests in `app/e2e`, most of which still describe the web
application from before the UI review of 2026-12-17. They need their own round. On the deployed
hub, 20 browser tests (`app/cluster`: timeline, lifecycle, parents, templates, graph, lightboxes)
and its smoke test pass. The text below is from 2026-12-12.

## What `make check` is

Format, clippy with `-D warnings`, the retired-terms, packaging, layer, no-model and MCP-drift
checks, unit tests, the integration tests against ArangoDB in the local Kind cluster (each in
its own database), the server's integration suite twice more (through the gateway, and through
a forwarding gateway), the web application's typecheck and unit tests, the Playwright suite
against a real server with its own database, and the cluster check (images built, the core
deployed, the smoke test: health, a storage round trip, *Test now* through scheduler,
orchestrator, worker, build Job and test Jobs, an agent task in its own container, speech
transcribed in the cluster; then the storage service against SeaweedFS). It begins and ends by
listing the live hub's users and projects and fails if they differ.

**Last run, 2026-12-12, at the end of the fix round of step S12 (the UAT): green** ("make
check: all green", exit 0, 15:07 to 16:45). In that run: 618 Rust tests passed in 152 result
lines, none failed and none ignored; 59 web unit tests in 10 files; 55 Playwright tests; the
MCP drift check found 62 tools identical on both endpoints; the cluster smoke test and the
SeaweedFS check passed; the live hub had the same 32 users and 34 projects before and after,
no test database was left, and the KodeHub project in it had the same node and edge counts
and release root hash. Two runs earlier the same afternoon were not green: one stopped at
`live-before` on test databases left by test runs that had failed while the fixes were
written, and one passed every check and failed at `live-after` because a test added in the
round did not drop its database (it now does). The first pass of S12 had ended with a green
run in the morning (593 Rust tests, 54 web unit tests, 53 Playwright tests), after one that
failed at the cluster smoke test because the S3 check's leftover buckets had filled the
Docker disk (D-161, fixed).

**The run before that, 2026-12-11, at the end of step S10 (after its second round of fixes): green**
("make check: all green", exit 0). In that run: the log's 141 Rust result lines add up to 496
tests passed, none failed and none ignored; 40 web unit tests in 9 files; 34 Playwright tests;
the MCP drift check found 48 tools identical on both endpoints; the cluster smoke test and the
SeaweedFS check passed, and the smoke test removed its user and project; the live hub had the
same 30 users and 33 projects before and after, and its ArangoDB held only `_system` and
`kodehub` at both ends, so no test database was left. Two earlier runs the same day were not
green: one failed on a timing test, which was then changed (D-131, item 7), and one failed at
`live-after` because a test added in this step never dropped its database
(`lt_o4conflict_*`); that test now drops it, the ten stale test databases were dropped, and
the check now fails on any test database, old or new (D-130).

## Build spec steps

| Step | Built | Evidence (tests) | Not done, and where that is written |
| --- | --- | --- | --- |
| S1 Releases (Part B) | yes | `kodehub-core/src/semver.rs`, `kodehub-store/tests/b1_releases.rs`, `kodehub-server/tests/b1_releases_api.rs`, `kodehub-core/tests/terms_check.rs`, `app/e2e/releases.spec.ts` | Wording of hard rule 1 in `CLAUDE.md` left to the owner (D-081) |
| S2 Stored, enforced ontology (A10) | yes | `kodehub-core/src/ontology.rs`, `kodehub-store/tests/a10_ontology.rs`, `kodehub-server/tests/a10_ontology_api.rs`, `app/e2e/ontology.spec.ts` | A10.2 property names kept as `spec_name` where the stored name differs (D-083); ArangoDB alone does not refuse every disallowed pair (D-084) |
| S3 UI review (Part C) | yes | `app/e2e/s3_ui.spec.ts` (17 tests, one per C item), `kodehub-server/tests/s12_ui_review.rs` | D-087 |
| S4 Documentation (A11, C6) | yes | `kodehub-store/tests/a11_documentation.rs`, `kodehub-server/tests/a11_documentation_api.rs`, `app/e2e/docs.spec.ts` | D-089, D-090 |
| S5 Packaging, naming, the gateway (A7) | yes | `kodehub-server/tests/s5_gateway.rs`, `s5_object_store.rs`, `kodehub-store/tests/s5_objects.rs`, `kodehub-core/tests/packaging_check.rs`, `app/e2e/object-store.spec.ts`, `make test-gateway` | D-091 to D-095 |
| S6 The customer-side CLI (A4, A4.1, A4.5, A3.3) | yes | `kodehub-server/tests/s6_workflow.rs`, `s6_cli.rs`, `scripts/check-mcp-drift.sh` | No screen for agent sessions and locks; the TokenReview binding is tested against a stand-in, not the cluster (D-104) |
| S7 Worker, backup and restore, platforms | yes | `kodehub-server/tests/s7_worker.rs`, `s7_hub_api.rs`, `kodehub-store/tests/s7_backup.rs`, `s7_guardrails.rs`, `app/e2e/s7_ops.spec.ts` | Kind runs Linux containers only; Windows needs a Windows node, macOS results come from outside (D-105 to D-115) |
| S8 Git sync both ways (A4.2 to A4.4) | yes | `kodehub-server/tests/s8_git_sync.rs`, `s9_git.rs`, `app/e2e/git_sync.spec.ts` | Tested against local bare repositories, not GitHub itself (D-120) |
| S9 Hosted service layer (A5, A6) | yes | `kodehub-server/tests/s9_forward.rs`, `s9_orchestration_agent.rs`, `s9_delivery.rs`, `kodehub-hosted-ops/tests/s9_modules.rs`, `kodehub-hosted-agent/tests/s9_hosted_agent.rs`, `app/e2e/s9_hosted.spec.ts`, `make test-forward` | Outage reservoir, pricing, licensing limits, marketplace, Kodehub's own backup of a hosted core (D-128) |
| S10 System test | yes | `kodehub-server/tests/s10_system.rs`, `app/e2e/s10_system.spec.ts`, `make fresh-up`, `make live-before` / `live-after` | The live cluster was not deleted to prove `make up`; a second cluster was used (D-130) |
| S11 Completeness review | yes | The per-id record in section 4 of `docs/11-build-spec-audit-and-plan.md` ("Every id, with its test"): every id with the name of its test. The gaps it closed: `kodehub-server/tests/gaps_api.rs` (9), `kodehub-store/tests/gaps_hub_repair.rs` (3), additions to `a11_documentation.rs`, `s7_guardrails.rs`, `s6_cli.rs`, `s9_modules.rs`, eleven Playwright tests at the end of `app/e2e/s3_ui.spec.ts`, the in-cluster CLI in the cluster smoke test, the hosted layer in `make fresh-up` | The "Not closed" list below and the plan's "Deferred or not built, with reason" table (D-133 to D-141) |
| S12 Acceptance by use (the UAT: Kodehub in Kodehub) | yes | `docs/12-uat-kodehub-in-kodehub.md`; the product fixes it led to: `kodehub-server/tests/s12_handoff.rs`, additions to `s6_workflow.rs`, `s6_cli.rs`, `s9_git.rs`, `kodehub-store/tests/s6_queue.rs`, `b1_releases.rs`, `app/e2e/import_large.spec.ts`, `app/e2e/s3_ui.spec.ts` (banner, cadence), `app/src/components/MissionBanner.test.tsx` | The hub cannot build or test this repository from its graph; its tests are run in the repository and reported by the project's worker (D-153, D-166). `docs/12`, section 10 |

## Gap closure, pass 2 (the second review)

The second review listed 18 gaps. Each was checked against the code. Fourteen were real and
are closed in code with tests; two were real in part and are closed in part (14: who does a
role's work is now chosen in the UI, the hub's own agents are still not wrapped sessions; 17:
a work item's target must be of a known type, its existence and a person's empty list of
acceptance tests are still not checked); two are judgements on recorded decisions and are
left for the owner (11: the Requirements tab, D-149; 18: the size of the tool list, D-150).
What was done is in decisions D-142 to D-150.

Closed: one stream with one open release at its head, hotfixes beside it, and work in flight
that follows a freeze (D-142); one resolver for an agent's model (D-143); a lease that has
ended is written down (D-144); the A10.2 properties that had no way in, `created_by` as a
reference, `written_against` checked, a context that hangs from the project (D-145); badges
on small nodes and at every zoom, the path pill, agent type names, the context's README in
a container sync (D-146); the "Who does this work" control, and sessions, locks and
negotiations on the Work tab with a padlock on a locked node (D-147); the type of a work
item's target (D-148).

Tests: `kodehub-server/tests/gaps_pass2_api.rs` (9), `kodehub-store/tests/gaps_pass2.rs` (6),
one more in `s8_git_sync.rs`, unit tests beside the code, and six new Playwright tests at the
end of `app/e2e/s3_ui.spec.ts`. Tests written for several open releases on the stream were
rewritten for the rule (`a11_documentation.rs`, `b1_releases.rs`, `b1_releases_api.rs`,
`gaps_api.rs`, `releases.spec.ts`, "C2.3 …" in `s3_ui.spec.ts`).

**`make check` after this pass, 2026-12-12: green** ("make check: all green", exit 0). In
that run: the log's 152 Rust result lines add up to 576 tests passed, none failed and none
ignored; 49 web unit tests in 9 files; 51 Playwright tests; the MCP drift check found 62 tools
identical on both endpoints; the cluster smoke test and the SeaweedFS check passed; the live
hub had the same users and projects before and after. Nothing is committed.

## Gap closure, pass 1 (after the completeness review)

Independent reviewers listed 26 gaps. Each was checked against the code; all were real, at
least in part. What was done is in decisions D-133 to D-141; the tests are
`kodehub-server/tests/gaps_api.rs` (9), `kodehub-store/tests/gaps_hub_repair.rs` (3), additions
to `a11_documentation.rs`, `s7_guardrails.rs`, `s6_cli.rs`, `s9_modules.rs`, unit tests beside
the code, eleven new Playwright tests at the end of `app/e2e/s3_ui.spec.ts`, the in-cluster CLI
and terminal part of the cluster smoke test, and the hosted layer in `make fresh-up`.

Closed: hub membership on every removal and a one-time repair of an older database (D-134);
inherited properties read where they are used, with UI, CLI and MCP to set them, and a hub
named at creation (D-135); the whole release label and refusal of unknown properties, and
`summarizes` for every open release (D-136); document images in object storage and the rule
that a coding agent never writes the document (D-137); locks that bind every writer (D-138);
compute per agent role, and the hosted layer deployed for real in the throwaway cluster
(D-139); the CLI inside a real cluster, the harness told about its tools without extra
arguments, the wrapper ending its agent, and a change from Git carried to a decision and to
coding work (D-140); the requirement editor as an overlay, the status bar, help on every
control, and the smaller UI findings (D-141).

**`make check` after this pass, 2026-12-11: green** ("make check: all green", exit 0). In
that run: the log's 145 Rust result lines add up to 539 tests passed, none failed and none
ignored; 43 web unit tests in 9 files; 45 Playwright tests; the MCP drift check found 62 tools
identical on both endpoints; the cluster smoke test (with the in-cluster CLI and terminal) and
the SeaweedFS check passed; the live hub had the same 30 users and 33 projects before and
after and no test database was left. One run before it was not green: a Playwright test of
the project page failed because the status bar asked for the project's settings before the
page's text was shown; the status bar now waits for the application's data.

**`make check` after the per-id record was written, 2026-12-11: green** ("make check: all
green", exit 0; only documents changed since the run above): 148 Rust result lines, 539
passed, none failed, none ignored; 43 web unit tests in 9 files; 45 Playwright tests; 62 tools
identical on both MCP endpoints; the cluster smoke test and the SeaweedFS check passed; the
live hub had the same 30 users and 33 projects before and after and no test database was
left.

When the new orchestrator started against the developer's database in that run, the one-time
repair (D-134) removed 106 dangling hub membership edges and brought the stored documents of
47 collections into line with the ontology; it reported no unrepairable document.

Not closed, and said so:

- **A10.2 names, types and enumerations (D-133).** The stored ontology still differs from
  the A10.2 tables in the recorded places. The test now fails on any difference that is not
  recorded; the differences themselves await the owner's choice (D-083).
- **The hub's own agents do not go through the CLI wrapper (D-138).** They are bound by
  locks and take none; the engine still claims for them.
- **The local MCP endpoint serves the whole catalogue (D-138)**, not the small list of C-2,
  because C-29 requires the same tools on both endpoints.
- **The hosted layer is deployed for real only in `make fresh-up`**, not in `make check`
  (D-139). `make fresh-up` was run on 2026-12-11 after these changes: green in 415 seconds,
  including the hosted layer (applied, hub switched, a change followed, an unknown module
  refused, removed again) and the CLI and terminal inside that cluster.
- **A live `clauded 2` session was not run** in this pass (`make live-agent-test`); the
  wiring is tested with a stand-in harness and a stand-in shell function (D-140). It is the
  acceptance of step S12.
- **Document images are not exported to Git (D-137).** An image is kept in object storage
  and shown in the web application; `kodehub sync push` writes the document with its
  `object:` reference and not the picture, so the README on GitHub shows none. Images are
  never deleted.
- **A hub cannot be removed (D-135).** Hubs are created, changed and their members moved;
  there is no API to take one away.
- **No UI for a remote agent's `rate_limit` or an org's colour (D-135).** Both are set
  through the CLI (`kodehub inherited`) and MCP only. The `language` of a container is
  likewise set only there.
- **The A3.4 negotiation is not started by itself for a change from Git (D-140).** A
  `git_change` item is decided by one agent or one person; a second opinion is asked for
  with the ordinary negotiation tools.
- **`kill -9` of the CLI does not end the agent (D-140).** The signal cannot be caught; the
  lease expires at the hub after three missed heartbeats.
- **ArangoDB's schema level stays `moderate` (D-134)**; raising it to `strict` is left to
  the owner.

The same items, with every earlier one (D-083, D-084, D-087, D-098, D-104, D-114, D-120,
D-128, D-130), are rows of "Deferred or not built, with reason" in
`docs/11-build-spec-audit-and-plan.md`, which is the one complete list.

### Every requirement id against its test

Step S11's own record is section 4 of `docs/11-build-spec-audit-and-plan.md`, "Every id, with
its test": one row for each id the plan gives to steps S1 to S9 (B1 to B5.7, the H, N, C, DOC,
P, O and F ids, and C1 to C6), marked done with the name of the test that shows it, or done
with a limit that is a row of the deferred table. C4 (an order of work) and C5 (a record of
conflicts, D-087) have no behaviour and so no test, and the table says so. The names in that
table were checked against the source: every function, file and Playwright title it names
exists.

## Step S10: the system test

No feature was added. What was done, and what it showed:

- **`make up` from nothing.** `make fresh-up` creates a second Kind cluster (`kodehub-fresh`,
  host ports 27878, 28529 and 29000), runs the unchanged `make up` against it and deletes it
  again. Run on 2026-12-11: green in 341 seconds (images, deploy,
  smoke test, SeaweedFS check), and the new hub had no account and only its built-in project,
  without an owner. Two earlier attempts failed: the first on the new script's own
  handling of the second cluster's port (the web application's allowed origin), the second on
  a real fault, the smoke test not being able to remove its own account from a hub nobody
  else had signed up to (D-131). The cluster in use (`kodehub`) was not
  deleted, because it holds the owner's account and projects (D-130).
- **One test of the whole workflow at the API** (`kodehub-server/tests/s10_system.rs`,
  `the_whole_workflow_from_sign_up_to_git_and_back`): a hub behind its gateway on its own
  database, recorded mode, no model credential, the real `kodehub` and `kodehub-worker`
  programs and a local bare Git repository. In order, each step asserted: sign-up and a
  personal access token (anonymous and direct-to-orchestrator calls refused); a project with
  its document and no agent started; a context, container, component, requirement, code and
  unit test made by hand, release `0.1.0` with its root hash; a work item with a target and
  acceptance tests (refused without a target; a session not wrapped by the CLI may not claim
  it); `kodehub agent start -- <a shell script>` with three heartbeats seen at the hub; the
  script lists the tools on the CLI's local MCP endpoint, calls `intro`, `next_work`, `claim`,
  `declare_intent`, `lock`, checks the component out as files with a manifest, edits one file,
  adds a test and calls `submit_change`; the hub reviews (recorded reviewer), runs the tests
  and accepts, and the root hash changes; a worker (`kodehub-worker serve --once`) runs the
  release's tests and reports them with its platform; the documentation agent rewrites the
  three documents the change made stale; the release reports complete, an agent's token may
  not deploy it, a person deploys it through `dev`, `test` (frozen here, `0.1.1` opens), `qa`,
  `preprod` and, after approval, `prod`; a proposal on the frozen release is refused; a hotfix
  opens as `0.1.2`; `kodehub sync push` makes exactly one commit tagged `0.1.0` in the fixed
  layout and a second push makes none; a commit made in a clone comes back through
  `kodehub sync pull` as one work item labelled `0.1.0` with no code changed; `kodehub backup`
  is refused to an agent and, by the admin, restores into an empty second hub where the same
  person signs in and the counts and root hashes match; and the audit log holds an entry, with
  the right actor, for each of these steps and no credential.
  Not in that test: the work item that came back from Git is not carried on to acceptance
  (that is `s8_git_sync.rs`), and GitHub itself is not involved.
- **One journey in the browser** (`app/e2e/s10_system.spec.ts`): a new person signs up in the
  form, creates a project (nothing starts), reads the project page, adds a container, a
  component and a requirement from the Design graph's menu, sees code arrive, reads the
  document the documentation agent wrote, rewrites it, sees it marked stale after the code
  changes, opens every node of the Configuration graph and finds a help icon on each, verifies
  and deploys the release to `dev` and `test` (frozen), opens a hotfix, opens an agent type,
  plans the test schedule, sees that backups are the admin's, signs out, is refused with a
  wrong password and signs in again to find everything as it was. Code is not typed in the
  app, so the two code changes in that test are proposals made through the API with the
  person's own session.
- **The live hub is left alone.** `make check` lists the users and projects of the live
  database before and after (`scripts/check-live-hub.sh`) and fails on any difference or
  any `kodehub_e2e_*` or `lt_*` database, new or old (`make sweep-test-dbs` drops those left
  by a failed run). Playwright's teardown takes the database
  address from the same file as its configuration (`app/e2e/arango.ts`) and checks that its
  database is gone.
- **Defects found and fixed** (D-131): a deployment from nothing could not finish its smoke
  test, and would have left the smoke test's account as the new hub's admin; an acceptance
  could fail with a write-write conflict while another writer was busy; the audit log had no
  entry for an acceptance or a document made by the hub itself; the Configuration graph could
  show an old root hash; Playwright's teardown looked for the database on the wrong port; the
  cluster script could address only one cluster.

### Which Playwright file drives which screen or flow

| Screen or flow (step that added it) | Playwright file and test |
| --- | --- |
| Sign-up form, sign-out, sign-in, wrong password | `s10_system.spec.ts`; field attributes in `s3_ui.spec.ts` C1.1 |
| Creating a project in the app; nothing starts; Start build (S3) | `s3_ui.spec.ts` C1.7, `s10_system.spec.ts`, `v01.spec.ts` |
| Project page: document first, releases newest first, children on demand, speed (S4) | `docs.spec.ts` "the project page is the front page", `s10_system.spec.ts` |
| Documentation buttons, overlay, editing, preview, sanitising, proposals over a person's text, stale markers, the documentation agent (S4) | `docs.spec.ts` "every documentable node has a documentation button", `s10_system.spec.ts` |
| Design graph: context menu (child, code, test, requirement, use case, edge, new context), control-click (S3) | `s3_ui.spec.ts` C3.1, `s10_system.spec.ts` |
| Design graph: node overlays beside the node, off-screen nodes, requirements pill, "path of" pill, find, layout, time slider, status bar, terminal (S3) | `s3_ui.spec.ts` C2.5 (two tests), C3.2, C3.3, C3.4 C3.5 |
| Use cases as nodes on the Design graph; tabs Design, Requirements, Work, Configuration (S3) | `s3_ui.spec.ts` C2.4, C2.6 |
| Configuration graph as a property graph around the project node (S3) | `s3_ui.spec.ts` C2.1 C2.2 |
| Help icon on every setting and every Configuration node (S3) | `s3_ui.spec.ts` C1.5, `s10_system.spec.ts` |
| Row editors: agent caps, test cadence (S3) | `s3_ui.spec.ts` C1.6 |
| Settings wording: engagement selector gone, Recorded backend, rework label (S3) | `s3_ui.spec.ts` C1.2, C1.3, C1.4 |
| Releases: nodes on the Configuration graph, new release with label and saved defaults, order, root hash, verify, freeze, hotfix (S1, S3) | `releases.spec.ts`, `s3_ui.spec.ts` C2.3, `s10_system.spec.ts`, `demo.spec.ts` |
| Environments: deploy, promote, gate report, frozen on first promotion (S1) | `s10_system.spec.ts`, `demo.spec.ts` |
| Agent types and their start-up prompt (S3, S4 for `documentation`) | `s3_ui.spec.ts` C2.1 C2.2 and C2.5, `s10_system.spec.ts`, `v01.spec.ts` |
| Test schedule node and schedule nodes (S3) | `s3_ui.spec.ts` C1.6, `s10_system.spec.ts` |
| Ontology view (S2) | `ontology.spec.ts` |
| Object store node; the gateway as the only way in (S5) | `object-store.spec.ts` (three tests) |
| Backups node: destination, back up now, admin only (S7) | `s7_ops.spec.ts` H-30, `s10_system.spec.ts` |
| Workers, platforms, the required worker (S7) | `s7_ops.spec.ts` O-7 O-8 |
| Guardrail settings (S7) | `s7_ops.spec.ts` H-23 H-13 |
| Rollback from a work card; the stop on the time slider (S7) | `s7_ops.spec.ts` H-19 H-20 |
| Git sync node: granularity, timer warning, what was pushed and pulled (S8) | `git_sync.spec.ts` (two tests) |
| Pause all work; release download (S9) | `s9_hosted.spec.ts` |
| The v0.05 demo end to end; requirement edit to accepted proposal; terminal | `demo.spec.ts` |
| Agent sessions and locks of CLI-wrapped agents (S6) | No screen exists (D-104); covered at the API by `s6_workflow.rs`, `s6_cli.rs`, `s10_system.rs` |

## The steps in more detail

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
(Written at the time; the counts then were 106 Rust tests, 15 UI unit tests and two Playwright
files.)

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

### The v0.1 pilot's own steps (plan `docs/09-v0.1-audit-and-plan.md`; not the build spec steps above)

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
- A file in a language other than Rust or Python is imported whole, as one `module` node; it
  is not decomposed (D-152).
- The hub cannot build or test code imported from a multi-package workspace from its graph
  (D-153, D-166). For such a project `hub_runs.testing` is off: its tests are run where the
  code is and reported by the project's own worker, and with those results a change passes
  the acceptance gate (D-162). This is the state of the KodeHub project
  (`docs/12-uat-kodehub-in-kodehub.md`).
- Where the hub does not run a project's `review` role, a submitted change is reviewed by
  the project's own agent through a queued `review` work item (D-162). The hub can tell that
  the reviewer is another session than the author; it cannot tell more about a customer's
  agents. `kodehub-worker` is not asked to test a change that is still a proposal.
- Hash-only referencing inside code bodies, multi-cluster deployment and IDE-grade editing remain
  out of scope.
- `docker-compose.yml` is obsolete (everything runs in Kind) but still in the tree.
- `make up` from nothing is shown in a second cluster (`make fresh-up`), not by deleting the
  cluster in use (D-130). `make fresh-up` is not part of `make check`.
- There is no screen for the sessions and locks of CLI-wrapped agents (D-104).
- Git sync is tested against local bare repositories, not GitHub itself (D-120).
- A test run that is killed leaves its own `lt_*` database in the cluster's ArangoDB;
  `make live-after` names it, and it has to be dropped by hand.
