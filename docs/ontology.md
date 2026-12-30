# Kodehub ontology

The graph model Kodehub stores in ArangoDB: every node collection, every edge collection, and the
rules that tie them together. It replaces the collection lists in `docs/02-data-model.md` and
the release model in `docs/06-releases-environments.md` (decisions D-055 to D-062, and D-076 to
D-081 for releases: build spec Part B).

Source drawing: the "Kodehub ontology" Google Drawing (25 Nov 2026 revision), kept as
[img/ontology-drawing-2026-11.png](img/ontology-drawing-2026-11.png). This document is
the authoritative text version; where it adds an edge the drawing leaves unnamed, the name here
wins. Where the implementation deviates from the drawing, the deviation is listed in
[Deviations from the drawing](#deviations-from-the-drawing) with its reason.

## The ontology is stored in the graph and enforced

Since build spec A10 (decisions D-083 to D-086) the ontology is data, not only this document.

- **One definition.** `crates/kodehub-core/src/ontology.def` lists every node type, edge type and
  property. Everything else is generated from it: the documents stored in the graph, the
  ArangoDB collection schemas, the check every write passes, what the API and MCP return, and
  the [reference](#reference-generated-from-the-definition) at the end of this document. A
  test fails when any of them disagrees with the definition.
- **Stored.** Each node type is a document in `ontology_node_types` (its key is the singular
  type name) and each edge type a document in `ontology_edge_types`; a type's properties are
  listed inside its document. Read them with `GET /api/ontology` or the MCP tool
  `get_ontology`.
- **Enforced on every write.** A write naming an unknown node type, an unknown property, a
  value of the wrong type or an edge between a pair of types the edge does not allow is
  refused, by the store (so by the API, which is the only way in) and by ArangoDB itself
  through collection schemas. See [Enforcement](#enforcement) for exactly which layer checks
  what.

### Property rules

Every property has one of five rules.

| Rule | Meaning |
|---|---|
| `req` | Must be given when the node is created. A write without it is refused. |
| `fill` | When left out, Kodehub fills it in once and saves it. The saved value does not change when its source changes later. |
| `inh` | When not set on the node, the value is looked up at read time (see below). It is never copied onto the node. |
| `opt` | Optional. When left out it is not stored at all; a null is never stored. |
| `sys` | Set by Kodehub. A client cannot write it. |

An **inherited** (`inh`) property is resolved in this order, and the first place that has a
value wins: the node itself; its `contains` parents, nearest first; its project; the project's
hub, then that hub's parent hubs; the project's owner (an org or a user); the cluster. A user,
org or remote agent starts at itself and continues with its own hub chain and the cluster.
Hubs and the cluster hold these values in their `defaults` document. The API returns each
value with where it came from (`source`, `via`, `inherited`): `GET /api/inherited?id=…` for a
project node, `GET /api/global/inherited?id=…` for an org, user, remote agent or project.
Setting the property on the node overrides; clearing it restores inheritance. `color`,
`language`, `build_targets`, `time_zone`, `rate_limit` and an agent's `model` all use this one
resolver.

### Enforcement

| What is refused | By the store (every API and MCP write) | By ArangoDB itself |
|---|---|---|
| unknown node or edge type | yes | yes: there is no such collection |
| unknown property | yes | yes: collection schema (`additionalProperties: false`) |
| wrong type, or a null | yes | yes: collection schema |
| missing `req` property | yes | yes: collection schema |
| client write to a `sys` property | yes (API) | no: the database cannot tell who is writing |
| edge between a disallowed pair | yes, the exact pair | partly: through the graph definitions (`kodehub`, `kodehub_global`) an edge must start and end in collections of that graph; ArangoDB does not check an edge against its own definition (D-084) |
| update of an immutable node | yes | no |

Schemas are applied with level `moderate`: every new document and every changed valid document
is checked; a document written by an earlier build that does not pass can still be read and
repaired (D-085).

## Conventions

- **Collections** are snake_case and plural (`code_versions`, `deploy_logs`). The exceptions
  are `code` and `philosophy`, which are mass nouns, and `audit_log`.
- **A node's type is singular; the collection that stores it is plural.** A document in
  `users` is a `user`; one in `work_items` is a `work_item`. The API reports the singular
  name as `type` on every node it returns, and the ontology lists both names for every type.
- **Edges** are snake_case verb phrases read from `_from` to `_to`: `requirement applies_to
  component`, `deployment uses deployer`. One edge collection may connect several pairs of
  node collections when the meaning is the same (`has_version`, `contains`, `logs_to`).
- **Documents** carry `created_at` (RFC 3339) and, where a person or agent made them,
  `created_by`.

## Tenancy: one set of collections for every project

Every project shares the same collections (no per-project collections, decision D-055).

- Every project-scoped document and edge has a `project` attribute (the project id), backed by
  a persistent index.
- Every project-scoped `_key` starts with the project id and a dot: `<project>.<local>`, for
  example `code/shop.rust-hash_password` or `code_versions/shop.9f2c…`. Ids are readable and
  unique across projects, and "belongs to exactly one project" (hard rule 9) is checkable from
  the key alone.
- The store refuses any insert whose `_key`, `_from` or `_to` belongs to a different project
  than the request's, and every collection scan is filtered to the request's project. Edges
  never cross projects (except to the global `projects` node of the same project).
- A future disjoint SmartGraph sharded on `project` needs no data change.

## Hubs

A **hub** is a plural node: one document in the `hubs` collection that groups many singular
nodes of one kind and holds their shared defaults. There are six kinds, so six top hubs, and
each is two different things joined by one edge:

- `orgs` --1:M--> `org`
- `users` --1:M--> `user`
- `remote_agents` --1:M--> `remote_agent`
- `projects` --1:M--> `project`
- `work_queue` --1:M--> `work_item`
- `audit_logs` --1:M--> `audit_log`

On the left is the hub node (`hubs/users`, named after its kind); on the right the type of
each member (a document in the `users` collection). The edge is `has_member`. Inside a
project the project node plays the same part for its own contents: `project` --1:M--> each
project-scoped type, through `owns`, `contains` and `has_release`.

- The six top hubs hang from the cluster node (`meta/cluster`) by `has_hub`. They are created
  when the database is first opened.
- Every org, user, remote agent, project, work item and audit entry belongs to **exactly one**
  hub of its kind. It is put in the top hub when it is created, in the same query that inserts
  it. The key of its `has_member` edge is derived from the member, so a second membership
  cannot be stored.
- A hub may have **child hubs** of the same kind (`users.sales` under `users`), for
  organization. A child hub of another kind is refused. The system admin creates hubs and moves
  members between hubs of one kind (`POST /api/hubs`, `PUT /api/hubs/{key}/members`).
- A hub's `defaults` hold values for its members' inherited properties, and only those: a key
  that is not an `inh` property of the member type, or a value of the wrong type, is refused.
  A user in `sales` resolves `time_zone` from the user, then `users.sales`, then `users`, then
  the cluster.
- `member_count` is a counter kept up to date in the same query that adds or removes a member.
  Nothing counts edges to produce it.
- The members of the `work_queue` and `audit_logs` hubs are **never listed or walked**. The
  hub-members API and graph traversal refuse them; work items and audit entries are read by
  indexed queries on `work_items` and `audit_log`. The hub edges live in their own named graph
  (`kodehub_global`), so no walk of a project's graph can reach a hub.

This reverses decision D-056 ("the collection is the hub"): see D-086.

## Node collections

### Global (cluster-wide)

| Collection | One document is | Notes |
|---|---|---|
| `meta` | the cluster: the one document `meta/cluster` | The root of the graph. Its type is `cluster`. `defaults` holds installation-wide values for inherited properties. The collection also holds bookkeeping documents (schema version, ontology hash) that are not graph nodes. |
| `hubs` | a hub: a plural node grouping singular nodes of one kind | See [Hubs](#hubs). `kind`, `name`, `defaults`, `member_count`. |
| `projects` | a project ("My Project") | Key is the project id. `owner` is the org or user whose credentials and settings layer apply; access is separate (`has_access`). `default_release` names the default open release. |
| `orgs` | an organization ("Arango") | |
| `users` | a human user ("bobby") | |
| `remote_agents` | an external AI client that signs in like a user | Can add work items, edit requirements, start tests. Never changes code, builds or deploys. |
| `secrets` | a credential (an LLM API key, a cloud key) | Holds ciphertext only. What it unlocks is a `secures` edge. Project-scoped secrets (deployer keys) carry `project`. |
| `templates` | a `template`: a reusable C4 subtree a person saved (D-184) | The catalog entry: title, description, owner (user or org), what may be done with it (link, clone), its items, search text and embeddings. The subtree itself lives in the template's own project (marked `template`, never listed), whose frozen releases are the template's versions. |
| `work_items` | one unit of queued work | Global so every orchestrator replica can claim across projects; carries `project`. Holds the work's proposal (plan, candidate versions, change log, review findings, test results) — see [Work items carry the proposal](#work-items-carry-the-proposal). |
| `audit_log` | one audited action | Append-only. `actor`, `on_behalf_of`, `project`, `action`, `target`, `at`. |

### Project-scoped

| Collection | One document is | Mutable? |
|---|---|---|
| `philosophy` | the project's philosophy document (one per project) | yes (text history kept on the document) |
| `requirements` | a requirement ("always do X") | yes (presentation only; content lives in versions) |
| `requirement_versions` | one revision of a requirement | no |
| `use_cases` | a user-testable scenario ("user logs in") | yes |
| `agents` | an internal agent type for this project ("coding agent"): its start-up prompt and the actions it may take | yes |
| `agent_chats` | a conversation thread between agents, or between a human and agents | yes |
| `agent_chat_msgs` | one message in a thread | no |
| `container_images` | an image used to test, build or deploy ("test_rust", "deploy_k8s") | yes |
| `schedules` | a recurring job (a test cadence, a backup, a Git export) | yes |
| `contexts`, `containers`, `components` | the unversioned C4 nodes. A container or component may carry `build_targets` (see [Build targets](#build-targets)) | yes (presentation and lifecycle only) |
| `code` | an unversioned code node: a function, class, trait or enum, or a whole file kept as one node (kind `module`, for languages that are not decomposed) | yes (presentation only) |
| `tests` | an unversioned test | yes (presentation only) |
| `docs` | a document: user documentation for a node, a release or the project (build spec A11, D-089). Its key is derived from the node it documents, so a node has one document and reading it is one read by key; it carries the rendered HTML of its current revision | yes (presentation only; content lives in versions) |
| `doc_versions` | one revision of a document | no |
| `releases` | a release of the project: the root of the whole C4 version tree (see [Releases](#releases)) | while **open** its tree moves; once **frozen**, never |
| `context_versions`, `container_versions`, `component_versions` | an immutable C4 node version: its definition plus the exact child versions it holds | no |
| `code_versions` | an immutable code version (signature, body, attributes) | no |
| `test_versions` | an immutable test version | no |
| `builds` | a build artifact, keyed by `closure_hash` (and `platform`, when the component has build targets); the bytes live in object storage | no |
| `test_logs` | one test execution (or one ad-hoc run) and its result; `platform` when the component has build targets | no |
| `environments` | a stage of the promotion ladder ("dev", "test", "qa") | yes |
| `deploy_targets` | a logical place code runs ("aws"); the environment decides the real infrastructure | yes |
| `deployers` | the setup for one deploy target in one environment ("aws in dev"): endpoint, image, secret | yes |
| `deployments` | one deployment of a release into an environment; retryable. `release` is its id and `release_label` its label | yes (state, attempts) |
| `deploy_logs` | one step or attempt of a deployment | no |

## Edge collections

Cardinality is written from → to. "M:M" means many on both sides.

### Hubs (global)

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `has_hub` | `meta` (the cluster) → `hubs`; `hubs` → `hubs` of the same kind | 1:M | the top hub of each kind hangs from the cluster; a hub may have child hubs |
| `has_member` | `hubs` → `orgs` \| `users` \| `remote_agents` \| `projects` \| `work_items` \| `audit_log` | 1:M | the singular node belongs to this hub; exactly one hub per node |

### Identity and access (global)

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `works_with` | `users` → `orgs` | M:M | the user is a member of the org; `role` (member, admin) |
| `acts_for` | `remote_agents` → `users` \| `orgs` | M:M | the remote agent works on behalf of the user (or of an org, for agents an org admin creates — spec §13A.1) |
| `has_access` | `users` \| `orgs` → `projects` | M:M | `permission`: read, write or admin |
| `secures` | `secrets` → `orgs` \| `users` \| `projects` \| `remote_agents` \| `deployers` | 1:M | the secret is the credential of that holder (model and Git credentials are layered: user, org, project) |
| `linked_with` | `projects` \| `contexts` \| `containers` \| `components` → `contexts` \| `containers` \| `components` \| `code` | M:M | a project uses one exact version (`pin`) of a template by link (D-184, D-185): from the project, or the box it was placed in, to the template's root in the template's own project. The one edge that crosses projects. That version's nodes stand in the linking project, read-only, and are part of its releases. |

### Project structure

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `owns` | `projects` → `philosophy` \| `requirements` \| `use_cases` \| `agents` \| `agent_chats` \| `container_images` \| `schedules` \| `environments` \| `deploy_targets` | 1:M | top-level membership, for traversal from the project |
| `contains` | `projects` → `contexts` → `containers` → `components` → `code`; `contexts` \| `containers` \| `components` → `tests` | 1:M | the unversioned C4 hierarchy |
| `contains` | `releases` → `context_versions` → `container_versions` → `component_versions` → `code_versions`; `context_versions` \| `container_versions` \| `component_versions` → `test_versions` | 1:M | the version tree (see below) |
| `has_release` | `projects` → `releases` | 1:M | a project's releases (a version belongs to a node, a release belongs to a project) |
| `has_version` | `contexts` → `context_versions`; `containers` → `container_versions`; `components` → `component_versions`; `code` → `code_versions`; `tests` → `test_versions`; `requirements` → `requirement_versions` | 1:M | a node's versions. `state`: candidate, accepted or discarded. `work_item` that made it. |
| `based_on` | `releases` → `releases` | M:1 | a release started from another (the next release, or a hotfix of a frozen one) |

### Code relationships (between unversioned nodes)

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `calls` | `code` → `code` | M:M | optional `pinned_version` |
| `depends_on` | `code` → `code` | M:M | types, traits and other non-call dependencies; optional `pinned_version` |
| `member_of` | `code` → `code` | M:1 | a method belongs to its class |
| `binds_to` | `code` → `code` | M:1 | a Python wrapper binds a Rust symbol (PyO3) |
| `tested_with` | `code` \| `components` \| `containers` \| `contexts` → `tests` | M:M | the node is exercised by the test |

Which *version* of the target these edges mean is resolved through the release being
built or read: the version of the target reachable from that release's root.

### Intent: requirements, use cases, tests

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `applies_to` | `requirements` → `projects` \| `contexts` \| `containers` \| `components` \| `code` | M:M | the requirement is attached at that level and inherited by everything below |
| `verified_by` | `requirements` \| `use_cases` → `tests` | M:M | the test proves the requirement or the use case |
| `relates_to` | `use_cases` → `requirements` | M:M | the requirements a use case exercises |
| `interacts_with` | `contexts` \| `containers` \| `components` \| `code` → the same | M:M | a design-level relationship a human draws on the Design graph (D-065) |
| `exercises` | `use_cases` → `contexts` \| `containers` \| `components` \| `code` | M:M | the design nodes a use case walks through (D-065) |

### Documentation

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `documents` | `docs` → `projects` \| `releases` \| `contexts` \| `containers` \| `components` \| `code` | M:1 | the document describes that node |
| `summarizes` | `docs` → `docs` | M:M | a parent document is built from its children's documents |

`has_version` also joins `docs` → `doc_versions`, and `owns` joins `projects` → `docs`.

**Documents (build spec A11, D-089).** A revision records `written_against`, the version of the
node it was written from; whether a document is stale is computed when it is read (the node's
version in the current release differs) and is never stored. A revision an agent writes over a
person's is joined by `has_version` in state `candidate` (a proposal) until a person accepts or
discards it. A release's document is frozen with the release: its last revision carries `pins`,
the revision of every child document at that moment, and reading through the frozen release
returns those. A parent's body never copies its children: they are found from the graph, and
`summarizes` records which child documents a parent document was built from.

### Agents and conversation

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `has_message` | `agent_chats` → `agent_chat_msgs` | 1:M | thread membership |
| `authored` | `agents` \| `users` \| `remote_agents` → `agent_chat_msgs` | 1:M | who wrote the message |
| `refers_to` | `agent_chat_msgs` → any project node or `work_items` | M:M | a context pointer the author chose |

### Work and schedules

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `has_work_item` | `releases` → `work_items` | 1:M | the open release the work's accepted changes go into |
| `intends_changes` | `work_items` → `contexts` \| `containers` \| `components` \| `code` \| `tests` | M:M | the declared intent: what the work will change (overlap and negotiation are computed from these) |
| `targets` | `schedules` → `projects` \| `contexts` \| `containers` \| `components` \| `code` \| `tests` | M:1 | what the schedule acts on |

### Build, test, deploy

| Edge | From → To | Card. | Meaning |
|---|---|---|---|
| `build_of` | `builds` → `code_versions` \| `component_versions` \| `container_versions` \| `test_versions` | M:M | the versions a build was made from |
| `built_for` | `builds` → `deploy_targets` | M:1 | the target the build is for |
| `logs_to` | `test_versions` \| `builds` → `test_logs`; `deployments` → `deploy_logs` | 1:M | where results are written |
| `deployed_to` | `context_versions` \| `container_versions` \| `component_versions` \| `code_versions` → `deploy_targets` | M:1 | cloud-specific versions name their target; versions without one use the project's default target |
| `has_deployment` | `releases` \| `environments` → `deployments` | 1:M | which release, and which environment |
| `uses` | `deployments` → `deployers` | M:M | the deployers that carried the deployment out |
| `has_deployer` | `environments` \| `deploy_targets` → `deployers` | 1:M | a deployer is exactly one (environment, deploy target) pair |
| `runs` | `deployers` → `container_images` | M:1 | the image that performs the deploy |

## The version tree

Unversioned nodes (`contexts`, `containers`, `components`, `code`, `tests`) are stable anchors:
requirements, intents, work items, schedules and test history attach to them and survive every
change. Their content lives in immutable version nodes.

- A **release** is the root. While **open** it is the release being worked on: its
  `contains` edges point at the current context versions and move as work is accepted. When it
  is **frozen** (by the orchestrator or an architect agent, e.g. a milestone is reached, or on
  its first deploy beyond DEV), it never changes again.
- Every C4 version lists **all** of its children, changed or not, through `contains` edges
  written once when the version is created.
- **Version keys are content-addressed.** A code or test version's `content_hash` is the hash
  of its canonical content (hard rule 3). A context, container or component version's
  `content_hash` is the hash of its definition, and its `tree_hash` also covers the sorted ids
  of its children. A version's key is derived from its node and its tree hash, so identical
  subtrees on two releases are the same documents.
- **Changing code** writes the new code version, then one new version per ancestor level (each
  pointing at the new child and the unchanged siblings), then moves the open release's
  `contains` edge and its `root_hash` — one ArangoDB transaction, with a compare-and-set on the
  release's `tree_rev`. Nothing else is written.
- **Reading a release** is one walk down from its root. Cost does not depend on how
  many releases exist.
- **"Which version of node N"** always means "in release R": the version of N reachable
  from R. With no R given, the project's `default_release` is used.
- A **hotfix** is a new open release `based_on` a frozen one, starting with the same
  tree.
- **One stream, no branches.** There are no named lines and no pointers to them; releases are
  fixed marks on one stream of work.
- Requirements are versioned the same way but outside the tree: `requirements → has_version →
  requirement_versions`; the requirement's current revision is the newest accepted version.

### Version states

| State | Meaning |
|---|---|
| candidate | written by an agent for a work item, not yet in any release |
| live | reachable from the project's current (default) open release |
| retired | accepted once, no longer reachable from any open release |
| discarded | a candidate that was rejected or withdrawn |

`has_version.state` records candidate / accepted / discarded; live and retired are computed
from the tree. These are states of a **node version**. A **release** has its own two stored
states, `open` and `frozen`; "candidate release" is the name for an open release whose tests
have not all passed, and is computed, not stored (D-079).

## Releases

A release belongs to a project: the full snapshot of the project's tree, with a label. A version
belongs to a node. (Build spec A3.6, Part B; decisions D-076 to D-080.)

| Property | Type | Rule | Default or source |
|---|---|---|---|
| `name` | text | `opt` | a human name |
| `major`, `minor`, `patch` | integer | `fill` | the previous (highest) release's major and minor; patch is one more than the highest patch used with that major and minor. A new minor or major starts the lower numbers at 0. A project's first release is 0.1.0. Saved at creation and never recomputed |
| `prerelease` | text | `opt` | such as `beta.1`; orders before the plain number |
| `build_metadata` | text | `opt` | such as `win`; ignored when ordering |
| `label` | text | `sys` | computed: `major.minor.patch[-prerelease][+build_metadata]`. A client cannot write it |
| `root_hash` | hash | `sys` | Merkle-style hash of everything in the release (below). Its own field, not part of the label |
| `state` | enum open\|frozen | `fill` | open |
| `frozen_at` | time | `sys` | set on the first deployment beyond the lowest environment (or when frozen by hand) |
| `number`, `tree_rev`, `based_on`, `hotfix_of` | | `sys` | creation sequence (the key is `r<number>`), the compare-and-set revision, the release it started from |

- **Ordering** follows semantic versioning and lives in one function
  (`kodehub_core::semver::ReleaseLabel::precedence`): numeric segments compare as numbers
  (1.2.10 after 1.2.9), other segments alphabetically, a pre-release before the plain number,
  build metadata ignored. `1.2.3a` is read as the pre-release `a` and written `1.2.3-a`.
  A label (without build metadata) is used once per project. `GET /api/releases` lists newest
  first by this order.
- **Root hash.** `root_hash` = BLAKE3 over the release's root context versions as sorted
  (node id, `tree_hash`) pairs. Each `tree_hash` covers the version's definition hash and the
  ids of its child versions, and a version's id is derived from its node and its own hash, so
  the root covers every version in the tree. It moves with the root edges in the same
  transaction. `GET /api/releases/{key}/verify` recomputes every hash from content and compares.
- **Candidate and complete.** `GET /api/releases/{key}` reports `tests_passed` (every test in
  the release passed at its closure hash), `use_cases_passed` (every live use case has tests and
  they passed), `candidate` (open and not `tests_passed`) and `complete` (`tests_passed`,
  `use_cases_passed`, and every declared build target built and tested). This is what the
  Git sync reads: a release is pushed once it is frozen and `complete` (D-116).
- **Frozen** releases refuse every edit, their label included. A fix is a hotfix: a new release
  `based_on` the frozen one, labelled with the next free patch on its line.

### Build targets

Platforms are build targets of one release, not separate releases (H-28). `build_targets` is a
list of platform names (`linux`, `macos`, `windows`) on a container or a component — an
**inherited** property: a component with no value of its own uses its container's, read at read
time and never copied. A component that runs on an interpreter (`language: python`, or all of its
code in an interpreted language) has none. A build of a component with targets records its
`platform`, and so do its test logs; the same closure built for two platforms is two builds.
`GET` / `PUT /api/build-targets` read and set them and say where an inherited value comes from.

## Work items carry the proposal

There is no separate node for a code change (decision D-058). Code changes are made only by
internal agents, one work item at a time:

1. A work item is queued against an open release (`has_work_item`) and declares what
   it will change (`intends_changes`). Overlap with other work items' intents decides whether
   it proceeds, waits, or is absorbed (spec §10); negotiations happen in an `agent_chats`
   thread that refers to both work items.
2. The agent writes **candidate** code and test versions (`has_version.state = candidate`,
   `work_item` set). Nobody else sees them in any tree.
3. Builds and formal tests run against the release with the candidates overlaid; a
   blind review records its findings on the work item.
4. If the gates pass, the orchestrator **accepts** the candidates: it builds the ancestor
   chain against the release's tree *at that moment* and moves its root, in one
   transaction. Unrelated work accepted meanwhile is never lost, and a change whose
   dependencies moved underneath it is retested (its closure hash changed).
5. The work item keeps the evidence: plan, change log, review findings, test results. Each new
   version records its `work_item`.

## Deploying

```
release ─has_deployment→ deployment ←has_deployment─ environment
                            │  ╰─uses→ deployer ←has_deployer─ environment
                            │             ╰←has_deployer─ deploy_target
                            ╰─logs_to→ deploy_log
```

- A deployment is one release going into one environment. It is retryable: its state
  is pending → (awaiting approval) → running → succeeded | failed, and every attempt and step
  is an immutable `deploy_logs` entry.
- The deployer for each needed deploy target *in that environment* performs it. In DEV the
  `aws` target's deployer may be a local Kind namespace; in TEST it may be real AWS. The code
  never changes between environments.
- All deployers a deployment uses belong to its environment (checked on write).
- Promotion gates stay per environment (DEV → TEST: everything builds; TEST → QA: formal tests
  pass, no orphans, live use cases pass; QA → PRE-PROD: smoke run; PRE-PROD → PROD: human
  approval, recorded on the deployment as `approved_by` / `approved_at`).
- A release is frozen on its first deployment beyond the lowest environment.

## System collections (not part of the graph)

Plumbing that holds no domain knowledge. The ontology lists each as a system type, so no
collection is undescribed, but does not validate them: `ontology_node_types` and
`ontology_edge_types` (the stored ontology itself), the bookkeeping documents in `meta`
(schema version, ontology hash; the cluster node `meta/cluster` is a graph node),
`settings` (layered settings), `sessions`, `tokens` (personal, internal and agent-session
access tokens, hashed), `agent_sessions` (one agent process wrapped by the Kodehub CLI: its
heartbeat and lease, H-10), `locks` (a lease on an identity node held by an agent session,
H-8; one document per node, carrying its project, D-097), `oauth_clients`, `oauth_codes`, `usage` (metering: tokens and compute time, by module), `notifications`,
`schedule_triggers` (event-driven schedule firings), `import_staging` (a Git import's parsed
units while the import agent maps them; project-scoped like graph data, but no edges touch it),
`moments` (one document per change to a release's tree: what its root pointed at from then on,
when, who and what; the timeline reads the project at any point in time from it, D-186),
`git_sync` (one document per project: what the hub remembers of the Git repository the CLI
syncs it with, that is the commits the CLI pushed with the release or unit each one carried,
the remote commits already turned into work items, and when the timer last ran; the hub
never reads the repository itself, C-19),
`agent_tasks` (one step handed to one of Kodehub's own agents: the `hosted-agent` process
takes it and answers it through the API with the task's own short-lived token, and the
record is removed when the step is over, F-2),
`ops_actions` (the log of the orchestration agent: one document per action, one of the six
of O-12, with its parameters and whether it was done),
`agent_guard` (the guardrail counters of one agent: calls and writes per minute, failed test
rounds, and a suspension, H-23), and `rollbacks` (one record per rollback of an agent's work:
what was put back, what was flagged for retest, what was reverted with it, H-19 and H-20).

Step S9 of the build spec (the hosted service layer) added to existing types: `hub_run` on a
work item (set when this installation's own dispatcher or worker claimed it, so its compute
time is metered under its module), `module`, `kind` and `compute_secs` on a `usage` record
(metering by module: `testing`, `build_release`, `agents`, `core`), `address` on a deployer
and the deployer kind `customer_target` (a place the customer names, F-7), and the secret
kind `deploy_key`. What the orchestration agent has in effect (claiming paused for a scope,
limits on ephemeral containers by type) is the document `meta/ops`. When the
installation's worker last asked for work is `meta/worker_check` (D-193).

Step S7 of the build spec also added properties to existing types: `worker`, `worker_name`,
`external` and an always-set `platform` on `test_logs`, and `worker` on `builds` (who ran or
built it, O-7 and O-8); `worker` on `remote_agents` (a worker or CI identity); `worker_plan`
and `rolled_back` on `work_items`; and the fields of a lock negotiation on `negotiations`
(`node`, `parties`, `wanted`, `recommended`, `outcome`, `decided_by`, `effects`; H-11 to H-13).

## Mapping from the v0.1 build

| v0.1 | Now |
|---|---|
| per-project collections `<project>__x` | shared `x` with a `project` attribute and `<project>.` keys |
| `kodehub_users` (kind human) / (kind agent) | `users` / `remote_agents` |
| `kodehub_member_of`, `kodehub_access`, `kodehub_acts_for` | `works_with`, `has_access`, `acts_for` |
| `kodehub_credentials` | `secrets` + `secures` |
| `kodehub_work_items`, `kodehub_audit`, `kodehub_projects` | `work_items`, `audit_log`, `projects` |
| `symbols` (kind test) | `tests` |
| `symbols` (other kinds) | `code` |
| `versions` | `code_versions` / `test_versions` |
| `c4_versions` | `context_versions` / `container_versions` / `component_versions` |
| a time interval on each `has_version` edge | reachability from a release's root |
| the v0.1 change node and its `proposes` edge | the work item's proposal + candidate versions |
| per-version release membership edges, `cloned_from` | `releases`, the tree, `based_on` |
| `in_environment` | `deployments` |
| `artifacts`, `built_from` | `builds`, `build_of` |
| `test_runs`, `runs` | `test_logs` (`kind`: test or run) |
| `test_container_types` | `container_images` |
| `agent_types` | `agents` |
| `chat_messages`, `negotiations` | `agent_chats` + `agent_chat_msgs` |
| `intents` | the work item's `intent` + `intends_changes` edges |
| `requirement_history` | `requirement_versions` |
| `requirement_groups`, `includes` | requirement `tags` (display grouping) |
| `satisfies` (node → requirement) | `applies_to` (requirement → node) |
| `verifies` (test → requirement), `expected_by` | `verified_by` (requirement \| use case → test) |
| `tested_by` | `tested_with` |
| `missions`, `traces_to` | the philosophy document |
| `decisions`, `justified_by` | requirements of `kind: decision` (`rationale`, `alternatives`) |
| `approvals` | the state of the thing awaiting approval (proposed requirement version, proposed context, a plan awaiting approval on its work item, a deployment awaiting approval) |
| `namespaces`, `exposes` | `public_name` / `namespace` on the code node (render projection) |
| the v0.1 build-target collection, `compiles_to` | `deploy_targets` + `built_for` (where code runs); the `build_targets` property is the platforms a component is built for |
| `import_units` | `import_staging`, a system collection (the import staging set is not graph data) |

## Deviations from the drawing

1. **`tested_with` and the dependency loop connect unversioned nodes, not versions.** The
   drawing puts `tested_with` and "C4-to-C4 object recursive dependencies" on the version side.
   Stored there, every new version of a callee would force new versions of all its callers and
   tests (immutable versions cannot gain edges), cascading through the graph. Kept on the
   unversioned nodes, the version meant is resolved through the release, which is
   exactly what `closure_hash` captures.
2. **Test versions sit in the version tree.** The drawing shows `test → has_version →
   test_version` but no tree edge into test versions. Without one, a release would not know
   which test versions it contains. Component (or container, or context) versions `contains`
   their test versions.
3. **Hubs are documents, as drawn** (see [Hubs](#hubs)). Earlier builds made the collection
   itself the hub (D-056); build spec A10.4 restores the drawing's hub nodes (D-086). What is
   kept from D-056 is the reason for it: the members of the work queue and the audit log are
   never reached by walking edges.
4. **`has_work_item` points from the release to the work item** as drawn; work items
   stay global records so orchestrator replicas can claim across projects.

## Reference (generated from the definition)

Everything below this line is generated from `crates/kodehub-core/src/ontology.def`. Do not
edit it by hand: change the definition, then run
`KODEHUB_WRITE_ONTOLOGY_DOC=1 cargo test -p kodehub-core docs_ontology_md`. A test in
`make check` fails when this part and the definition differ.

In the property tables, "A10.2 name" is the name build spec A10.2 gives a property that is
stored under another name, and "not in A10.2" marks a property the running system stores that
the spec's tables do not list (D-083).

<!-- ontology:generated:begin -->

### Hubs: plural hub, singular member (N-14, N-22)

| Hub (plural, a node in `hubs`) | Edge | Card. | Member type (singular) | Members are stored in |
|---|---|---|---|---|
| `projects` | `has_member` | 1:M | `project` | `projects` |
| `orgs` | `has_member` | 1:M | `org` | `orgs` |
| `users` | `has_member` | 1:M | `user` | `users` |
| `remote_agents` | `has_member` | 1:M | `remote_agent` | `remote_agents` |
| `work_queue` | `has_member` | 1:M | `work_item` | `work_items` |
| `audit_logs` | `has_member` | 1:M | `audit_log` | `audit_log` |

### Node types

| Type (singular) | Collection (plural) | Scope | Hangs from | One node is |
|---|---|---|---|---|
| `cluster` | `meta` | global | — | The singleton root of the graph (meta/cluster). One per Kodehub installation. |
| `hub` | `hubs` | global | — | A plural node. It groups many singular nodes of one kind and holds their shared defaults (A10.4). |
| `project` | `projects` | global | hub `projects` --1:M--> `project` | A project. The project node is the hub of its own contents (N-20). |
| `template` | `templates` | global | — | A reusable C4 subtree a person saved (D-184): the catalog entry. The subtree lives in the template's own hidden project, whose frozen releases are its versions. |
| `org` | `orgs` | global | hub `orgs` --1:M--> `org` | An organization. |
| `user` | `users` | global | hub `users` --1:M--> `user` | A human user. |
| `remote_agent` | `remote_agents` | global | hub `remote_agents` --1:M--> `remote_agent` | An external AI client that signs in like a user. Never changes code, builds or deploys. |
| `secret` | `secrets` | global | — | A credential. Holds ciphertext only. |
| `work_item` | `work_items` | global | hub `work_queue` --1:M--> `work_item` | One unit of queued work. Global so every orchestrator replica can claim across projects. |
| `audit_log` | `audit_log` | global, immutable | hub `audit_logs` --1:M--> `audit_log` | One audited action. Append-only. |
| `philosophy` | `philosophy` | project | `project` --1:M--> `philosophy` | The project's philosophy document, one per project. |
| `requirement` | `requirements` | project | `project` --1:M--> `requirement` | A requirement. Content lives in its versions. |
| `requirement_version` | `requirement_versions` | project, immutable | `project` --1:M--> `requirement_version` | One immutable revision of a requirement. |
| `use_case` | `use_cases` | project | `project` --1:M--> `use_case` | A user-testable scenario. |
| `agent` | `agents` | project | `project` --1:M--> `agent` | An internal agent type for this project. |
| `agent_chat` | `agent_chats` | project | `project` --1:M--> `agent_chat` | A conversation thread between agents, or between a human and agents. |
| `agent_chat_msg` | `agent_chat_msgs` | project, immutable | `project` --1:M--> `agent_chat_msg` | One message in a thread. Immutable. |
| `context` | `contexts` | project | `project` --1:M--> `context` | A C4 context. Presentation and lifecycle only; content lives in versions. |
| `container` | `containers` | project | `project` --1:M--> `container` | A C4 container. |
| `component` | `components` | project | `project` --1:M--> `component` | A C4 component. |
| `code` | `code` | project | `project` --1:M--> `code` | A function, class, trait or enum, or a whole file kept as one node (kind module: a language Kodehub does not decompose). |
| `test` | `tests` | project | `project` --1:M--> `test` | An unversioned test. |
| `doc` | `docs` | project | `project` --1:M--> `doc` | A document: user documentation for a node, a release or the whole project. Content lives in its versions. |
| `doc_version` | `doc_versions` | project, immutable | `project` --1:M--> `doc_version` | One immutable revision of a document. |
| `release` | `releases` | project | `project` --1:M--> `release` | A release of a project: a manifest of exact node versions. |
| `context_version` | `context_versions` | project, immutable | `project` --1:M--> `context_version` | An immutable context version: its definition plus the exact child versions it holds. |
| `container_version` | `container_versions` | project, immutable | `project` --1:M--> `container_version` | An immutable container version. |
| `component_version` | `component_versions` | project, immutable | `project` --1:M--> `component_version` | An immutable component version. |
| `code_version` | `code_versions` | project, immutable | `project` --1:M--> `code_version` | An immutable code version. |
| `test_version` | `test_versions` | project, immutable | `project` --1:M--> `test_version` | An immutable test version. |
| `build` | `builds` | project, immutable | `project` --1:M--> `build` | A build artifact, keyed by closure hash. Bytes live in object storage. |
| `test_log` | `test_logs` | project, immutable | `project` --1:M--> `test_log` | One test execution or ad-hoc run, and its result. |
| `container_image` | `container_images` | project | `project` --1:M--> `container_image` | An image used to test, build or deploy. |
| `schedule` | `schedules` | project | `project` --1:M--> `schedule` | A recurring job: test cadence, backup. |
| `environment` | `environments` | project | `project` --1:M--> `environment` | A place a release is deployed to, or a group of them that shares rules (D-190). |
| `deploy_target` | `deploy_targets` | project | `project` --1:M--> `deploy_target` | A logical place code runs. |
| `deployer` | `deployers` | project | `project` --1:M--> `deployer` | The setup for one deploy target in one environment. |
| `deployment` | `deployments` | project | `project` --1:M--> `deployment` | One deployment of a release into an environment. Retryable. |
| `deploy_log` | `deploy_logs` | project, immutable | `project` --1:M--> `deploy_log` | One step or attempt of a deployment. Immutable. |
| `setting` | `settings` | system | — | A layered setting (application, user or org, project). |
| `session` | `sessions` | system | — | A signed-in browser session. |
| `token` | `tokens` | system | — | A personal, internal or agent-session access token, stored as a hash. |
| `agent_session` | `agent_sessions` | system | — | One agent process wrapped by the Kodehub CLI: its heartbeat and lease (H-10). |
| `lock` | `locks` | system | — | A lease on an identity node, held by an agent session (H-8). |
| `agent_guard` | `agent_guard` | system | — | The guardrail counters of one agent: calls and writes per minute, failed test rounds, and a suspension (H-23). |
| `rollback` | `rollbacks` | system | — | One rollback of an agent's work: what was put back, what was flagged for retest, what was reverted with it (H-19, H-20). |
| `oauth_client` | `oauth_clients` | system | — | A registered OAuth client of the remote MCP endpoint. |
| `oauth_code` | `oauth_codes` | system | — | A one-time OAuth authorization code. |
| `usage_record` | `usage` | system | — | Metering, by module (A6, F-5): the tokens of one model call, or the compute time of one piece of work this installation ran itself. |
| `notification` | `notifications` | system | — | A notice for the people of a project. |
| `schedule_trigger` | `schedule_triggers` | system | — | An event-driven schedule firing. |
| `moment` | `moments` | system | — | One saved moment of a project's history (D-186): what the release's root pointed at after one change to its tree, with when, who and what. Written with the change; the timeline reads any point in time from it. |
| `import_unit` | `import_staging` | system | — | A Git import's parsed unit while the import agent maps it. |
| `agent_task` | `agent_tasks` | system | — | One step handed to one of Kodehub's own agents: taken and answered through the API with the task's own token, then removed (F-2). |
| `ops_action` | `ops_actions` | system | — | One action of the orchestration agent, one of the six of O-12, with its parameters and outcome. Every action is logged. |
| `git_sync_state` | `git_sync` | system | — | What the hub remembers of a project's Git repository: the commits the CLI pushed, how far it has read, when the timer last ran (C-19). |
| `ontology_node_type` | `ontology_node_types` | system | — | A node type of this ontology (N-1). |
| `ontology_edge_type` | `ontology_edge_types` | system | — | An edge type of this ontology (N-1). |

### Properties

Rules: `req` required, `fill` saved default, `inh` inherited, `opt` optional, `sys` set by Kodehub. "A10.2 name" is the name the build spec gives a property that is stored under another name (D-083); "added" marks a property the build spec does not list.

#### `cluster` (collection `meta`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `name` | text | `req` |  | The installation's name. |
| `defaults` | document | `opt` |  | Installation-wide defaults for inh properties, keyed by property name. |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `hub` (collection `hubs`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `kind` | enum orgs\|users\|remote_agents\|projects\|work_queue\|audit_logs | `req` |  | The kind of singular node it holds. Fixed at creation. |
| `name` | text | `req` |  | The top hub of a kind is named after the kind. Others are free text, such as sales. |
| `description` | text | `opt` |  |  |
| `defaults` | document | `opt` |  | Values for the members' inh properties. Validated against the member kind's ontology; no other keys are allowed. |
| `member_count` | integer | `sys` |  | A maintained counter. Not an edge count to scan. |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `project` (collection `projects`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `name` | text | `req` |  |  |
| `description` | text | `opt` |  |  |
| `owner` | ref orgs\|users | `opt` |  | Whose credentials and settings layers apply. A10.2 says req: the API always sets it; a project made before the first user exists gets that user as its owner (D-083). |
| `default_release` | ref releases | `fill` | computed just after creation | The newest open release. |
| `color` | color | `inh` |  | Its hub chain, then the owner, then the cluster. |
| `last_opened_at` | time | `sys` |  | added |
| `template` | ref templates | `opt` |  | added. Set on a template's own project (D-184): it holds the template's subtree and its versions, and is never listed among projects. |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `template` (collection `templates`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `title` | text | `req` |  |  |
| `description` | text | `opt` |  |  |
| `owner` | ref orgs\|users | `req` |  | My template (a user) or my organization's template (an org). |
| `level` | enum context\|container\|component\|code | `req` |  | The level of its root. |
| `project` | ref projects | `req` |  | The template's own project. |
| `root` | ref | `req` |  | The root node in that project. |
| `allow_link` | boolean | `req` |  | Other projects may link to it: they use it as it is, and pick up its new versions when they follow the current one. |
| `allow_clone` | boolean | `req` |  | Other projects may copy it: its code and configuration become theirs. |
| `source_project` | ref projects | `opt` |  | Where it was saved from. |
| `source_node` | ref | `opt` |  |  |
| `items` | list | `opt` |  | What it holds, for the preview and the duplicate checks: [{id, level, label, kind, parent, hash}]. |
| `edges` | list | `opt` |  | The lines between its items, for the preview: [{source, target, kind}]. |
| `search_text` | text | `opt` |  | Names, descriptions, signatures and code, for text search. |
| `embeddings` | document | `opt` |  | Its vector for each embedding model it was embedded with, keyed by model id. |
| `versions` | list | `opt` |  | Its versions, newest first: [{label, release, at}]. |
| `uses` | document | `opt` |  | How often projects linked and cloned it: {links, clones}. |
| `updated_at` | time | `sys` |  | added |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `org` (collection `orgs`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `name` | text | `req` |  |  |
| `slug` | text | `fill` | slug of `name` | Derived from name. |
| `color` | color | `inh` |  | Its hub chain, then the cluster. |
| `archived` | boolean | `fill` | `false` | added. An archived org is hidden and takes no new projects. |
| `archived_at` | time | `sys` |  | added |
| `archived_by` | ref | `sys` |  | added |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `user` (collection `users`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `username` | text | `req` |  | A10.2 name: `name`. Unique login name. |
| `display_name` | text | `fill` | copied from `username` | Copied from the login name. |
| `email` | text | `opt` |  |  |
| `disabled` | boolean | `fill` | `false` | A10.2 name: `status`. Stored as a boolean: false is status active, true is status disabled. |
| `time_zone` | text | `inh` |  | Its hub chain, then the cluster. |
| `tutorial_mode` | boolean | `inh` |  | added. The web application explains every term at once on hover. Its hub chain, then the cluster; none set means off. |
| `hover_help_delay` | integer | `inh` |  | added. Milliseconds the pointer rests before help appears; -1 never. Its hub chain, then the cluster; none set means 2000 (250 in tutorial mode). |
| `kind` | enum human | `fill` | `"human"` | added |
| `is_admin` | boolean | `fill` | `false` | added. The first user is the system admin. |
| `password_hash` | text | `sys` |  | added. Argon2 hash. Never returned by the API. |
| `default_project` | ref projects | `opt` |  | added. The project the user opens first. |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `remote_agent` (collection `remote_agents`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `username` | text | `req` |  | A10.2 name: `name` |
| `profile` | ref | `opt` |  | Signed, versioned public agent profile. |
| `disabled` | boolean | `fill` | `false` | A10.2 name: `status`. Stored as a boolean: false is status active, true is status disabled. |
| `last_seen_at` | time | `sys` |  |  |
| `rate_limit` | integer | `inh` |  | Its hub chain, then the cluster. Requests per minute. |
| `service_account` | text | `opt` |  | added. The Kubernetes service account a CLI inside the cluster signs in as (system:serviceaccount:<namespace>:<name>), when it has one (C-25). |
| `worker` | boolean | `fill` | `false` | added. True for a worker or CI identity: it may take build and test work and report formal results (O-8). Never set on a coding agent. |
| `display_name` | text | `fill` | copied from `username` | added |
| `kind` | enum agent | `fill` | `"agent"` | added |
| `is_admin` | boolean | `fill` | `false` | added |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `secret` (collection `secrets`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `label` | text | `req` |  |  |
| `kind` | enum api_key\|subscription_token\|git_token\|deploy_key | `req` |  | llm key kinds (api_key, subscription_token), git_token, cloud and deploy keys. A10.2 lists llm_key, cloud_key, git_token, deploy_key; the stored names are the credential kinds of the settings layer. |
| `ciphertext` | bytes | `sys` |  | Never returned by the API. |
| `expires_at` | time | `opt` |  |  |
| `nonce` | bytes | `sys` |  | added |
| `fingerprint` | text | `sys` |  | added. Last characters, for recognition. |
| `provider` | text | `sys` |  | added |
| `scope` | text | `sys` |  | added. The layer it belongs to (user, org or project id). |
| `project` | ref projects | `opt` |  | added. Set on a project-scoped secret. |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `work_item` (collection `work_items`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `req` |  |  |
| `title` | text | `fill` | computed at creation | A10.2 says req; when left out it is the work's kind and target, saved (D-083). |
| `state` | text | `fill` | `"queued"` | queued, claimed, in_review (handed in by a CLI-wrapped agent, waiting for the hub's review and tests), waiting_human, blocked, done, failed, cancelled or absorbed. A10.2 lists queued, claimed, negotiating, in_progress, in_review, accepted, rejected, withdrawn; the stages of the work itself are in proposal.state (D-083). |
| `priority` | number | `fill` | `50` | Score from the decision model; static rules if none. |
| `intent` | document | `opt` |  | What the work declared it will change; also written as intends_changes edges. A10.2 types it as a list of node refs. |
| `owner` | text | `sys` |  | A10.2 name: `claimed_by`. Set by the claim-and-lease protocol. |
| `lease_expires` | time | `sys` |  | A10.2 name: `lease_expires_at`. Extended by heartbeat. |
| `plan` | text | `opt` |  | The plan as text (its summary when it is structured); the whole plan is in proposal. |
| `change_log` | text | `opt` |  | What was decided and why, written when the work is finished. |
| `review_findings` | list | `opt` |  | Every finding of every review round; the rounds themselves are in proposal. |
| `test_results` | list | `opt` |  | The results of the last test round of the work. |
| `agent_type` | text | `req` |  | added. What runs it: an agent type or a container type. |
| `kind` | text | `fill` | `""` | added. Free label of the work (implement, fix_failure, plan_context, …). |
| `target` | ref | `opt` |  | added. The node the work is about. |
| `task` | any | `opt` |  | added. The original task (instructions, context references). |
| `failing_tests` | list | `fill` | `[]` | added |
| `depends_on` | list | `fill` | `[]` | added. Work items that must be done first. |
| `requested_by` | text | `opt` |  | added |
| `history` | list | `fill` | `[]` | added. Change-log history carried from earlier attempts. |
| `retry_count` | integer | `fill` | `0` | added |
| `retry_of` | text | `opt` |  | added |
| `release` | ref releases | `opt` |  | added. The open release the accepted changes go into (also the has_work_item edge). |
| `combined_with` | list | `fill` | `[]` | added |
| `proposal` | document | `opt` |  | added. The proposal the work carries: plan, candidate versions, change log, review findings, test results (D-058). |
| `result` | any | `opt` |  | added |
| `attempts` | integer | `sys` |  | added |
| `claimed_at` | time | `sys` |  | added |
| `done_at` | time | `sys` |  | added |
| `done_with` | text | `sys` |  | added |
| `failure` | text | `sys` |  | added |
| `blocked_reason` | text | `sys` |  | added |
| `cancelled_by` | text | `sys` |  | added |
| `escalated_to` | text | `sys` |  | added |
| `absorbed_into` | text | `sys` |  | added |
| `negotiation` | text | `sys` |  | added. The agent_chats thread that negotiated an overlap. |
| `acceptance_tests` | list | `fill` | `[]` | added. The tests, requirements or use cases that decide the work is done (H-6). Checked when the item is queued through the API. |
| `flagged_by` | text | `sys` |  | added. Who flagged the target node, for an item a flag queued (H-7). |
| `next_level_item` | text | `sys` |  | added. The follow-up item that asks for the next level of testing of what this item changed (H-15). |
| `submitted_by` | text | `sys` |  | added. The agent session that handed the work in. |
| `agent_test_reports` | list | `sys` |  | added. Test results the agent reported. Not formal: the hub's own runs decide acceptance. |
| `worker_plan` | any | `sys` |  | added. What a worker was handed when it claimed a test run: the bundles (by closure hash) and their tests (O-4). |
| `hub_run` | boolean | `sys` |  | added. Set when this installation's own dispatcher or worker claimed the work: its compute time is then metered under its module (F-5). |
| `rolled_back` | any | `sys` |  | added. Set when the accepted work was rolled back: by whom, when, and the rollback record (H-19). |
| `based_on_release` | text | `sys` |  | added. For a change found in Git: the label of the exact release it was made against (C-20). |
| `git` | any | `sys` |  | added. For a change found in Git: the commit, its author and message, the repository and branch. |
| `updated_at` | time | `sys` |  | added |
| `created_at` | time | `sys` |  | added |
| `created_by` | ref | `sys` |  | added |

#### `audit_log` (collection `audit_log`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `actor` | ref | `sys` |  |  |
| `on_behalf_of` | ref | `sys` |  | Set when a remote agent acts for a user or org. |
| `project` | ref projects | `sys` |  |  |
| `action` | text | `sys` |  |  |
| `target` | ref | `sys` |  |  |
| `at` | time | `sys` |  |  |
| `actor_class` | text | `sys` |  | added. human, external_agent or containerized_agent (also what the hub does on its own: an acceptance by `internal/orchestrator`, a document by `agents/<project>.documentation`; D-131). |
| `token` | text | `sys` |  | added. The id of the token used (never the token). |
| `status` | integer | `sys` |  | added. The HTTP status of the action. |
| `detail` | document | `sys` |  | added |

#### `philosophy` (collection `philosophy`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `text` | text | `req` |  |  |
| `history` | list | `sys` |  | Earlier texts. |
| `title` | text | `opt` |  | added |
| `revision` | integer | `sys` |  | added |
| `raw_transcript` | text | `opt` |  | added |
| `updated_at` | time | `sys` |  | added |
| `updated_by` | ref | `sys` |  | added |

#### `requirement` (collection `requirements`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `title` | text | `req` |  |  |
| `kind` | enum business\|technical\|decision\|performance | `fill` | `"technical"` |  |
| `tags` | list of text | `opt` |  | Display grouping. |
| `state` | text | `fill` | `"proposed"` | proposed, accepted, rejected or retired. |
| `statement` | text | `opt` |  | added. The current revision's statement (a read copy of the newest accepted version). |
| `intent` | text | `opt` |  | added |
| `constraints` | list | `opt` |  | added |
| `examples` | list | `opt` |  | added |
| `edge_cases` | list | `opt` |  | added |
| `out_of_scope` | list | `opt` |  | added |
| `rationale` | text | `opt` |  | added. Used when kind is decision. |
| `alternatives` | list | `opt` |  | added. Used when kind is decision. |
| `made_by` | text | `opt` |  | added. Used when kind is decision. |
| `at_risk` | boolean | `sys` |  | added |
| `revision` | integer | `sys` |  | added |
| `covered_revision` | integer | `sys` |  | added |
| `updated_at` | time | `sys` |  | added |
| `updated_by` | ref | `sys` |  | added |

#### `requirement_version` (collection `requirement_versions`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `content` | document | `req` |  | A10.2 name: `text`. The revision's full anatomy (statement, intent, constraints, examples, …). A10.2 names it text. |
| `rationale` | text | `opt` |  | Used when kind is decision; also why a proposed revision was proposed. |
| `alternatives` | text | `opt` |  | Used when kind is decision. |
| `state` | text | `fill` | `"candidate"` | candidate, accepted or discarded (A10.2); a revision awaiting a human decision is proposed, then approved or rejected. |
| `work_item` | ref | `sys` |  |  |
| `requirement` | ref requirements | `sys` |  | added |
| `revision` | integer | `sys` |  | added |
| `content_hash` | hash | `sys` |  | added |
| `proposal` | document | `opt` |  | added. Who proposed the revision and why, while it awaits a decision. |
| `decided_at` | time | `sys` |  | added |
| `decided_by` | ref | `sys` |  | added |
| `note` | text | `opt` |  | added |

#### `use_case` (collection `use_cases`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `name` | text | `req` |  | A10.2 name: `title` |
| `description` | text | `req` |  | A10.2 name: `steps`. The steps of the scenario. |
| `state` | text | `fill` | `"draft"` | draft, checking, live or retired. |
| `check` | document | `sys` |  | added. The result of the last check that every linked test passed. |
| `state_changed_at` | time | `sys` |  | added |
| `state_changed_by` | ref | `sys` |  | added |

#### `agent` (collection `agents`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `name` | text | `req` |  | For example coder. |
| `prompt` | text | `opt` |  | A10.2 name: `start_prompt`. The start-up prompt. When left out, the built-in prompt named by prompt_file is used. |
| `permissions` | list | `req` |  | A10.2 name: `allowed_actions`. What the agent may do. |
| `model` | text | `inh` |  | Project, then organization, then user model settings (the agent_model setting). |
| `backend` | text | `opt` |  | added. The agent runtime for this type (claude_code, api or recorded); empty uses the agent_backend setting (the agent default). |
| `credential` | text | `opt` |  | added. The name of the model credential (login) this type uses; empty uses the default one. |
| `prompt_file` | text | `opt` |  | added. The built-in prompt file. |
| `builtin` | boolean | `fill` | `false` | added |
| `description` | text | `opt` |  | added |
| `tool_role` | text | `opt` |  | added. The tool set the agent gets (coder, reviewer, tester, orchestrator). |
| `updated_at` | time | `sys` |  | added |
| `updated_by` | ref | `sys` |  | added |

#### `agent_chat` (collection `agent_chats`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `title` | text | `opt` |  | A10.2 name: `topic` |
| `state` | text | `fill` | `"open"` | open or resolved (A10.2); a negotiation ends decided, agreed or deadlocked. |
| `kind` | text | `opt` |  | added. negotiation or chat. |
| `items` | list | `opt` |  | added. The work items a negotiation is between. |
| `overlap` | number | `sys` |  | added |
| `threshold` | number | `sys` |  | added |
| `shared_nodes` | list | `sys` |  | added |
| `decision` | text | `sys` |  | added. The outcome of a negotiation. |
| `survivor` | text | `sys` |  | added |
| `architect` | text | `sys` |  | added |
| `rounds` | integer | `sys` |  | added |
| `node` | text | `sys` |  | added. The node a lock negotiation is about (H-11). |
| `parties` | document | `sys` |  | added. The two sides of a lock negotiation: a is the holder, b the agent that asked; each with session, agent, work item and priority. |
| `wanted` | document | `sys` |  | added. The outcome each side asked for in the current round. |
| `recommended` | text | `sys` |  | added. The outcome the decision model picked (H-13). |
| `outcome` | text | `sys` |  | added. The outcome that applies: a_absorbs_b, b_absorbs_a, independent_then_merge, a_then_b or b_then_a (H-12). |
| `decided_by` | text | `sys` |  | added. agreement, or default (two rounds passed: the higher priority goes first). |
| `effects` | any | `sys` |  | added. What the outcome changed: locks handed over, items sequenced or absorbed, the merge item. |
| `end_state` | any | `sys` |  | added |

#### `agent_chat_msg` (collection `agent_chat_msgs`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `text` | text | `req` |  |  |
| `created_at` | time | `sys` |  | A10.2 name: `at` |
| `by` | text | `opt` |  | added. Who wrote it (also the authored edge). |
| `chat` | ref agent_chats | `opt` |  | added. Its thread (also the has_message edge). |
| `data` | document | `opt` |  | added |

#### `context` (collection `contexts`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `title` | text | `req` |  | A10.2 name: `name` |
| `description` | text | `opt` |  |  |
| `color` | color | `inh` |  | Project, then global. |
| `lifecycle` | text | `opt` |  | A10.2 name: `state`. planned, in_build, ready_for_test or live while it is being built; computed from its children when not stored. A10.2 lists active, retired. |
| `name` | text | `opt` |  | added. The short name an agent planned it under. |
| `technology` | text | `opt` |  | added |
| `tags` | list | `opt` |  | added |
| `attributes` | document | `opt` |  | added |
| `interface` | any | `opt` |  | added |
| `container_spec` | any | `opt` |  | added |
| `planned_by` | text | `opt` |  | added |
| `planned_parent` | text | `opt` |  | added |
| `approval` | text | `opt` |  | added. Set while a proposed context awaits a human decision. |
| `approval_rationale` | text | `opt` |  | added |
| `requested_by` | text | `opt` |  | added |
| `decided_at` | time | `sys` |  | added |
| `decided_by` | ref | `sys` |  | added |
| `note` | text | `opt` |  | added |
| `updated_at` | time | `sys` |  | added |
| `expires_at` | time | `opt` |  | added. A person set it to expire then (D-182); it takes effect the first time the graph is read after. |
| `expires_by` | ref | `sys` |  | added |
| `expired_at` | time | `sys` |  | added. When it expired: it left the open release with everything beneath it; earlier releases keep it (D-182). |
| `expired_by` | ref | `sys` |  | added |
| `expired_release` | ref | `sys` |  | added. The open release it left. |
| `expired_with` | ref | `sys` |  | added. Set on what went along when a node above it expired. |
| `from_template` | document | `opt` |  | added. Where a node from a template came from: {template, version, node}; for a linked one also {linked: true, link, root} (D-184, D-185). |

#### `container` (collection `containers`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `title` | text | `req` |  | A10.2 name: `name` |
| `description` | text | `opt` |  |  |
| `color` | color | `inh` |  | Parent context. |
| `lifecycle` | text | `opt` |  | A10.2 name: `state`. As on a context. |
| `language` | enum rust\|python | `inh` |  | added. The default language of its components. |
| `build_targets` | list of text | `inh` |  | added. The platforms its components are built for (H-28). |
| `name` | text | `opt` |  | added |
| `technology` | text | `opt` |  | added |
| `tags` | list | `opt` |  | added |
| `attributes` | document | `opt` |  | added |
| `interface` | any | `opt` |  | added |
| `container_spec` | any | `opt` |  | added |
| `planned_by` | text | `opt` |  | added |
| `planned_parent` | text | `opt` |  | added |
| `approval` | text | `opt` |  | added |
| `approval_rationale` | text | `opt` |  | added |
| `requested_by` | text | `opt` |  | added |
| `decided_at` | time | `sys` |  | added |
| `decided_by` | ref | `sys` |  | added |
| `note` | text | `opt` |  | added |
| `updated_at` | time | `sys` |  | added |
| `expires_at` | time | `opt` |  | added. A person set it to expire then (D-182); it takes effect the first time the graph is read after. |
| `expires_by` | ref | `sys` |  | added |
| `expired_at` | time | `sys` |  | added. When it expired: it left the open release with everything beneath it; earlier releases keep it (D-182). |
| `expired_by` | ref | `sys` |  | added |
| `expired_release` | ref | `sys` |  | added. The open release it left. |
| `expired_with` | ref | `sys` |  | added. Set on what went along when a node above it expired. |
| `from_template` | document | `opt` |  | added. Where a node from a template came from: {template, version, node}; for a linked one also {linked: true, link, root} (D-184, D-185). |

#### `component` (collection `components`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `title` | text | `req` |  | A10.2 name: `name` |
| `description` | text | `opt` |  |  |
| `color` | color | `inh` |  | Parent container. |
| `language` | enum rust\|python | `inh` |  | Parent container's default language. |
| `build_targets` | list of text | `inh` |  | Parent container's targets. Empty for interpreted components. A10.2 types it as deploy target refs; the values are platform names (D-080). |
| `lifecycle` | text | `opt` |  | A10.2 name: `state`. As on a context. |
| `name` | text | `opt` |  | added |
| `technology` | text | `opt` |  | added |
| `tags` | list | `opt` |  | added |
| `attributes` | document | `opt` |  | added |
| `interface` | any | `opt` |  | added |
| `container_spec` | any | `opt` |  | added |
| `planned_by` | text | `opt` |  | added |
| `planned_parent` | text | `opt` |  | added |
| `approval` | text | `opt` |  | added |
| `approval_rationale` | text | `opt` |  | added |
| `requested_by` | text | `opt` |  | added |
| `decided_at` | time | `sys` |  | added |
| `decided_by` | ref | `sys` |  | added |
| `note` | text | `opt` |  | added |
| `updated_at` | time | `sys` |  | added |
| `expires_at` | time | `opt` |  | added. A person set it to expire then (D-182); it takes effect the first time the graph is read after. |
| `expires_by` | ref | `sys` |  | added |
| `expired_at` | time | `sys` |  | added. When it expired: it left the open release with everything beneath it; earlier releases keep it (D-182). |
| `expired_by` | ref | `sys` |  | added |
| `expired_release` | ref | `sys` |  | added. The open release it left. |
| `expired_with` | ref | `sys` |  | added. Set on what went along when a node above it expired. |
| `from_template` | document | `opt` |  | added. Where a node from a template came from: {template, version, node}; for a linked one also {linked: true, link, root} (D-184, D-185). |

#### `code` (collection `code`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `display_name` | text | `req` |  | A10.2 name: `name` |
| `kind` | enum function\|class\|trait\|enum\|module | `req` |  |  |
| `language` | enum rust\|python\|typescript\|javascript\|shell\|yaml\|toml\|json\|css\|html\|dockerfile\|makefile\|sql\|text | `inh` |  | Parent component. Rust and Python are decomposed into functions and types; every other language is kept as whole files. |
| `public_name` | text | `opt` |  | Render projection. |
| `namespace` | text | `opt` |  |  |
| `lifecycle` | text | `opt` |  | A10.2 name: `state`. As on a context. |
| `visibility` | enum public\|internal | `fill` | `"public"` | added |
| `tags` | list | `opt` |  | added |
| `description` | text | `opt` |  | added |
| `work_item` | ref | `sys` |  | added. The work item that added the node. |
| `expires_at` | time | `opt` |  | added. A person set it to expire then (D-182); it takes effect the first time the graph is read after. |
| `expires_by` | ref | `sys` |  | added |
| `expired_at` | time | `sys` |  | added. When it expired: it left the open release with everything beneath it; earlier releases keep it (D-182). |
| `expired_by` | ref | `sys` |  | added |
| `expired_release` | ref | `sys` |  | added. The open release it left. |
| `expired_with` | ref | `sys` |  | added. Set on what went along when a node above it expired. |
| `from_template` | document | `opt` |  | added. Where a node from a template came from: {template, version, node}; for a linked one also {linked: true, link, root} (D-184, D-185). |

#### `test` (collection `tests`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `display_name` | text | `req` |  | A10.2 name: `name` |
| `level` | enum unit\|component\|container\|context\|use_case | `opt` |  | A10.2 says req. Not stored today: the level is where the test hangs (tested_with, contains) (D-083). |
| `lifecycle` | text | `opt` |  | A10.2 name: `state` |
| `kind` | enum test | `fill` | `"test"` | added |
| `language` | enum rust\|python\|shell | `inh` |  | added |
| `visibility` | enum public\|internal | `fill` | `"public"` | added |
| `tags` | list | `opt` |  | added |
| `description` | text | `opt` |  | added |
| `work_item` | ref | `sys` |  | added |
| `origin` | enum requirement\|bug | `opt` |  | added. bug when a reported bug made it (review 17.1, D-178): the test stays required in every later release until a human retires it. |
| `bug` | document | `opt` |  | added. The report a bug test reproduces: title, report, the node it was seen on, who reported it, when, and the work item that wrote the test. |
| `validity` | document | `sys` |  | added. The test review agent's latest verdict (review 17.2): valid, obsolete or unsure, why, by whom, when; an obsolete verdict waits for a human (approval pending, approved or rejected). |
| `retired_at` | time | `sys` |  | added. When a human retired it: it left the open release and runs no more. |
| `from_template` | document | `opt` |  | added. Where a node from a template came from: {template, version, node}; for a linked one also {linked: true, link, root} (D-184, D-185). |

#### `doc` (collection `docs`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `kind` | enum readme\|node_doc\|release_doc | `req` |  | readme for the project, release_doc for a release, node_doc otherwise. |
| `title` | text | `fill` | computed just after creation | Copied from the thing it documents. |
| `state` | enum active\|retired | `fill` | `"active"` |  |
| `node` | ref | `sys` |  | added. The node, release or project it documents (also the documents edge). The key is derived from it, so a node has one document. |
| `current` | ref doc_versions | `sys` |  | added. Its current revision: the newest accepted one. A read by key needs no walk (DOC-9). |
| `rendered` | document | `sys` |  | added. Cache of the current revision: its sanitised HTML with who wrote it, when, and against which version. Replaced whenever a revision becomes current. |
| `frozen` | boolean | `sys` |  | added. True once the release it documents is frozen: it takes no more revisions (DOC-3). |
| `updated_at` | time | `sys` |  | added |

#### `doc_version` (collection `doc_versions`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `body` | markdown | `req` |  | Brief by default. |
| `written_against` | ref | `sys` |  | The exact version of the documented node it was written from. |
| `written_by` | ref | `sys` |  | The documentation agent, a coding agent, or a human. |
| `content_hash` | hash | `sys` |  | Key. |
| `doc` | ref docs | `sys` |  | added. The document it is a revision of. |
| `human` | boolean | `sys` |  | added. True when a person wrote it. The documentation agent never replaces such a revision; it proposes on top (C6.5). |
| `work_item` | ref | `sys` |  | added. The work item whose change it describes. |
| `reason` | text | `sys` |  | added. Why it was written: the work item's change log, as the documentation agent was given it. |
| `pins` | document | `sys` |  | added. Only on the revision written when a release is frozen: documented node to the exact revision the release shows (DOC-15). |

#### `release` (collection `releases`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `name` | text | `opt` |  | A human name. |
| `major` | integer | `fill` | computed at creation | Previous release's major. |
| `minor` | integer | `fill` | computed at creation | Previous release's minor. |
| `patch` | integer | `fill` | computed at creation | Previous release's patch plus one. |
| `prerelease` | text | `opt` |  | Such as beta.1. Orders before the plain number. |
| `build_metadata` | text | `opt` |  | Such as win. Ignored when ordering. |
| `label` | text | `sys` |  | Computed: major.minor.patch, plus prerelease and build metadata. |
| `root_hash` | hash | `sys` |  | Merkle-style hash of everything in the release. |
| `state` | enum open\|frozen | `fill` | `"open"` | An open release whose tests have not all passed is the candidate release. |
| `frozen_at` | time | `sys` |  | Set on the first deployment beyond the lowest environment. |
| `frozen_by` | text | `sys` |  | added |
| `frozen_reason` | text | `sys` |  | added |
| `number` | integer | `sys` |  | added. Creation sequence; the key is r<number>. |
| `tree_rev` | integer | `sys` |  | added. The compare-and-set revision of the tree. |
| `based_on` | ref releases | `sys` |  | added. The release it started from (also the based_on edge). |
| `hotfix_of` | ref releases | `sys` |  | added |
| `addresses` | list | `opt` |  | added. The requirements and bugs this release is to address (UI review 15.2). |
| `promotion` | document | `opt` |  | added. When it becomes a release candidate and who approves it: {passing_runs, approver}. |
| `approved_by` | text | `sys` |  | added. Who approved it as released. |
| `approved_at` | time | `sys` |  | added |
| `updated_at` | time | `sys` |  | added |
| `updated_by` | ref | `sys` |  | added |
| `templates` | any | `opt` |  | added. The linked templates that went out in this release when it was frozen: [{template, title, version, release}] (D-185). |

#### `context_version` (collection `context_versions`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `definition` | document | `req` |  |  |
| `content_hash` | hash | `sys` |  | Hash of the definition. |
| `tree_hash` | hash | `sys` |  | Also covers the sorted ids of the children. |
| `work_item` | ref | `sys` |  |  |
| `node` | ref contexts | `sys` |  | added. The node it is a version of. |
| `children` | list | `sys` |  | added. The ids of its child versions (also contains edges). |

#### `container_version` (collection `container_versions`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `definition` | document | `req` |  |  |
| `content_hash` | hash | `sys` |  | Hash of the definition. |
| `tree_hash` | hash | `sys` |  | Also covers the sorted ids of the children. |
| `work_item` | ref | `sys` |  |  |
| `node` | ref containers | `sys` |  | added |
| `children` | list | `sys` |  | added |

#### `component_version` (collection `component_versions`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `definition` | document | `req` |  |  |
| `content_hash` | hash | `sys` |  | Hash of the definition. |
| `tree_hash` | hash | `sys` |  | Also covers the sorted ids of the children. |
| `work_item` | ref | `sys` |  |  |
| `node` | ref components | `sys` |  | added |
| `children` | list | `sys` |  | added |

#### `code_version` (collection `code_versions`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `signature` | text | `req` |  |  |
| `body` | text | `req` |  | Empty when body_ref is set. |
| `attributes` | document | `opt` |  |  |
| `content_hash` | hash | `sys` |  | Key. Hash of canonical content. |
| `work_item` | ref | `sys` |  |  |
| `body_ref` | document | `sys` |  | added. A body larger than the project's source_inline_max_bytes lives in object storage: {hash, location, size} (H-3). |
| `kind` | text | `sys` |  | added |
| `language` | text | `sys` |  | added |
| `node` | ref code | `sys` |  | added |

#### `test_version` (collection `test_versions`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `body` | text | `req` |  | Empty when body_ref is set. |
| `content_hash` | hash | `sys` |  | Key. |
| `work_item` | ref | `sys` |  |  |
| `body_ref` | document | `sys` |  | added. As on code_version (H-3). |
| `signature` | text | `opt` |  | added |
| `attributes` | document | `opt` |  | added |
| `kind` | text | `sys` |  | added |
| `language` | text | `sys` |  | added |
| `node` | ref tests | `sys` |  | added |

#### `build` (collection `builds`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `closure_hash` | hash | `sys` |  | Key. |
| `platform` | text | `opt` |  | Set when the component has build targets, such as macos, linux, windows. |
| `storage_key` | text | `sys` |  | A10.2 name: `object_ref` |
| `size_bytes` | integer | `sys` |  |  |
| `built_at` | time | `sys` |  | added |
| `status` | text | `sys` |  | added |
| `path` | text | `sys` |  | added. Where the artifact is in the local build cache. |
| `target` | text | `sys` |  | added. The kind of artifact (rust-lib, rust-test, python-pkg, …). |
| `duration_ms` | integer | `sys` |  | added |
| `tests` | integer | `sys` |  | added |
| `toolchain` | text | `sys` |  | added |
| `worker` | text | `sys` |  | added. The authenticated identity of the worker that built it (O-8). |
| `worker_name` | text | `sys` |  | added |

#### `test_log` (collection `test_logs`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `kind` | enum test\|run | `req` |  |  |
| `platform` | text | `opt` |  | The operating system the test ran on. Always set on a test result: the platform of the worker that ran it, or the one an outside worker reported. |
| `status` | text | `sys` |  | pass, fail or error (A10.2 lists passed, failed, error). |
| `output` | text | `sys` |  |  |
| `duration_ms` | number | `sys` |  |  |
| `ran_at` | time | `sys` |  |  |
| `closure_hash` | hash | `sys` |  | added |
| `test` | ref | `sys` |  | added |
| `test_name` | text | `sys` |  | added |
| `test_version` | ref | `sys` |  | added |
| `work_item` | ref | `sys` |  | added |
| `formal` | boolean | `sys` |  | added |
| `run_by` | text | `sys` |  | added |
| `scope` | text | `sys` |  | added |
| `bundle` | text | `sys` |  | added |
| `release` | any | `sys` |  | added |
| `symbol` | text | `sys` |  | added |
| `display_name` | text | `sys` |  | added |
| `version` | text | `sys` |  | added |
| `args` | any | `sys` |  | added |
| `result` | any | `sys` |  | added |
| `ok` | boolean | `sys` |  | added |
| `stdout` | text | `sys` |  | added |
| `stderr` | text | `sys` |  | added |
| `exit_code` | integer | `sys` |  | added |
| `timed_out` | boolean | `sys` |  | added |
| `cache_hit` | boolean | `sys` |  | added |
| `build_ms` | number | `sys` |  | added |
| `exec_ms` | number | `sys` |  | added |
| `environment` | text | `sys` |  | added |
| `worker` | text | `sys` |  | added. The authenticated identity that ran the test and reported it: a worker, a CI token or the hub's own runner (O-8). |
| `worker_name` | text | `sys` |  | added |
| `external` | boolean | `sys` |  | added. True when the result was reported from outside a work item the hub handed out (a customer's CI, a Mac). |
| `carried_from` | text | `opt` |  | added. The template's own result this one was taken over from, when the test came in with a template unchanged (D-185). `ran_at` is when it ran there. |

#### `container_image` (collection `container_images`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `name` | text | `req` |  | For example test_rust. |
| `image` | text | `req` |  |  |
| `purpose` | enum test\|build\|deploy | `req` |  |  |
| `description` | text | `opt` |  | added |
| `layers` | list | `opt` |  | added |
| `requires` | list | `opt` |  | added |
| `source` | text | `opt` |  | added. default or custom. |
| `updated_at` | time | `sys` |  | added |
| `updated_by` | ref | `sys` |  | added |

#### `schedule` (collection `schedules`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `action` | text | `req` |  | A10.2 name: `kind`. test_run or backup (A10.2 lists test, backup, git_export, sweep; the Git sync is run by the CLI and has no hub schedule, D-116). |
| `interval_secs` | integer | `req` |  | A10.2 name: `every_minutes`. Stored in seconds. |
| `enabled` | boolean | `fill` | `true` |  |
| `target` | ref | `opt` |  | added. What it acts on (also the targets edge). |
| `level` | text | `opt` |  | added. project, context, container, component, code or backup. |
| `always` | boolean | `opt` |  | added. Runs even when nothing changed. |
| `task` | any | `opt` |  | added |
| `source` | text | `opt` |  | added. default or the setting it came from. |
| `next_due` | time | `sys` |  | added |
| `last_run` | time | `sys` |  | added |
| `last_work_item` | text | `sys` |  | added |
| `runs` | integer | `sys` |  | added |
| `skipped` | integer | `sys` |  | added. Times a due run was not queued because the last one still waited unclaimed. |
| `waiting_since` | time | `sys` |  | added. Since when the last run has waited for a worker. |
| `owner` | text | `sys` |  | added. The scheduler replica holding the lease. |
| `lease_expires` | time | `sys` |  | added |
| `disabled_reason` | text | `sys` |  | added |
| `updated_at` | time | `sys` |  | added |

#### `environment` (collection `environments`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `name` | text | `req` |  | Any name, unique in the project. |
| `order` | integer | `req` |  | A10.2 name: `rank`. Its place in the list; a group comes before what is in it. |
| `requires_human_approval` | boolean | `fill` | `false` | A10.2 name: `requires_approval`. Whether a person signs off each deployment into it. |
| `max_releases` | integer | `opt` |  | added. How many releases may run in it at once (hard rule 5). Of one environment, never of a group. |
| `config` | document | `opt` |  | added |
| `group` | boolean | `opt` |  | added. It is a group: its members are what a release is deployed to. |
| `setup` | document | `opt` |  | added. Its entry of the `environments` setting: its group, promotion edges, order, what must succeed, scripts. |
| `proposed_scripts` | document | `opt` |  | added. Scripts an agent wrote, by step, until a person uses or discards them. |

#### `deploy_target` (collection `deploy_targets`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `name` | text | `req` |  | For example aws. |
| `platform` | text | `opt` |  | Operating system, when the target is a platform. |
| `description` | text | `opt` |  | added |

#### `deployer` (collection `deployers`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `namespace` | text | `req` |  | A10.2 name: `endpoint`. Where it deploys to: in the pilot, a Kubernetes namespace. |
| `image` | ref | `req` |  | not stored: the `runs` edge |
| `secret` | ref | `opt` |  | not stored: the `secures` edge |
| `name` | text | `opt` |  | added |
| `environment` | text | `opt` |  | added. Its environment (also the has_deployer edge). |
| `target` | text | `opt` |  | added. Its deploy target (also the has_deployer edge). |
| `kind` | text | `opt` |  | added. k8s_namespace (the environment's namespace in this cluster) or customer_target (a place the customer names, F-7). |
| `address` | text | `opt` |  | added. For customer_target: where the release is delivered. The credential for it is a secret (kind deploy_key), never stored here. |

#### `deployment` (collection `deployments`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `state` | text | `fill` | `"pending"` | pending, awaiting_approval, waiting_for_machine, running, succeeded or failed. |
| `attempts` | integer | `fill` | `0` |  |
| `approved_by` | ref | `opt` |  |  |
| `approved_at` | time | `opt` |  |  |
| `name` | text | `opt` |  | added |
| `environment` | text | `opt` |  | added. Its environment (also the has_deployment edge). |
| `release` | ref | `opt` |  | added. Its release (also the has_deployment edge). |
| `release_label` | text | `opt` |  | added |
| `targets` | list | `opt` |  | added |
| `gate` | document | `opt` |  | added. The promotion gate's result. |
| `group` | boolean | `opt` |  | added. It is the deployment of a group: its parts are deployments of its members. |
| `part_of` | ref | `opt` |  | added. The group's deployment this one is a part of. |
| `plan` | list | `opt` |  | added. Of a group: the members it goes to, in order, fixed when it starts. |
| `ordered` | boolean | `opt` |  | added |
| `reason` | text | `opt` |  | added |
| `requested_by` | text | `opt` |  | added |
| `started_at` | time | `sys` |  | added |
| `finished_at` | time | `sys` |  | added |
| `finished_by` | text | `sys` |  | added |
| `superseded_at` | time | `sys` |  | added |
| `superseded_by` | text | `sys` |  | added |
| `rolled_back` | boolean | `sys` |  | added |
| `updated_at` | time | `sys` |  | added |

#### `deploy_log` (collection `deploy_logs`)

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `project` | ref projects | `sys` |  | The project it belongs to (N-8). |
| `created_at` | time | `sys` |  | When it was created (N-8). |
| `created_by` | ref | `sys` |  | Who created it: a user, remote agent or agent id, or `system` (N-8). |
| `step` | text | `sys` |  |  |
| `status` | text | `sys` |  |  |
| `detail` | document | `sys` |  | A10.2 name: `output` |
| `at` | time | `sys` |  |  |
| `attempt` | integer | `sys` |  | added |
| `deployment` | ref | `sys` |  | added |

### Edge types

| Edge | From → to | Card. | Graph | Meaning |
|---|---|---|---|---|
| `has_hub` | `hubs` → `hubs`; `meta` → `hubs` | 1:M | global | The top hub of each kind hangs from the cluster. A hub may have child hubs of the same kind, for organization. |
| `has_member` | `hubs` → `orgs` \| `users` \| `remote_agents` \| `projects` \| `work_items` \| `audit_log` | 1:M | global | The singular node belongs to this hub. A singular node belongs to exactly one hub of its kind. |
| `works_with` | `users` → `orgs` | M:M | global | The user belongs to the org. |
| `linked_with` | `components` → `contexts` \| `containers` \| `components` \| `code`; `containers` → `contexts` \| `containers` \| `components` \| `code`; `contexts` → `contexts` \| `containers` \| `components` \| `code`; `projects` → `contexts` \| `containers` \| `components` \| `code` | M:M | global | A project uses a template by link (D-184, D-185): from the project (or the box it was placed in) to the template's root in the template's own project, at one exact version. The one edge allowed to cross projects (a change to hard rule 9 for template links only). That version's nodes stand in the linking project, read-only, and are part of its releases. (added) |
| `acts_for` | `remote_agents` → `users` \| `orgs` | M:M | global | The remote agent works on behalf of the user or org. |
| `has_access` | `orgs` → `projects`; `users` → `projects` | M:M | global | Access, separate from ownership. |
| `secures` | `secrets` → `orgs` \| `users` \| `projects` \| `remote_agents` \| `deployers` | 1:M | global | The secret is that holder's credential. |
| `owns` | `projects` → `philosophy` \| `requirements` \| `use_cases` \| `agents` \| `agent_chats` \| `container_images` \| `schedules` \| `environments` \| `deploy_targets` \| `docs` | 1:M | project | Top-level membership. |
| `contains` | `component_versions` → `code_versions` \| `test_versions`; `components` → `code` \| `tests`; `container_versions` → `component_versions` \| `code_versions` \| `test_versions`; `containers` → `components` \| `code` \| `tests`; `context_versions` → `container_versions` \| `component_versions` \| `code_versions` \| `test_versions`; `contexts` → `containers` \| `components` \| `code` \| `tests`; `projects` → `contexts` \| `containers` \| `components` \| `code`; `releases` → `context_versions` \| `container_versions` \| `component_versions` \| `code_versions` | 1:M | project | The unversioned C4 hierarchy (the parent path inherited properties follow) and the version tree, written once when a version is created. A level may be skipped: code or a component may hang directly from a context (D-083). A container, component or code a person moved out of every box hangs from the project (from the release, in a tree) and is misplaced until placed (D-183). |
| `has_version` | `code` → `code_versions`; `components` → `component_versions`; `containers` → `container_versions`; `contexts` → `context_versions`; `docs` → `doc_versions`; `requirements` → `requirement_versions`; `tests` → `test_versions` | 1:M | project | A node's versions. |
| `has_release` | `projects` → `releases` | 1:M | project | A project's releases. |
| `based_on` | `releases` → `releases` | M:1 | project | A release started from another: the next one, or a hotfix of a frozen one. |
| `calls` | `code` → `code`; `tests` → `code` | M:M | project | A call. From a test: the code the test calls. |
| `depends_on` | `code` → `code`; `tests` → `code` | M:M | project | Types, traits and other non-call dependencies. |
| `member_of` | `code` → `code` | M:1 | project | A method belongs to its class. |
| `binds_to` | `code` → `code` | M:1 | project | A wrapper binds a symbol in another language. |
| `tested_with` | `code` → `tests`; `components` → `tests`; `containers` → `tests`; `contexts` → `tests` | M:M | project | The node is exercised by the test. |
| `applies_to` | `requirements` → `projects` \| `contexts` \| `containers` \| `components` \| `code` | M:M | project | The requirement is attached at that level and inherited by everything below. |
| `verified_by` | `requirements` → `tests`; `use_cases` → `tests` | M:M | project | The test proves the requirement or use case. |
| `relates_to` | `use_cases` → `requirements` | M:M | project | Requirements a use case exercises. |
| `interacts_with` | `code` → `contexts` \| `containers` \| `components` \| `code`; `components` → `contexts` \| `containers` \| `components` \| `code`; `containers` → `contexts` \| `containers` \| `components` \| `code`; `contexts` → `contexts` \| `containers` \| `components` \| `code` | M:M | project | A design-level relationship a human draws on the Design graph (D-065). (added) |
| `exercises` | `use_cases` → `contexts` \| `containers` \| `components` \| `code` | M:M | project | The design nodes a use case walks through (D-065). (added) |
| `documents` | `docs` → `projects` \| `releases` \| `contexts` \| `containers` \| `components` \| `code` | M:1 | project | The document describes that node. A node has at most one active document. |
| `summarizes` | `docs` → `docs` | M:M | project | A parent document is built from its children's documents, not from rereading code. |
| `has_message` | `agent_chats` → `agent_chat_msgs` | 1:M | project | Thread membership. |
| `authored` | `agents` → `agent_chat_msgs`; `remote_agents` → `agent_chat_msgs`; `users` → `agent_chat_msgs` | 1:M | project | Who wrote the message. |
| `refers_to` | `agent_chat_msgs` → `projects` \| `work_items` \| `philosophy` \| `requirements` \| `requirement_versions` \| `use_cases` \| `agents` \| `agent_chats` \| `agent_chat_msgs` \| `contexts` \| `containers` \| `components` \| `code` \| `tests` \| `docs` \| `doc_versions` \| `releases` \| `context_versions` \| `container_versions` \| `component_versions` \| `code_versions` \| `test_versions` \| `builds` \| `test_logs` \| `container_images` \| `schedules` \| `environments` \| `deploy_targets` \| `deployers` \| `deployments` \| `deploy_logs` | M:M | project | A context pointer the author chose: any project node, the project or a work item. |
| `has_work_item` | `releases` → `work_items` | 1:M | project | The open release the work's accepted changes go into. |
| `intends_changes` | `work_items` → `contexts` \| `containers` \| `components` \| `code` \| `tests` \| `projects` \| `philosophy` \| `requirements` | M:M | project | Declared intent. Overlap and negotiation are computed from these. Project-level work names the project, the philosophy or a requirement (D-083). |
| `targets` | `schedules` → `projects` \| `contexts` \| `containers` \| `components` \| `code` \| `tests` | M:1 | project | What the schedule acts on. |
| `build_of` | `builds` → `code_versions` \| `component_versions` \| `container_versions` \| `test_versions` | M:M | project | The versions a build was made from. |
| `built_for` | `builds` → `deploy_targets` | M:1 | project | The target the build is for. |
| `logs_to` | `builds` → `test_logs`; `code_versions` → `test_logs`; `deployments` → `deploy_logs`; `test_versions` → `test_logs` | 1:M | project | Where results are written. An ad-hoc run logs from the code version it ran. |
| `deployed_to` | `code_versions` → `deploy_targets`; `component_versions` → `deploy_targets`; `container_versions` → `deploy_targets`; `context_versions` → `deploy_targets` | M:1 | project | Versions that name their target. Others use the project's default. |
| `has_deployment` | `environments` → `deployments`; `releases` → `deployments` | 1:M | project | Which release, and which environment. |
| `uses` | `deployments` → `deployers` | M:M | project | The deployers that carried the deployment out. |
| `has_deployer` | `deploy_targets` → `deployers`; `environments` → `deployers` | 1:M | project | A deployer is exactly one environment and target pair. |
| `runs` | `deployers` → `container_images` | M:1 | project | The image that performs the deploy. |

### Edge properties

#### `works_with`

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `role` | enum member\|admin | `req` |  |  |

#### `linked_with`

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `consumer` | ref projects | `req` |  | The project that links. |
| `template` | ref templates | `req` |  |  |
| `pin` | text | `req` |  | The exact version linked: a frozen release of the template's project (D-185). |

#### `has_access`

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `permission` | enum read\|write\|admin | `req` |  |  |
| `granted_at` | time | `sys` |  | added |
| `granted_by` | ref | `sys` |  | added |

#### `has_version`

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `state` | enum candidate\|accepted\|discarded | `req` |  |  |
| `work_item` | ref | `sys` |  |  |
| `seq` | integer | `sys` |  | added. Order of a node's versions. |
| `accepted_at` | time | `sys` |  | added |
| `accepted_into` | ref | `sys` |  | added. The release the version was accepted into. |
| `discarded_at` | time | `sys` |  | added |

#### `calls`

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `pinned_version` | text | `opt` |  |  |
| `inferred` | boolean | `opt` |  | added. Found by reading the body, not declared. |

#### `depends_on`

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `pinned_version` | text | `opt` |  |  |
| `inferred` | boolean | `opt` |  | added. Found by reading the body, not declared. |

#### `interacts_with`

| Property | Type | Rule | Default or source | Notes |
|---|---|---|---|---|
| `label` | text | `opt` |  | added |

Every edge also carries `created_at` and `created_by`, and a project edge its `project`.

<!-- ontology:generated:end -->
