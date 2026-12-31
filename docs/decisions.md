# Decision log

Record build-time decisions here: context, decision, consequence. Newest first.

---

## D-195 A person's own agent brings in repositories, and one command connects it
- **Context:** The hub had an MCP server, but nothing said how to connect Claude Code except a line deep in
  Configuration, no tool imported anything, and only a signed-in person could make a project. The owner:
  "I should be able to ask my agent to import a project from a GitHub repo or any code I have locally …
  using my account."
- **Decision:**
  - **`kodehub connect <hub>`** opens the hub's own sign-in page in the browser (the OAuth flow of D-052, PKCE),
    keeps one token in `cli.toml` (0600) and adds `kodehub mcp` to Claude Code for every folder. The token is an
    agent's that acts for the person, lasts a year, is listed and can be revoked. It is one lasting token, not
    a rotating pair, because several sessions use it at once.
  - **Tools:** `list_projects`, `read_repository` (a `url`, or a `path` on the person's machine),
    `create_project_from_repository`, `write_source`. A path is read and written by `kodehub mcp`, which runs
    on that machine; the hub's own MCP service has the same tools (C-29) and says why it cannot. Every tool
    takes an optional `project`.
  - **Whose project:** the person's. This loosens D-061 for one thing: a remote agent acting for a person, with a
    token for all their projects, may make a project from a repository. Not a session working on a task, a
    token for named projects, or an org's agent. The audit log names the agent.
- **Consequence:** Tested in `source_import.rs`. A remote agent still cannot accept code, deploy or change
  settings. `kodehub import <folder> --new-project <name>` does the same without an agent.

## D-194 An imported project gives back the repository, byte for byte
- **Context:** An import kept functions and types and dropped the rest: `use` lines, constants, file comments,
  documents, lock files, images. The owner: "the ingest is a failure until KodeHub can ingest the repo and
  emulate the same output, a.k.a. a working application". D-153 named the fix.
- **Decision:**
  - **Every file is kept as it is**, with its Git mode, as a record of the import (text in the graph's database,
    anything else in the object store), and with **the place of every node** in it: attributes, signature, body.
  - **A release's files** are those records with that release's versions written into their places
    (`kodehub_core::source`). An unchanged node is the original text; a changed one replaces its own signature
    or body; a new one goes to the end of its module's file; a file node is its whole file. A change with no
    place is an error that names it, never a file quietly wrong.
  - **Every text is a node**: documents, licences, lock files and dotfiles too. Images and other binary files,
    empty files, links and texts over 512 KB are kept with the project but are no nodes.
  - `GET /api/releases/{key}/source`, `kodehub source <folder>` and the release download give the files.
  - Left out, and said so: submodules, Git LFS content, and an untracked `.env`. 100 MB together at most.
- **Consequence:** Tested by writing every one of this repository's 3,600 units back into its place and reading
  them again, and by comparing Git tree hashes. That found signatures broken by a comment inside them, and
  Python signatures lost; both are fixed. Projects imported before this have no files and must be imported
  again. Not built: the hub building and testing an imported project itself (its containers are Linux, and
  each project needs its own tools), and a Git sync that writes this layout instead of Kodehub's.

## D-193 The audit log says what happened, not that nothing did
- **Context:** The worker asks for work every two seconds and each request was an audit entry with its
  `has_member` edge: 572,038 of the 574,350 entries on khk8s after two weeks. The owner: log only when
  something happens, and keep one record of the last time work was checked.
- **Decision:**
  - A `POST /api/worker/claim` that finds no work is not written to `audit_log`. One that finds work, or
    that fails, is.
  - `meta/worker_check` holds when the installation's own worker last asked. It is one document, written
    over each time, outside the append-only log. `GET /api/ops/status` returns it as `worker_checked_at`
    and the status bar shows it. A remote worker has its own `last_seen_at`.
  - The empty requests already logged on khk8s are deleted once, with their edges; every other entry is
    kept, and so is each request that picked up work.
- **Consequence:** The hub's error rate, which counts audit entries, is no longer diluted by empty
  requests: the alert needs 20 calls in ten minutes and 20% failed, now of calls that did something.

## D-192 A Star layout, and the Configuration graph starts with it
- **Context:** The owner asked for a layout with the central item, usually the project, in the middle and
  the rest radiating from it, and for the Configuration page to start with it.
- **Decision:**
  - `app/src/lib/star.ts` places boxes of any size around one in the middle. Up to eight make one ring,
    more make further rings. It tries several ovals and starting angles and takes the one drawn largest
    in which no line from the middle runs under a box. Nothing overlaps, and the same graph always gives
    the same picture.
  - **Configuration** (a project's, and the defaults on the Admin tab): the project in the middle, the
    boxes around it. Star is the default. A layout stored earlier as "Top to bottom" without placed nodes
    was the old default, so it follows the new one; any other choice and every placed node is kept.
  - **Design** has Star in its Layout menu; Automatic stays its default. The project is in the middle of
    its contexts. Inside a box there is no project, so the part with the most connections is the middle.
    Star has no cells: a moved node stays where it is put, and two nodes do not trade places. Its
    shape does not follow the window or the order of the data, so moved nodes stay where they were.
- **Consequence:** A project with one context has nothing to put around it: the context is below the
  project or to its right. Tested in `star.test.ts`, `configGraph.test.ts`, and on the hub in
  `cluster/s12-config.spec.ts` and `s7-graph.spec.ts`.

## D-191 A new project from a Git repository, in the web application
- **Context:** Bringing in existing code took the CLI, a password typed in a terminal and a layout written
  by hand. The owner: "this is not the experience I want users to go thru", and agreed that a short-lived
  container on the hub reads the repository. That changes D-119 (only the CLI reads Git) for this one case.
- **Decision:**
  - **New project → From a Git repository:** paste the address, look over the proposed layout, create.
  - **Reading** is a `repository` job in a container of its own, with the CLI's reader. It clones the
    newest commit, runs nothing of it, no hook or submodule, and does not follow links. The hub itself
    still runs no Git (C-19). Only `https`, and never a bare address or a name inside the cluster. An access
    token for a private repository is used for that one clone and not kept.
  - **The layout** is made without a model: a folder with a manifest is a container, a source folder or
    file a component, described by its own first comment; one context for all. The person can rename,
    describe, move and join before anything is made; the server checks that every file has one place.
  - **All or nothing:** when the import fails the project is deleted again.
  - **Hub test runs, builds and agents start off** for an imported project, and the form says so: imported
    code cannot be built yet (D-153), so every test would fail and each would ask an agent for a fix.
  - A mapping's file named in full now wins over one that only starts the same (`main.js`, `main.jsx`).
- **Consequence:** Tested in `repository.spec.ts` and, against GitHub, `cluster/s25-repository.spec.ts`.
  Documents, images and lock files are not brought in. Not built: the same through MCP, a layout proposed
  by an agent, and building imported projects.

## D-190 Environments and groups of environments; promotion edges carry the gates; the customer's scripts deploy
- **Context:** Environments were one line, and the code chose a gate by an environment's *name*
  (`test`, `qa`, `preprod`, `prod`), so a renamed or new environment got another gate. There was no
  blue/green, no rollout in rings, and no way to say how a release is deployed. The owner's design:
  two kinds of node, groups that nest and hold shared rules, environments as the only thing a
  release is deployed to, gates on promotion edges, no assumed names, and Kodehub never manages traffic.
- **Decision** (replaces "Promotion is ordered" of D-059, and *Environments are still one chain* of D-187):
  - **The `environments` setting** stays one list, inherited as before. An entry is an environment or a
    group (`group`), may be `in` a group, and is promoted `from` neighbours. An edge has `checks`
    (`build`, `tests`, `smoke`) and may ask for a sign-off. Rules and their check: `env_plan.rs`.
  - **No name means anything.** One environment is enough. A list saved before this is read as one line:
    the first step builds, later ones run the tests, one with a sign-off runs them again. New projects
    still start from dev, test, qa, preprod and prod, with the same checks as before, as an example.
  - **An edge may also join single environments**, not only groups, so a simple line needs no groups of one.
  - **Where releases start** is an entry nothing is promoted into (nor into its groups). "Beyond the
    lowest environment" (hard rule 4) now means anywhere else.
  - **A group's rules:** order (listed, taking turns, all at once), how many members get each release, and
    what must succeed (everything, a number of environments, or named ones). Blue/green is two environments
    taking turns, one at a time. `max_releases` belongs to an environment, never to a group (hard rule 5).
  - **A group's deployment** is a deployment with parts (`part_of`), one per member. It waits at a sign-off,
    stops when what must succeed no longer can, and goes on after an approval, a retry or a report. Its
    order is settled when it first runs, so a retry goes to the same members.
  - **A hotfix or rollback** straight into an environment passes the gates of its groups as well.
  - **Scripts** (`before`, `deploy`, `after`) come from the nearest entry that has one. They run in the
    deploy container, or on a machine of the customer's (`kodehub deploy-here NAME`). In the container
    a script gets its own variables and the deploy key, and none of the container's environment; the
    key is hidden in the kept output. On the customer's machine no stored credential is sent.
  - **An agent writes scripts** through `propose_deploy_script`; one runs only after a person reads it and
    uses it. A person, or an agent user marked as a worker, runs scripts; other remote agents still
    neither deploy nor run anything. `report_deployment` keeps measured values; nothing acts on them.
  - **A deployment runs to its end** even if the caller hangs up, and a person can give up on one.
- **Consequence:** The deploy container has `sh` and little else; a script that needs a cloud's own tool
  must fetch it, or run on the customer's machine. A hub that restarts during a script leaves that
  deployment "running" until a person gives up on it. Kodehub's own architect agent has the tool, but
  is not yet asked to write a script by itself.

## D-189 "What is Kodehub?": the product explains itself
- **Context:** Nothing in the application said why it works as it does. The owner asked for a tab like
  ITER's: philosophy, architecture, who does what, and why repositories need another design for agents.
- **Decision:** Ten slides, each at three levels of detail (Summary, Business, Technical), and a glossary.
  The text is data (`app/src/lib/story.ts`); drawings are plain SVG. It is in the top bar, as it is about no one project.
- **Consequence:** It says only what is built. A change to how Kodehub works changes this file too.

## D-188 Prompts add up through the layers; every login is tied to its owner and its use
- **Context:** Agent types' prompts, models and logins could only be set per project, as text added after
  the built-in prompt. **A bug:** coding and review agents ignored that text; only other types used it.
- **Decision:**
  - **Prompts add up:** Kodehub's, then the hub's change, the owner's, the project's. A change is *wrap*
    (text before or after), *adjust* (exact find and replace), *replace*, or none. All but *replace* keep
    following what is above. A find that no longer matches changes nothing, and is shown on the graph.
    The current default is always shown beside the editor, and can be copied.
  - **Model, backend and login are overridden:** the most specific one set for the type wins, then the general default.
  - **Older project text** on a built-in type is read as a wrap. Permissions stay per project.
  - **Every agent now starts with its type's full prompt**, which fixes the bug.
  - **Graph:** a dotted line from each credential's owner; a line from a deploy key to its environment; an
    external agent's access token is a node (never its value), between its person and its agent.
  - **API:** `GET` and `PUT /api/scopes/{scope}/agent-types/{name}`.
- **Consequence:** An agent run by a customer uses its own model login, which never reaches the hub, so the
  graph cannot show it.

## D-187 The Configuration graph in boxes; the Admin tab holds the defaults projects inherit
- **Context:** The Configuration graph mixed how a project is built with what has been built (a
  node per release), lined up unrelated things side by side, and showed neither people nor
  single credentials. Settings already fell back from project to owner to hub, but no screen
  could change an owner's or the hub's values. The owner asked for boxes as on the Design graph,
  configuration only, and one place for an administrator.
- **Decision** (replaces C2.3 of the build spec, "Fold Releases into the Configuration graph"):
  - **Six boxes** under the project: Agents, Ephemeral containers, Environments, Data storage,
    Users, Credentials. A box is drawn as a Cytoscape compound node; dragging it moves what is in it.
  - **No releases on it.** What can be done to a release (deploy, freeze, hotfix, relabel,
    compare, verify, download, its document) and to a deployment (promote, approve, retry, roll
    back) is on the Releases tab. An environment node is setup only: where it lives, its limit,
    sign-off and place in the order.
  - **Environments are still one chain.** Any number, any names; so "blue" and "green" can replace
    pre-prod and prod as two stages. Switching traffic between two live environments is a
    deployment strategy Kodehub does not have.
  - **Users:** the owner, an organization's members and those it is shared with, with what each may
    do (view, edit, admin). There are no custom roles.
  - **Credentials:** one node each, with a line to the agent types that name it, else to the
    Agents box; a Git token to Git sync.
  - **External agents** are agents: identities with their own token that act for a person. They sit in
    the Agents box in their own colour. They bring their own model login, so no credential points at
    them. An agent shows only to the person who added it.
  - **Admin tab**, not a pseudo-project: *Defaults* (mine, each organization's, this hub's) is the same
    graph with a settings scope in place of a project; *People* (system admins) and
    *Organizations*. Agent types' prompts and models stay per project; their limits, compute,
    model and backend are inherited.
  - **API:** `POST /api/users` and `PUT /api/users/{user}/disabled` (system admin), and
    `GET /api/users?all=true`. Nobody can block their own account.
- **Consequence:** Saved layouts of the old graph are not used. A project follows its owner's
  defaults until it sets a value itself, so changing a default changes existing projects too.

## D-186 The timeline shows any point in time, and anything on it can be restored
- **Context:** D-182 undid an expiry only from an earlier release that held the node. A project
  with one open release has none, so a node expired there could not come back, and the time
  slider was not even shown. The owner asked for a literal timeline: go back to any moment and
  have every object as it was then, with the releases marked on it.
- **Decision** (replaces D-063 "History is per project version" and "Timestamps are no longer a
  way to address history", and the *Undo* bullet of D-182):
  - **Moments.** Everything in a release's tree is immutable except what the open release's root
    points at. Each change to the tree now saves that in the same transaction, in the system
    collection `moments`: release, revision, time, who, what (in words), and the root's context
    versions. The project at time T is the tree under the newest moment at or before T.
  - **Hard rule 1 stands.** What belongs to a release is still decided by the release's tree. A
    moment records where the root pointed; it never decides membership. Hotfix releases save
    moments too, but the timeline follows the one stream.
  - **Older projects** get their past once, the first time it is needed, from when their context
    versions were written (marked `approximate`), then one exact moment for the tree as it is.
  - **Design nodes awaiting approval** are in no tree: their creation and expiry times are used.
    What is planned inside an expired box now goes, and comes back, with it.
  - **API:** `GET /api/map?at=<RFC 3339 time or release>`; `GET /api/timeline` adds `start`,
    `now` and `moments`; `POST /api/design/nodes/restore` takes `at`.
  - **Restore** is a new change made now, by a person who may edit the design: the node and what
    it held then go back to their content, definition and place. What was added since stays.
    Calls come back with a code version where they were saved (by accepted work or an earlier
    restore), else they stay as they are. Code that changed version is queued for a test run, as
    after a rollback; like a rollback it only reaches versions that were already in the project.
  - **UI:** the timeline is always shown, linear from the project's creation to now, with a
    choice of range. Yellow lines are frozen releases (faint for a patch); ticks are changes,
    joined when too close to tell apart. Drag, click, or step with the arrows. Any node of the
    past opens with its code then and *Restore this version*.
- **Consequence:** Undo needs no release. History costs one small document per change. Shown as
  they are today while looking back: requirements, philosophy, test results, badges, and the
  lines between nodes. Versioning those is the second step. A deleted node is gone from the past
  too. Every core image must be rebuilt together (the collection is new).

---

## D-185 A linked template is part of the project's release, at one exact version
- **Context:** D-184 drew a linked template's nodes from the template's project but kept them out
  of the linking project's release tree, so they were neither built nor deployed with it. That
  defeats the purpose. The owner's rule: choosing a template picks one version ("v1.2.3 (current
  stable)" stores just the version); the project's release includes it like all its other code;
  moving to a newer version is a change the project makes; test results carry over from the
  template; tests of code that has not changed and passed recently are left out.
- **Decision** (replaces the *Link* bullet and the *Consequence* of D-184):
  - **Linked nodes stand in the project's tree**, read-only, as the exact version linked
    (`from_template: {template, version, node, linked, link, root}`). Project isolation is checked
    on every key, edge and query; a tree that reached into another project would need an
    exception in each of releases, root hashes, builds, deployments and Git sync. As nodes of the
    tree they need none. `linked_with` still records the link (and is the one edge between
    projects); its `pin` is always a release of the template's project, never "current". A
    frozen release lists its linked templates (`releases.templates`).
  - **Read-only** is enforced where the tree changes (`refuse_linked_changes`) and at proposals,
    node patches, expire and delete. Only the root can move, between boxes. A failing test of
    linked code opens no rework item here: the template is fixed where it is made.
  - **Versions:** `relink` moves a link; its nodes keep their identity, so calls stay connected.
    Nodes a version dropped are deleted, or expired when a release holds them. A link becomes a
    copy by unlocking its nodes.
  - **Names:** linked code keeps its names, so a link is refused when one is taken; a clone gets
    new names, now also inside the copied code that uses them (a class with its methods).
  - **Test results** come along (save, link and clone) when everything the test reaches came
    along unchanged: the latest one is recorded here with its own `ran_at` (`carried_from`).
  - **Scheduled runs** leave out tests whose latest result at the same code and platform is a pass
    within 90% of the schedule's own interval (so a run is not skipped because of its own previous
    one). They count as passed (`skipped` says how many). "Test now" and landed changes run in full.
  - **Delete template:** by its owner (for an organization's: who saved it, or an org admin);
    refused while a project links to it. Copies and releases that hold it are not affected.
  - One hidden project per template stays (independent versions, no name clashes between
    templates, ownership per template).
- **Consequence:** No special case for templates in builds, deployments, verification or Git sync.
  A template that uses code outside itself says so when it is saved; whoever adds it provides that.

## D-184 Templates: saved subtrees, linked or cloned, found by words or by idea
- **Context:** The owner wants any C4 node (and code) saved as a template, owned by the person
  or their organization, that other projects may link to and/or clone; a picker that searches
  title, description, code and parameters with a text index and with embeddings from a small
  local model (≈100 MB, 768 dimensions), each project able to choose another embedding model;
  several templates brought in at once, duplication flagged but allowed, a preview graph, and
  brought-in boxes free-floating (misplaced, D-183) until given a parent. A link is read-only,
  follows the current version or one release, and can become a clone at any time.
- **Decision:**
  - **One hidden project per template.** Saving copies the subtree (nodes, their versions, the
    lines between them) into the template's own project (`projects.template`) and freezes a
    release there: the template's versions are that project's frozen releases. Saving again from
    the same node for the same owner makes a new version (same keys, what left the subtree is
    removed). Template projects are not listed, not scheduled, and their subtree sitting at the
    top is not "misplaced".
  - **Catalog** `templates` (global): title, description, owner (`users/<u>` or `orgs/<o>`; an org
    template is seen by every member), level, root, allow_link/allow_clone, items and lines for
    the preview, `search_text` (names, descriptions, signatures, bodies), versions, use counts,
    and `embeddings` keyed by `provider:model`. ArangoSearch view `templates_view` (text_en) for
    words, BM25-ranked; `COSINE_SIMILARITY` in AQL for ideas, with a floor of 0.45 so unrelated
    templates are not shown. Words and ideas combine (`words*0.5 + idea`). A template missing a
    vector for the project's model is embedded on the next search with that model.
  - **Embedding model:** `core-embedder`, llama.cpp server with nomic-embed-text-v1.5 Q6_K
    (113 MB, 768 dims, pinned by digest and checksum), in the core layer. Project setting
    `embedding` chooses `local` (default) or an OpenAI-compatible endpoint (base_url, model,
    dimensions) whose key is the `embedding` credential. The rule "the hub never calls a
    generative LLM" stands: an embedding model is not generative, and the hub may call one.
  - **Clone** copies the chosen version into the project (`from_template` on each copy). Keys
    and code names that are taken get a suffix (`hash_password` → `hash_password_2`), reported.
  - **Link** is a `linked_with` edge, the one edge between projects, and only for templates:
    from the linking project (or the box it was put in) to the template's root, with `pin`
    (`current` or a release of the template's project). The Design graph draws the linked
    subtree read-only (teal, dashed). Its root can be given a parent (Change parent moves the
    edge's `_from`); "Turn into a copy" clones the version shown and removes the edge. A linked
    root still at the project (below context level) blocks freezing, like a misplaced node.
  - **Duplicates** are found in the picker from the items' content hashes: a chosen template
    inside another chosen one, two sharing code, or a clone bringing a name the project has.
    Warned, never refused.
- **Consequence:** Linked code is not built or tested by the linking project yet (it is the
  template's, tested where it was made); building a release that links a template, and what a
  deployment does with linked code, are for the releases-and-sync work. A test may now be
  deleted like a node made by mistake (copies brought in and not wanted).

## D-183 Change a node's parent; outside its C4 parent a node is misplaced
- **Context:** The owner wants to move code to another component, or a container to another
  context, and sometimes out of every box for a while (emptying an old container before
  deciding where everything goes). Outside its natural parent a node belongs to the project
  itself; it is highlighted orange with status "misplaced", left out of scheduled test and build
  work, and blocks releases until placed. A call into misplaced code still works, with a warning.
- **Decision:**
  - Right-click (or control-click) a container, component or code and choose *Change parent…*:
    the next drag moves it. Let go inside a box of its natural parent level (code → component,
    component → container, container → context) and it moves there; let go outside every such
    box and it hangs from the project. Boxes are measured when it is picked up (a box grows
    around a child being dragged). Esc or Cancel ends the mode.
  - `POST /api/design/nodes/move` moves it in the open release's tree (a new version of every
    affected box) and moves its identity `contains` edge. A parent of the wrong level is refused.
  - **Rule change:** the ontology now lets a release (and the project) hold containers,
    components and code directly, for misplaced nodes only. The root hash counts a leaf hung from
    the release with its content hash, as release verification already did.
  - **Misplaced** = in the tree directly under the project, below the context level (tests may
    hang anywhere and never are). The map marks it (`misplaced`, health `misplaced`, orange) and
    draws edges touching it dashed orange with "⚠ misplaced". Test runs leave out tests beneath
    a misplaced node. Freezing a release (by hand, by approval, or by deploying beyond the
    lowest environment) is refused while anything is misplaced. A component outside a container
    has nowhere to run outside Kodehub, which is why the block is on the release.
- **Consequence:** A drop back inside its old box changes nothing. Planned (not yet released)
  nodes move by their `planned_parent`. Opening a new release is still allowed; only letting one
  go out is blocked.

---

## D-182 Expire and delete Design graph nodes
- **Context:** A component made by mistake ("asfe") could not be removed. The owner asked for
  two ways: expire (an end time, undone later from a past release) and delete (a hard, warned,
  irreversible removal for a node with no value to the record, never for a node that holds others).
- **Decision:**
  - Contexts, containers, components and code can be expired or deleted (tests keep their own
    retirement, D-178).
  - **Expire** (anyone who can edit the design): now, or at a later time. Expiring takes the node
    and everything beneath it out of the open release; earlier releases keep them. The node
    records `expired_at`, `expired_by` and `expired_release`; what went with it records
    `expired_with`. A later time is kept as `expires_at`, and it takes effect the first time the
    live graph is read after it (no timer process needed).
  - **Undo:** going back in time to a release that has the node, its lightbox offers *Undo
    expiry*: the subtree goes back into the open release as it was there (under its old parent
    when that is still in the design, otherwise unplaced), optionally with a new expiry time.
  - **Delete** (owners and admins, after typing the node's name): refused while it holds any
    node, and while any release other than an open one holds it (then: expire it). It is taken
    out of every open release; the node, its versions and every edge touching them are removed.
- **Consequence:** An ontology change reaches the database only from images built with it: every
  core image must be rebuilt together, or an older one resets the collection schemas on start.
  A node that was only planned (never in a release) and is expired cannot be brought back from
  history: delete is the right tool for those.

---

## D-181 Minimize line crossings also keeps lines from running under nodes; a followed dependency lights up both ends
- **Context:** The owner saw lines between code drawn underneath other code after Best fit and
  Minimize line crossings, and asked that nodes be treated like lines to keep clear of. Following
  a dependency lit up only the node it led to.
- **Decision:** The untangle score is crossings plus, for every line, each code node it passes
  under. After the cell swaps, code that a line runs under (or that ends such a line) is nudged
  up to 60 px, kept as the person's offsets, where that lowers the score without touching another
  node or leaving the area its siblings take. Following a dependency lights up the node it came
  from, the line between them and the dependency, and the view takes in both when they fit.
- **Consequence:** Untangle may now change offsets as well as cells; "Forget where I placed
  nodes" clears both. Only code is an obstacle: lines always cross boxes they are drawn inside.

---

## D-180 Claude Code in the terminal uses an API key through a model proxy; the key never enters the pod
- **Context:** D-177 gave a terminal pod the owner's subscription token, or nothing: with only
  an API key, a person had to sign in to Claude Code by hand in every session. The owner asked
  for a short-lived credential instead, and chose that Kodehub forward Claude Code's requests
  and put the key in on the way out. The hub itself never reaches a model (A2, O-3,
  `scripts/check-no-llm.sh`), and API keys are never given to the pod.
- **Decision:**
  - The short-lived credential is the pod's own terminal session (8 hours at most, ended when
    the terminal closes). Without a subscription token but with an API key for the person, the
    project or its owner, the pod gets `ANTHROPIC_BASE_URL=http://hosted-model-proxy.<ns>.svc:8790/p/<project>`
    and `ANTHROPIC_AUTH_TOKEN=<its session>`; Claude Code signs its requests with the session.
    `ANTHROPIC_API_KEY` is never set.
  - `hosted-model-proxy` is the hosted-agent image run as `hosted-agent model-proxy` (hosted
    layer, `llm = true`). For each request it asks the hub (`GET /api/terminal/model-key`) for
    the key, showing the session and its own secret, then sends the request to the provider
    with the key in place of the session and streams the answer back. Nothing of a request, an
    answer, a session or a key is logged.
  - The hub answers only when both are right: the proxy's secret (derived from the
    installation's secret key, so nothing new is stored, and held in a Secret only the proxy
    mounts) and a live session issued for a terminal (not an app sign-in, not a personal access
    token). A pod asking itself gets 403.
  - Like the agents' containers, the core starts the proxy: the first terminal that needs it
    creates or updates its Deployment, Service and Secret (the orchestrator's Role may create
    Deployments and Services, and change only `hosted-model-proxy`). A Local install needs no
    new manifest or installer secret.
- **Consequence:** Closing the terminal ends the use of the key at once. The proxy is made sure
  of once per orchestrator process: if someone deletes it by hand, the next orchestrator start
  puts it back. Claude Code reports a refused key as "Not logged in"; the greeting says which
  credential the terminal uses. Tested on the cluster with a dummy key (the provider's own
  `invalid x-api-key` came back through the proxy) and with a fake provider in a probe pod
  (Claude Code signed with the session and printed the answer); not yet with a real key.

---

## D-179 Design graph: a dragged node stays where it is let go; Show in graph points at the node
- **Context:** Two problems the owner reported. (1) Every node dragged on the Design graph
  glided back when released. Review 8.2 made nodes snap into cells: a drop moved a node only
  when it landed in another cell, and a node with no siblings could never move. Worse,
  Cytoscape reports every node inside a dragged box as let go too, and each of those was taken
  as a drop of its own, which put the box back. (2) Show in graph (Requirements → merge
  candidates) opened the right lightbox but did not show the node: it could be folded away,
  or be a planted fixture that is drawn only with tests shown.
- **Decision:** Only the node a person picked up counts as dropped. Dropped on a sibling, the
  two trade cells as before; dropped anywhere else, the node keeps the place it was put, as an
  offset from its cell (a box carries what it holds). Offsets are part of the saved
  arrangement; a new layout mode and "Forget where I placed nodes" clear them. Show in graph
  unfolds the boxes around the node, turns tests on when the node needs them, moves the node
  into the left third of the view, and makes it pulse with an amber ring for eight seconds
  before its lightbox opens beside it. An open lightbox now follows its node on any move of the
  view, not only after a layout.
- **Consequence:** Nodes can overlap when a person places them so; that is their choice, and
  "Minimize line crossings" or "Forget where I placed nodes" puts the grid back.

---

## D-178 UI review 17: a reported bug becomes a permanent test; a test review agent keeps tests valid
- **Context:** Review 17.1 asks for a bug reporter that turns a bug report or error message into
  a test on the right C4 node, required in every later release. Review 17.2 asks for an agent
  that checks, before each release, that tests are still valid (a later change, such as skins
  making a colour dynamic, can make a bug test obsolete). The owner said a bug needs no node of
  its own: a test with a bug origin is enough, and a test agent places it.
- **Decision:**
  - Tests gain `origin` (`bug`), `bug` (the report: title, text, where it was seen, who, when,
    the work item), `validity` (the review's verdict) and `retired_at`.
  - **Report a bug** (next to the project's tabs, `POST /api/bugs`) queues a high-priority work
    item for the test author agent, kind `bug`, with the C4 outline in its input. It writes one
    or two tests that reproduce the bug and places them where the fault lives: a component as
    always, or — for a test only — a container or a context (`containers/<key>`,
    `contexts/<key>` in `component`). The tests are accepted before the fix, like any
    tests-first proposal; the hub marks them as bug tests and queues a `coding` work item
    `fix_bug` with them as its failing and acceptance tests.
  - "Required for all future releases" needs no new gate: a bug test is in the release tree, so
    a project test run with it failing is not a passing run, and no release becomes a release
    candidate (D-176) while it fails.
  - A new built-in agent type **`test_review`** (permission `review_tests`, in the Testing
    module) reads the current release's tests, bug tests first, with their bodies, the code
    they test and the requirements they verify, and answers `test_verdict`s: valid, obsolete
    or unsure, with a reason. It never removes a test. An obsolete verdict is an approval of
    kind `retire_test` on the Work queue; approving removes the test from the open release
    (earlier releases keep it) and marks it retired; rejecting keeps it, and a later obsolete
    verdict on it stays rejected.
  - A test review is queued whenever a release is opened (at most one waits at a time), and on
    request (**Review tests now** in the Bug tests panel of the Releases tab,
    `POST /api/tests/review`). The panel lists each bug test: the bug, the test, where it sits,
    whether it passes now, and the review's verdict.
- **Consequence:** The failing-test stand-in for "bugs" a release addresses (D-176) now has a
  real source. Reviewing on release open rather than at candidacy keeps the review ahead of
  the passing runs that make a candidate; candidacy is computed, not an event. A test review
  reads at most 60 tests per run; a large project needs more runs (or a schedule) to cover
  them all.

---

## D-177 UI improvements 4.5 and 16.2: the terminal is a pod of its own, with Claude Code and the Kodehub MCP tools
- **Context:** Review 4.5 and 16.2: "Connect Claude Code" failed with `claude: command not found`
  because the terminal's shell ran inside the orchestrator, whose image has no Claude Code. The
  owner chose one pod per terminal session, with Claude Code preloaded with the Kodehub MCP
  tools. HTTPS (16.1) is deferred.
- **Decision:**
  1. When the hub runs its jobs on Kubernetes, every terminal session gets its own pod
     (`kh-term-…`, label `kodehub/layer: terminal`) of the agent image, which has Claude Code
     and the `kodehub` CLI. The orchestrator attaches to it through the pod's exec stream
     (`v4.channel.k8s.io`, the cluster's own CA) and bridges it to the browser's socket. The
     shell never runs in the orchestrator, which keeps the local PTY only for a laptop hub.
  2. The pod registers the Kodehub MCP server with Claude Code at user scope before the shell
     opens. The terminal header says so, and its button reads "Kodehub MCP: ready" (it lists
     Claude Code's MCP servers).
  3. The pod is given a session of its own for the person (`purpose: terminal`, at most 8 h) and
     the project it was opened in, so the CLI and the MCP tools act as that person, with that
     person's permissions. When the person keeps a subscription token for a project they own,
     that token goes to the official `claude` CLI as `CLAUDE_CODE_OAUTH_TOKEN`. Both are in a
     Secret owned by the pod. API keys are not passed; the person can sign in to Claude Code
     in the terminal.
  4. The pod has no service account token, none of the hub's storage credentials, a memory
     request and limit, and `activeDeadlineSeconds` of 8 h. When the terminal closes, the pod
     is deleted (and its Secret with it) and the session ended.
  5. The orchestrator's Role may create pods and `pods/exec`.
- **Consequence:** A terminal takes a few seconds to open (longer when a node first pulls the
  agent image). Files in the pod are lost when it closes; work that should last goes through
  the CLI or the MCP tools into the graph.

## D-176 UI improvements 15: a Releases tab, and a guided release with a promotion rule
- **Context:** Review 15.1–15.3. The release lightbox offered "open/current" and a freeform
  number form, with no sense of what would happen or how a release becomes final.
- **Decision:**
  1. A **Releases** tab (and the footer's Releases button) lists every release with its stage
     and the environments it runs in, with filters: all, in an environment, upcoming (open),
     frozen. A strip shows what each environment runs now.
  2. **New release** is a lightbox in four steps: major / minor / patch (the next number is
     computed from the newest release), an optional name, what it is to address, and its
     promotion rule. It says what opening does: the open release is frozen and its unfinished
     work moves into the new one (B3, D-142).
  3. A release gains `addresses` (requirement ids and failing test ids) and `promotion`
     (`{passing_runs 1–50, approver}`), editable while it is open. The spec has no bug node;
     **a bug is a failing test** until one exists.
  4. The release's **stage** is computed, not stored: `open`; `candidate` once the project's
     last N test runs since the release was opened all passed (N defaults to 3); `released`
     once approved; `frozen` otherwise. `POST /api/releases/{key}/approve` needs the
     candidate stage and the named approver (any member when none is named), records
     `approved_by`/`approved_at`, and freezes the release.
  5. The stage is a pill at the top right of the release lightbox.
  6. **To revisit (15.3):** the Configuration graph keeps one Releases node with each release
     below it. Hundreds of releases will not fit; the shape is to be revisited.
- **Consequence:** `candidate` in the release status (open and not all tests passed, D-076)
  keeps its meaning for the API; the UI's "release candidate" is the new `stage`.

## D-175 UI improvements 12 and 14: the Configuration graph, and test schedules on each node
- **Context:** Review 12.1–12.7 and 14.1–14.4.
- **Decision:**
  1. Configuration nodes are named by kind with an icon: processes (Git sync, backups, object
     store) are orange, access (credentials, external agents) pink; a legend sits below the
     canvas, with hover help. Every lightbox title reads "Type: Name".
  2. An **Ephemeral containers** parent holds the container definitions, including the
     built-in build and agent containers.
  3. Schedule nodes are gone: each lightbox (project, context, container, component, code,
     test) has a **Test schedule** section: project default, off, or every N hours/days/weeks,
     and "test every time it is updated". New project settings `test_node_schedules`
     ({node id: hours | "off"}), `test_on_update` ({node id: bool}) and
     `test_parent_runs_count` (default true: a passing run of a parent resets the timers of
     everything inside it, `credited_by`).
  4. Environments show what runs in them and whether they need a sign-off; their lightbox edits
     the promotion chain (add, remove, sign-off) through the `environments` setting.
  5. A **Layout** menu (top down, left to right, untangle, reset, save) lays the graph out as a
     compact tree; saved and dragged positions are kept per project in the browser, and new
     nodes go into free room by their siblings.
  6. A popover is kept inside the window.
- **Consequence:** The schedule screens' cadence helpers stay in `settingsMeta` (unit-tested)
  but the UI no longer uses them.

## D-174 UI improvements 11 and 13: the Work queue, and each agent's own settings
- **Context:** Review 11.1–11.7, 13.1–13.4 and 4.3.
- **Decision:**
  1. The Work tab, its heading and the page title read "Work queue" (`WORK_LABEL`). The page
     title names the screen on every tab. The "Agents at work" empty state says what the list
     is for (agents a person runs with the Kodehub CLI) and where the hub's own agents are.
  2. The agent team's tabs (Proposals, Orchestrator, Decisions) and each role explain
     themselves on hover, and the open tab's purpose is written under the tabs.
  3. Clicking an agent of the team opens its settings in a lightbox; "All agents" at the top
     of the team opens the caps of every type, the cap on all agents together (the existing
     `agent_caps_hard_limit`) and the agent defaults. The roles map to agent types: orchestrator
     → planning, coder → coding, reviewer → review, tester → test_author. The Configuration
     graph gains an "Agents" node (the same All agents body) above the agent types; the body
     is one component (`AgentSettings.tsx`) used in both places.
  4. Each agent type may choose its own backend (`agents.backend`), login (`agents.credential`,
     a credential's name) and model (the existing `agents.model`); empty means the agent
     default (the project's `agent_backend`, the default credential, `agent_model`). The engine
     resolves them per task.
  5. Model credentials may be named (the existing `label`). A named credential has its own key,
     so one scope holds several (a consultant's subscriptions per client); the unnamed one keeps
     its old key. With no name asked for, the unnamed one is used, else the newest. The Work
     queue header shows the default login's name as a pill.
  6. Subscription usage: the hosted agent reads Claude Code's `rate_limit_event` lines from the
     stream-json output (5-hour and 7-day windows) and returns them with the usage; the hub
     notes them on the credential (never the secret) and the Work queue shows them ("50% of
     5-hour limit used"), or "not reported yet" before the first run. The OAuth token is still
     never sent to the Messages API: the figures come from the CLI's own output.
  7. Compute is "Automatic" by default (13.1): `auto` (or no setting) sizes an agent from what
     its type does: coding, test author and import get Medium, the others Small. A size chosen
     by hand still wins. Sizing from the cluster's free capacity and the other workloads is the
     next step, not done here. Compute sits beside "At most this many at once".
  8. The lightbox can show the prompt an agent actually starts with (built-in role prompt plus
     the project's addition), read-only (`GET /api/agent-types/{name}/prompt`).
  9. Ownership (11.7): agent types and every agent setting already belong to the project (the
     `agents` collection and settings are per project). A type of the same name in another
     project has its own settings. No change was needed; the lightbox says so.
- **Consequence:** UI-checked on khk8s (`app/cluster/s11-work.spec.ts`). Every Rust image was
  rebuilt (the ontology changed).

## D-173 UI improvements 9–10: lightboxes, and maintenance lists that act
- **Context:** Review 9.1–9.11 and 10.1–10.5.
- **Decision:**
  1. Every lightbox title is "Type: Name" with the type's icon (Context, Container,
     Component, Code, Test, Requirement, Project), one size larger, the small facts as pills
     after it (moving to the next line rather than squeezing the name). The type pill is gone.
     The code lightbox has one close button, the lightbox's own.
  2. The environment is a pill in the code lightbox's header: it is information (the footer's
     Environment), not a control. Run now is always a button; when the code cannot be run it
     is disabled, and why is said plainly beside it and on hover (a method needs an object of
     its type, a type does not run, a test runs from Tests).
  3. Health words (passing, at risk, untested, failing, orphan, proposed, not run) have one
     explanation each (`HEALTH_TIP`), shown on hover wherever the pill is; tags have one too.
  4. Version history rows open to show that version's signature and code. "Text view" is
     "Code".
  5. A test clicked in a code lightbox opens in a lightbox on top of it, without moving the
     graph; Escape or close returns to the code lightbox. (The 3–4 s wait was the graph
     waiting to show a hidden test node: it is no longer asked to.) Navigating to a
     dependency puts that node in the left third of the view and places its lightbox after
     the view has moved; a lightbox moves with its node when the graph is laid out again,
     and a person can drag a lightbox by its title.
  6. Each level offers only its own actions, each with a hover explanation: a context adds
     containers, requirements and use cases; a container adds components and integration
     tests; a component adds code and tests.
  7. The Requirements tab's lists are "Maintenance", each category an accordion that says
     what it is and what to do. Merge candidates are code (identical, or nearly so), not
     requirements as the review assumed: each group lists every piece, each opens its code
     lightbox, each can be shown on the graph, and "Keep this one" queues a coding agent to
     move the callers of the others to it and remove them. An orphan has "Expire", which
     queues a coding agent to remove it. Both are work items whose proposals are reviewed
     and tested like any other change: nothing is edited directly.
  8. A selected requirement titles the right-hand panel ("Requirement: R1 — ...", with Open
     and All requirements).
- **Consequence:** UI-checked on khk8s (`app/cluster/s9-lightbox.spec.ts`). The merge and
  expire buttons are checked for presence, not clicked: clicking queues real agent work.

## D-172 UI improvements 7–8: a look per level, pills inside, a graph laid out in cells
- **Context:** Review 7.1–7.5 and 8.1–8.4. Every level looked alike (health coloured every
  border, so "at risk" made everything yellow); tests looked like code; pills wrapped and
  right-aligned, clipped at the left when zoomed, and sat outside code nodes but inside
  boxes; unfolding a level made dragged boxes overlap, folding left them far apart; dragged
  positions were not kept; and the one layout ignored crossing lines.
- **Decision:**
  1. *Looks.* Contexts indigo, containers teal and dashed, components violet, code slate
     with its health on its border, tests grey and dashed. Health of a box is told by its
     pills, not its border. The legend shows the levels, then health. Colours live in one
     table (`LEVEL_STYLE`) used by the graph and the legend.
  2. *Pills.* Inside the top edge of every node, code included (code nodes are taller, the
     name below the pills), on one left-aligned line, never wrapping: a narrower node drops
     the words first ("Test ready" replaces "Ready for test"), and the inset from the edge
     grows with the rounded corner as the graph is zoomed.
  3. *Layout.* Every map, not only large ones, draws and lays out only what is shown at its
     depth. Siblings sit in a grid of cells: columns as wide as their widest, rows as tall as
     their tallest, empty rows and columns take no room, so folded boxes pack together and
     unfolded ones push their neighbours apart, never overlapping. Zooming across a depth
     keeps the box under the middle of the view where it was.
  4. *Snap to grid.* A dragged node snaps into the cell under it, trading places with the
     node there, or opens a new row or column past the edge. The cells are the arrangement:
     they hold at every depth, which is what makes 8.1 possible.
  5. *Layout menu.* Automatic (as before), Left to right, Top down, Best fit; "Minimize line
     crossings" (tries swapping siblings in each grid, keeps a swap that lowers the count of
     crossing lines, until none helps or 1.5 s pass); "Forget where I placed nodes"; and
     "Save positions I place nodes in" (on by default).
  6. *Persistence.* The arrangement is kept per project in the browser
     (`kodehub.layout.design.<project>`), not on the server: it is a person's view, the graph
     itself does not change. Keeping it on the account (to follow a person between
     machines) is a later step.
- **Consequence:** Positions are cells, not points: a node cannot be left at an arbitrary
  spot (the review asked for that). The Configuration graph gets the same menu in section 12.
  UI-checked on khk8s (`app/cluster/s7-graph.spec.ts`): distinct fills per level, pills inside
  at four zooms, no overlap folded or unfolded, a drop that snaps and survives a reload.

## D-171 UI improvements 5–6: a project opens on its graph; the project is a node
- **Context:** Review 5.1–5.3 and 6.1–6.4. Choosing "All projects" jumped back to a project; a
  reload lost where the person was; the project icon's highlight was wider than the icon; and
  the project page (build spec C6.1, C6.4: "the web's front door") had no title or
  explanation, and once left it could only be reached again by the icon.
- **Decision:** The owner's review supersedes C6.1 and C6.4 as the landing: a project opens on
  its Design graph. The project is a node at the top of that graph, free-floating above its
  contexts with a quiet line to each (the review's choice between a container and a free
  node: free, so the graph keeps its shape and the project reads as the thing everything
  belongs to). It is drawn larger, in the accent colour, with no status badges. Clicking it,
  or the project icon in the project's header, opens the project's lightbox: Philosophy, the
  project's document (its README, with "Explore the code" one level at a time), Releases, and
  Settings (links that open the project, test schedule, releases and Git nodes of the
  Configuration graph). Each section has a heading and one line on what it is. A document
  opened as its own page still has its address (`#/doc/...`) and returns to the graph. The
  screen is kept in the browser (`kodehub.screen`), so a reload shows the same screen, and
  All projects stays All projects. C6.4's speed target now applies to opening the lightbox
  (the document is still read by key, once, and only when the lightbox opens); the e2e
  records it in `.kode/e2e/project-lightbox-ms.json`. Every fit of the graph keeps its
  content clear of the toolbar floating over the canvas.
- **Consequence:** The mark `kodehub:project-page-rendered` and the hold on other reads
  until the project page rendered are gone: the graph is the first screen, so its data is
  read at once. The e2e and UAT specs open the lightbox where they read the project page
  (not run here: they need the local Kind database). UI-checked on khk8s
  (`app/cluster/s5-project.spec.ts`).

## D-170 UI improvements 1–4: one hover-help, preferences on the account, two headers
- **Context:** The owner's walkthrough (`docs/reviews/20261217-Kodehub-UI-Improvements.md`,
  sections 1–4): click-to-expand "?" bubbles reflowed and collided with controls; project
  figures and the philosophy sat in the application's header, also on All projects; the
  account and Sign out sat in the project's header; the footer showed project settings on All
  projects; there was no tutorial mode, no delay setting, no way to change one's name or
  password.
- **Decision:** One hover-help (`components/ui.tsx`): `Hint` wraps an explained term, `Help` is
  a quiet inline "i" for help with nothing to hang it on. Both float in a portal on the body
  (never in the layout, never clipped), appear after the person's delay on hover or keyboard
  focus, and go when the pointer leaves; a click does nothing. The delay and tutorial mode are
  two inherited properties of `users` (`hover_help_delay` in ms, -1 never; `tutorial_mode`),
  set like the time zone and returned by `GET /api/me` under `ui`; unset means 2 s, or 0.25 s
  in tutorial mode, where explained terms are also underlined. `PATCH /api/me` also takes
  `display_name`; `POST /api/me/password` changes a person's password (the current one is
  required) and ends their other sessions. The application's header holds the logo and name
  (a link to All projects), the live status (it is the page's connection to the service, so
  it is the application's) and the person's menu (Settings, Security, Sign out last). The
  project's header holds the project switch, the tabs, and the philosophy and figures; on All
  projects only the switch, set to "All projects". The footer on All projects keeps only the
  database and the terminal. The time slider is shown only when the project has two or more
  stops to move between (with one it could do nothing: review 4.2 and 10.5). Shared pills,
  a lightbox title ("Type: Name", icon, pills at the upper right) and a modal lightbox, and
  one icon per node type, drawn on the canvas as images and in the page as SVG.
- **Consequence:** UI-checked with Playwright against the khk8s deployment
  (`app/cluster/`, a test account that is not the admin). The e2e specs were changed to hover
  instead of click and to open the user menu, but not run (they need the local Kind database).
  The agent backend, login and model stay in the footer until they move to the agents
  (review 4.3, 13.3). Found on the way: every service bootstraps the database, so an old image
  of one (here the scheduler) writes the old ontology's schemas back; rebuild every Rust
  image when the ontology changes.

## D-169 Where the images come from is three settings: prefix, tag, pull policy
- **Context:** The jobs the hub starts named their image in code (`kodehub/<name>:dev`) and
  were never fetched (`imagePullPolicy: Never`): right for Kind, where the images are loaded
  into the node. On khk8s (D-168) the nodes fetch from a registry, and it worked only because
  the nodes were told to look for `docker.io/kodehub/...` in the cluster's own registry and
  the installer fetched every image onto every node first. The owner asked for the registry
  prefix, the tag and the pull policy to be configurable, so images can later be published
  (GHCR, Docker Hub) under versioned tags.
- **Decision:** `kodehub-runner` reads `KODEHUB_IMAGE_PREFIX` (default `kodehub/`),
  `KODEHUB_IMAGE_TAG` (`dev`) and `KODEHUB_IMAGE_PULL_POLICY` (`Never`) once, when the
  runtime is made; the defaults are what the code did before. The prefix is used as written,
  so it carries its own last `/` and can also be a name prefix. The older settings that name
  one image in full win over them. A pull policy Kubernetes does not know stops the start
  instead of failing the first job. The manifests of `core-orchestrator` and `core-worker`
  take the three from an optional ConfigMap `kodehub-images` (`prefix`, `tag`, `pull-policy`).
  The services' own images stay written in `deploy/k8s/core/`; a deployment changes them with
  Kustomize (`images` and one patch), described in `deploy/README.md`. No setting for a pull
  secret: the service account carries it.
- **Consequence:** Kind and `make check` are unchanged (no ConfigMap, the defaults). The
  `image` field of a project's default container images (`test_types.rs`, `deploy.rs`) still
  says `kodehub/...:dev`: no job reads it, so it is a label that can differ from the image
  that ran; proposed fix when it matters, write it from the settings. Tested as a unit
  (`job_images_follow_the_prefix_tag_and_pull_policy_settings`) and on khk8s.

## D-168 The hub can keep its graph in an existing ArangoDB system, as a user of its own
- **Context:** Deploying to a real cluster (khk8s, three machines, Talos) that already runs an
  ArangoDB cluster for several applications. The owner's rule there, and the request: Kodehub
  uses an existing ArangoDB system when one is named and brings its own server only when none
  is; it signs in as one user of its own for every read and write, never as `root`. Three
  things in the store ruled that out: the database client trusted only the public
  certificate authorities (the cluster serves TLS with its own); at start the hub created its
  database through `_system`, which a user with rights on one database may not do; and in a
  cluster a traversal over edge collections fails unless it names its vertex collections
  first (ArangoDB error 1521, tried on that cluster, also in a database with one shard).
- **Decision:** Three changes in `kodehub-store/src/arango.rs`, none of which changes what a
  single server is sent. `KODEHUB_ARANGO_CA_FILE` names a PEM file trusted in addition to the
  public authorities. `ensure_database` accepts being refused (401 or 403) when the
  configured database answers: whoever installed the hub made the database and the user.
  When the store connects it asks the server's role; behind a coordinator every traversal
  (`OUTBOUND`, `INBOUND`, `ANY`) is sent with `WITH` and every document collection. The
  database is expected to be made by the installer with one shard for everything
  (`sharding: single`) and the replication the owner wants: unique indexes over fields other
  than the key, and the store's multi-collection transactions, need the one shard. The
  installer that does this is outside this repository for now
  (`~/dev/talos_khk8s/kodehub/install.sh`: an existing system or the hub's own; create,
  upgrade, or replace with a dump); `scripts/k8s.sh` (Kind) is unchanged and still runs the
  hub's own server as `root`.
- **Consequence:** Tested as a unit (`a_traversal_names_its_vertex_collections_only_in_a_cluster`)
  and by the end-to-end smoke test on khk8s against the three-node ArangoDB cluster. Not
  covered by `make check`: no ArangoDB cluster runs in Kind, so a new query that only a
  cluster refuses would pass the checks; proposed fix, a cluster in the Kind checks. The
  list of collections named by `WITH` assumes they all exist, which holds after the schema
  bootstrap. Backup and restore (`kodehub backup`) against a cluster are not tried.

## D-167 A release's cached tree is told from the tree of an earlier project of the same id
- **Context:** Found in the S12 fix round, on the live hub. The KodeHub project was deleted
  and created again; the hub gave it the same id (`kodehub_2`), so its release has the same
  id too, and after one accepted change the same tree revision as the release of the
  project before it. Each process caches a release's tree by release id and revision. The
  scheduler had read the earlier project's tree, kept using it, and failed every ten
  minutes with "schedules for kodehub_2: invalid: bad code node: invalid type: null": the
  versions its cached tree named were deleted. The project got no schedules. The
  orchestrator was not affected (a process that writes a tree replaces its cache entry).
- **Decision:** A cached tree also carries when its release was created, and is used only
  for a release created at that moment. Project ids are still taken again after a delete
  (not changed: an id is the name a person sees in links and settings).
- **Consequence:** Tested in `kodehub-store/tests/b1_releases.rs`
  (`a_project_made_again_under_the_same_id_is_not_read_from_the_tree_cached_for_the_first`:
  two stores with their own caches on one database; without the fix it fails with the
  error above). One more small read per tree load.

## D-166 The hub still cannot build the KodeHub workspace; its tests are run by the project's worker (for the owner)
- **Context:** S12 fix round. The verifier asked for one code change accepted into the release
  of the KodeHub project, by either of two routes: build the workspace render (D-153), or let
  formal results reported by the project's own worker satisfy the acceptance gate.
- **Decision:** The second route (D-162). The workspace render stays deferred: rendering a
  multi-crate Cargo workspace with its features, build scripts, the TypeScript application
  and the files kept whole is a piece of work of its own, not a UAT fix, and nothing in the
  build spec's steps S1 to S12 asks for it. `hub_runs.testing` and `hub_runs.build_release`
  stay false for the KodeHub project.
- **Consequence:** What the hub does not do for KodeHub: run its tests, build its images,
  deploy it. What it does: hold the graph, queue and lock the work, hand each change to the
  project's own review agent, hold the change at `testing` until the project's worker has
  reported a formal pass of every affected test with the change applied, and accept it into
  the release all or nothing. The worker here is `scripts/uat/report-tests.py --work-item`,
  which reports what `cargo test` printed in the repository; the hub trusts a worker
  identity for that (O-7) and cannot check that the run really had the change applied.
  Proposed fix for later: the workspace render, after which `hub_runs.testing` can be on.

## D-165 A new work item lists the requirements up to its context, and a new file carries its whole name
- **Context:** Found in the UAT. (1) A new work item on a code node listed about 180
  acceptance tests: every requirement up the whole chain, including the 170 or so attached
  to the project node (hard rules and decisions). (2) `kodehub new-file
  kodehub_core__nodefile__tests__x.rs` registered the test under the name the item has in
  the file (`x`), while the import names the same test `kodehub_core::nodefile::tests::x`;
  the worker's report by full name then found no such test.
- **Decision:** (1) The default acceptance list of a work item is the target's own tests and
  the requirements that apply to the target or to what it is inside, up to its context
  (as before, `s6_workflow.rs`), without the ones that apply to the whole project. Those
  still apply to the change (the acceptance gate is not changed, and the node's inherited
  requirements show them); they are just not copied into every item. Only a target with
  nothing nearer takes the project's. A caller that names its own list is not affected.
  (2) A new file named like its neighbours,
  `<package>__<module>__<item>.<ext>`, gives the node the whole name
  (`nodefile::name_from_file`); a file named only after its item keeps the short name, as
  before. The CLI's intro says so.
- **Consequence:** Tested in `s12_handoff.rs` (`a_new_item_names_the_requirements_up_to_its_context_and_a_new_file_its_whole_name`)
  and `nodefile.rs`. A work item made before this keeps the list it was made with.

## D-164 Locks: released when the change is handed in; an agent that just stops keeps them for three heartbeats (for the owner)
- **Context:** Found in the UAT: the lock on `components/kodehub_2.core-nodefile` was still
  there after the agent had submitted and its process had ended. (The verifier could not see
  it: the list is `GET /api/workflow/locks`, not `/api/locks`.)
- **Decision:** `submit` that hands the work item in (state `in_review`) removes the locks
  that session took for that work item: the change is with the reviewer and the tests now,
  and the nodes are free for the next item. Not changed: an agent process that ends without
  handing in keeps its session, its claim and its locks until three heartbeats are missed
  (H-10, the lease). That is the spec's rule and `s6_cli.rs` tests it ("not ended by the
  exit itself"): an agent whose process is restarted within the lease goes on where it was.
- **Consequence:** Tested in `s12_handoff.rs` (the lock list is empty after the hand-in). A lock
  taken without naming a work item is not released by a hand-in; it ends with the session.
  If a change comes back for rework, the agent that takes it locks again (the intro says so).

## D-163 Test cadence: a level can be off, a waiting run is not queued again, and a full report from outside finishes it
- **Context:** Found in the UAT (D-160 left it open). With `hub_runs.testing` false the hub
  still planned 63 schedules for KodeHub. The daily project run cannot be paused (v0.1 spec
  §11.3: always kept), so every day one more `test_run` joined the queue and nothing took
  it. `scripts/uat/pause-schedules.py` paused the others one by one.
- **Decision:** (1) In `test_cadence`, `component_hours`, `container_hours` and
  `context_hours` accept `"off"` next to a number of hours: the level then has no timer and
  its schedules are disabled with the reason "this level is off in the test cadence".
  `project_hours` cannot be off, and 0 stays an error (removing a key still means "the
  default", as documented). The Configuration screen has an "off" box on those three rows.
  (2) A schedule whose last run is still queued does not queue another: it moves its next
  due time on, counts the skip (`skipped`) and shows since when it waits (`waiting_since`).
  (3) When a project's worker reports results from outside for every test of the release
  (`POST /api/test-results`), the scheduled project run that waited since before that
  report is finished with those results: where the hub does not run the tests, that report
  is the daily run.
  (4) A change accepted on the worker's results queues no run "on landing" where the hub
  does not test the project: the gate has just taken formal results for exactly those
  versions and closure hashes. (Where the hub tests, a landed version is tested at once, as
  before; `s10_system.rs`.)
- **Consequence:** The KodeHub project sets the three levels off (`create-kodehub.sh`), so it
  has one test schedule, the daily project run, and at most one run waiting.
  `pause-schedules.py` is removed. Not done: the hub does not turn the levels off by itself
  when `hub_runs.testing` is false, because a project's own worker may well take component
  runs (`kodehub-worker` claims `test_run` items); the owner chooses. Tested in
  `s6_queue.rs`, `s12_handoff.rs`, `settings.rs`, `settingsMeta.test.ts`. Two schedule
  properties added to the ontology.

## D-162 A submitted change goes to the project's own review agent and worker when the hub runs neither (supersedes D-159's "not changed")
- **Context:** S12 fix round; D-159 recorded the defect. `hub_runs.agent_roles` was honoured
  only where the hub claims queued work. After `kodehub submit` the engine started its own
  review agent whatever the setting said, recorded "review: failed" when that agent could
  not start, and no change handed in through the CLI could be accepted in a project whose
  tests the hub does not run.
- **Decision:** The engine asks `hub_runs` at each step of a proposal.
  (1) Review. If the hub does not run the `review` role, it queues a work item of agent type
  `review` (kind `review_change`, once per state of the proposal) and waits. An agent of the
  project claims it through the CLI like any work, reads the proposal, and answers with
  `POST /api/work-items/{key}/proposal/reviews` (MCP `submit_review`). The hub takes that
  answer as the blind review when the caller's session holds the review item, is not the
  session that handed the change in (it is refused the claim, and `next` does not offer it),
  and the proposal has not changed since the item was queued. The review is recorded with
  source `project_reviewer`. Blindness here means another session with its own context: the
  hub cannot see into a customer's agent, so it cannot prove more.
  (2) Rework. If the review asks for changes and the hub does not run the `coding` role, the
  coding work item goes back to `queued` with the findings in `task.rework`; the agent that
  takes it gets the change as handed in on `checkout`, and hands in again.
  (3) Tests. If `hub_runs.testing` is false, the hub runs nothing and waits at `testing`
  until every test the change affects has a formal result for the proposed versions,
  reported by a worker of the project (`POST /api/test-results` with `work_item`). A fail
  goes back as rework; while results are missing the proposal says which
  (`waiting_for: "test_results"`, `missing_tests`). The acceptance gate itself is unchanged
  (hard rule 6): every affected formal test passes, the blind review passed, no orphan code.
  (4) With `blind_review` off the `reviewing` state is passed through without any agent.
  (5) An agent that could not be started is logged "not run", never "failed".
  (6) With `hub_runs.build_release` false the hub does not warm a build after acceptance.
- **Consequence:** Tested in `crates/kodehub-server/tests/s12_handoff.rs` with a recorded
  flow and no model credential. A project that leaves the review role to its own agents and
  has none waits at `reviewing` with a queued review item, visibly, and never with a failed
  review. A person may still answer a review from the UI; that is advisory, as before, and
  does not pass the gate. Where the hub runs the roles (the default) nothing changes.
  Not done: `kodehub-worker` (the worker a customer runs in a cluster) is not asked to test
  a change that is still a proposal; it tests the release (`test_run` items). The tests of
  a change reach the hub through `POST /api/test-results` with `work_item`, from whatever
  ran them. Other roles the hub does not run for a project (`test_author`,
  `documentation`) wait in the queue for the project's own agents, as they did.

## D-161 The S3 check removes its buckets; what it had left behind filled the cluster's disk
- **Context:** Found in the UAT, when `make check` failed at the cluster smoke test ("the
  object store switch failed"). `s5_seaweedfs.rs` makes two buckets a run
  (`kodehub-test-<time>` and `…-own`) and never removed them. SeaweedFS gives a bucket seven
  volumes of 1 GB and allocates each in full, so every `make up` and every `make check` took
  14 GB of the Docker disk for good. After 48 runs 93 test buckets held 648 GB, the disk
  (911 GB, shared by everything in Docker) was 100% full, SeaweedFS had marked its volumes
  read-only and refused every write.
- **Decision:** `scripts/k8s.sh seaweed-check` removes every bucket named
  `kodehub-test-<digits>` or `kodehub-test-<digits>-own` before the test (what an interrupted
  run left) and after it, through SeaweedFS's own shell in its pod
  (`s3.bucket.delete`); `scripts/k8s.sh sweep-test-buckets` does only that. No other bucket
  is touched. In the UAT the 93 buckets were removed this way (216 GB used afterwards) and
  the SeaweedFS deployment was restarted once (`kubectl rollout restart`), because it kept
  its volumes read-only after the space came back.
- **Consequence:** The check leaves the store as it found it (shown by the run: "2 test
  bucket(s) removed", 28 volumes before and after). Left as they are: the bucket
  `verif-s7-1797000832` of an earlier verifier run (7 GB), and the 1 GB allocation per
  volume itself, which makes the three buckets of the product (`kodehub-objects`,
  `kodehub-cold` and the default collection) cost 21 GB of disk for a few megabytes of
  objects. A smaller volume size is a setting of the SeaweedFS deployment
  (`-master.volumeSizeLimitMB`); it is not changed here, since it only concerns a laptop.
  A hub that ran out of object-store space said only "the object store switch failed"; the
  orchestration agent does not watch the store's free space (later work).

## D-160 Schedules: a person's pause is kept, and many schedules are drawn as one node per level
- **Context:** Found in the UAT. The KodeHub project has 155 components; the default cadence
  gave 61 of them a test schedule. (1) Pausing a schedule lasted until the cadence was
  planned again: `upsert_action_schedule` wrote `enabled: true` over it. (2) The
  Configuration graph drew one node per schedule in one row, which made every node on it
  too small to read.
- **Decision:** (1) A pause by a person sets `disabled_reason: "paused"`; planning the cadence
  again changes the interval and keeps the pause, and the "not ready for test" sweep leaves
  it alone. Resuming clears it. (2) Above 12 schedules the Configuration graph draws one
  node per level ("component runs · 61 schedules · 0 active"), which opens the list of its
  schedules, each with its own Pause and Test now. At 12 or fewer nothing changes.
- **Consequence:** Tested in `s6_queue.rs`, `settingsMeta.test.ts` and
  `app/e2e/import_large.spec.ts`. Not changed: a project whose `hub_runs.testing` is false
  still gets schedules, and their runs wait in the queue for the project's own worker; where
  there is none they wait for ever. Queued as later work in KodeHub.

## D-159 A submitted change is reviewed by the hub's own agent, whatever `hub_runs` says (for the owner)
- **Context:** Found in the UAT (plan S12). `hub_runs.agent_roles` says which agent roles this
  installation runs for a project; the KodeHub project sets it to none, because its agents
  are started on the owner's machine through the CLI. The setting is applied where the hub
  claims queued work. It is not applied after `kodehub submit`: the proposal goes to
  `reviewing` and the hub's engine starts its own review agent at once (and, when the review
  asks for changes, its own coding agent, which rewrites what the customer's agent handed
  in). In the cluster that agent needs the project owner's model credential; without one the
  proposal stops with "blocked: no Claude subscription token is configured for this
  project's owner".
- **Decision:** Not changed in this pass: sending a review to the customer's own review agent
  (a queued `review` work item, claimed through the CLI, answered with
  `POST /api/work-items/{key}/proposal/reviews`) changes the engine's state machine and the
  rework loop, and is more than a UAT fix. Recorded as a defect, with the fix proposed here
  and queued in the KodeHub project as later work.
- **Consequence:** With blind review on (the default), a change handed in through the CLI
  waits in `reviewing` until the owner stores a model credential in Configuration →
  Credentials (the hub's review agent then runs in a container), or turns `blind_review` off
  for the project. `docs/12-uat-kodehub-in-kodehub.md` says so under "What does not work yet".

## D-158 The KodeHub project: who owns it, what the hub runs for it, where later work goes
- **Context:** The UAT creates a project named KodeHub that holds this repository. The owner's
  account (`stephen`) exists in the hub and its password is not known to the build; one
  release stream has one open release and no future release nodes (D-142); the task asks for
  later work "attached to future releases".
- **Decision:** (1) A new account `uat` creates and owns the project; its generated password is
  in `.kode/uat/credentials` (mode 600, never in Git) and the project is shared with
  `stephen` as admin. The system admin an earlier smoke test left behind made `stephen` and
  `uat` system admins through the new API of D-157. (2) `hub_runs` for the project is
  `{testing: false, build_release: false, agent_roles: []}`, set before anything is queued:
  the hub's own agents take no work of this project (agents are started with
  `kodehub agent start`), and the hub does not build or test it, because it cannot (D-153).
  Its tests are run with cargo in the repository and reported as formal results from
  outside (O-7, `POST /api/test-results`, by the worker identity `uat-ci`;
  `scripts/uat/report-tests.py`). The hub's own component test schedules are paused; the
  daily project run cannot be (spec §11.3) and queues one run a day for a worker the
  project does not have. (3) Later work (O-10, H-27, and the open rows of
  `docs/11-build-spec-audit-and-plan.md`) is a queued work item of low priority (10) with
  `task.release: "after 0.1"`, verified by the requirement it comes from. A release node for
  a future release would break D-142.
- **Consequence:** The owner signs in as `stephen` and sees KodeHub among their projects, or as
  `uat` with the stored password. Moving ownership to `stephen` is one `PATCH
  /api/projects/{id}` by an admin when the owner wants it.

## D-157 A system admin makes another person a system admin
- **Context:** The first account of a hub is its system admin, and nothing could make a second
  one. In the hub in use the first account was one a smoke test had left behind, so the
  owner's own account could not take a hub backup, choose the object store or see the
  Configuration graph's hub nodes.
- **Decision:** `PUT /api/users/{user}/admin {"admin": true|false}`, for a system admin signed
  in as a person (not a token of an agent). Only people can be admins, and the last admin
  cannot be removed (409).
- **Consequence:** Tested in `s2_http_auth.rs`
  (`a_system_admin_makes_another_person_an_admin`). There is no screen for it yet: it is an
  API call.

## D-156 A wrapped agent finds the CLI that wraps it
- **Context:** The intro tells an agent to run `kodehub checkout` and `kodehub submit`. The
  wrapper (`kodehub agent start`) started the agent with the caller's PATH; where the CLI
  was not installed on the PATH (a build tree, a download) the agent could not run it, and
  the tests set `KODEHUB_BIN` themselves, which hid this.
- **Decision:** The wrapper puts the directory of its own executable first on the agent's PATH
  and sets `KODEHUB_BIN` to the executable.
- **Consequence:** Tested in `s6_cli.rs` (the wrapped command runs with a bare PATH and no
  `KODEHUB_BIN`, and finds both).

## D-155 File names in a checkout: whole files, and names that differ only in case
- **Context:** A checkout writes one node per file, `<name>.<ext>` with `::` written `__`. Two
  things broke on this repository: a whole file (D-152) has a path for a name, and 21 pairs
  of nodes in one component differ only in case (`Submit` the request type, `submit` the
  handler). On macOS and Windows the second file of a pair overwrote the first, and
  `kodehub submit --partial` then reported 3045 unchanged files of 3066 without a word about
  the 21 it never saw.
- **Decision:** A whole file keeps its own name with its folders written `__`
  (`app/src/App.tsx` is `app__src__App.tsx`), so the extension still names the language.
  Of nodes with the same parent whose keys differ only in case, every one after the first
  (in key order) carries its place in the file name: `…__submit~2.rs`. The place comes from
  the node keys, so it is the same in every checkout and in the Git export.
- **Consequence:** Tested in `s9_git.rs`. The whole project round-trips on a file system that
  ignores case (C-8, `docs/12-uat-kodehub-in-kodehub.md`). The CLI still does not check that
  two files it writes are the same file to the file system; with this rule the hub no
  longer sends such a pair.

## D-154 A project of thousands of nodes: import in batches, and a Design graph that opens folded
- **Context:** Importing this repository (about 3,070 units) took more than ten minutes and the
  Design graph could not draw it: acceptance wrote each node in its own request, `GET
  /api/map` took 142 s and node health 68 s (each walked every edge once per node), and
  Cytoscape laid out 3,000 nodes in one row. CLAUDE.md lists performance at large scale as a
  non-goal; a project the size of the product itself is not large scale.
- **Decision:** (1) Acceptance of new nodes, their versions, edges and tree placement is
  written in batches inside the same transaction (`insert_many_ignore`, 500 documents a
  request, every document still validated against the ontology). (2) The map and health
  reads index the edges once and load the view once. (3) A map with more than 400 code
  nodes opens folded at Containers; only what is shown is drawn and laid out; a double-click
  unfolds a container to its components and a component to its code; the search unfolds
  the way to what it finds. Smaller maps open exactly as before (D-087's rendering is
  untouched).
- **Consequence:** The import takes about 10 s on the deployed hub, the map 1.1 s and health
  0.8 s. Tested in `mapModel.test.ts` and `app/e2e/import_large.spec.ts`. Above a few tens
  of thousands of nodes the map would need paging; not built.

## D-153 The hub cannot build code imported from a workspace; a bundle that never built is not a regression
- **Context:** Found in the UAT. The hub builds a test by rendering the test and everything it
  reaches into one flat crate (v0.05 design, `kodehub-render`). That works for code written
  in the graph. Code imported from a real repository is not expressible this way: nodes are
  named `package::module::Item`, a file's `use` lines, constants, statics, type aliases and
  macros are not nodes, and other crates (serde, tokio) are not in the bundle. Every formal
  test of the imported code fails with "build failed". Within ten minutes of the first
  import the scheduled runs had queued 181 `fix_failure` work items of priority 100.
- **Decision:** (1) Not fixed in this pass, and said plainly: the hub cannot build or test this
  repository from its graph. The fix is to keep what a file has beside its items (a file
  node that holds the `use` lines and the other items in order, with the decomposed items
  as its members), to render a workspace as its own crates and files, and to build it with
  its dependencies in the build container. That is a release of its own; it is queued in the
  KodeHub project as later work. (2) Fixed: a test whose bundle does not build and that has
  never run formally is recorded as failed and is not a new failure. No rework is queued and
  no agent is blamed, on the first run or later; nothing worked before, so nothing regressed.
  A test that passed once and then fails, or fails to build, is a regression as before.
- **Consequence:** Tested in `s7_containers.rs`
  (`code_that_never_built_fails_without_queueing_rework`). In the KodeHub project the tests
  of imported code show as failed (the build's own message is in the test log), and hard
  rule 6 therefore refuses every change to imported code: its affected formal tests cannot
  pass. Requirements, use cases, decisions, documents, planning and the release can be
  worked on in KodeHub now; changes to its code through the gate cannot, until the
  workspace build exists. A wrapped agent can still report the tests it ran in the
  repository (`report_test_results`); the report is kept with the work item and does not
  decide acceptance.

## D-152 What a Git import reads and how it names it
- **Context:** `kodehub import` was written for one small package. This repository is a Cargo
  workspace of twelve packages with a TypeScript application, shell scripts, YAML manifests
  and Dockerfiles; names repeat across packages (`main`, `Config`, `tests::…`), and files in
  other languages were left in staging and never became nodes.
- **Decision:** (1) In a workspace of more than one package a Rust item is named
  `package::module::Item` (package name with `-` written `_`, as Rust does); one package
  alone keeps its short names. (2) A file in a language the importer does not decompose is
  one code node of kind `module` (new `Kind::Module`; languages typescript, javascript,
  shell, yaml, toml, json, css, html, dockerfile, makefile, sql, text added to the ontology),
  named by its path in the repository; so is a Python file with no top-level function or
  class. A file over 512 KiB, or in a language not listed, is not imported (H-3). (3) In a Git work tree
  the files read are the ones Git tracks or would track (`git ls-files --cached --others
  --exclude-standard`): a new file not yet committed comes in, an ignored one does not.
  (4) Calls are inferred from the names a body uses, resolved from the nearest module
  outwards. `x.name(…)` counts only when `name` is a method in the graph and is not a
  standard-library method name (`map`, `collect`, `is_empty`, … : a stop list), which
  removed about 1,700 false edges. (5) A test hangs by `tested_with` from the code it calls;
  a test that calls none hangs from the component its mapping says it `exercises`. (6) An
  import creates no triggers or agent work beyond its own work item.
- **Consequence:** 3,066 units of this repository become 2,683 code nodes and 383 tests with
  no orphan. Inference by name is approximate: a call through a trait object or a macro is
  not seen, and two methods of one name in one module resolve to the first. `docs/ontology.md`
  lists the new kind and languages.

## D-151 The person who imports can supply the C4 mapping
- **Context:** §13.1 has the import agent propose the mapping of imported units to contexts,
  containers and components. That needs a model credential and an agent run; for a
  repository whose architecture is already written down (this one: `deploy/README.md`, A1.1,
  A7) the person importing knows the mapping, and tests must pass with no model at all.
- **Decision:** `kodehub import <path> --mapping <file>` sends the mapping with the units
  (`POST /api/git/import` field `mapping`: contexts, containers, and components with the
  files or unit ids of each, an optional description, and for a component of tests the
  components it `exercises`). The hub applies it in the same request through the same
  proposal and acceptance path the import agent's answer takes; the import work item is
  created and finished, and no agent is asked. Only a person may send a mapping (403 for an
  agent's token). Units no component names go to a component "unmapped imported code".
  `--dry-run` prints what would be sent, which is what `scripts/uat/mapping.py` reads.
- **Consequence:** Tested in `s9_git.rs` (`the_importer_supplies_the_mapping_when_no_agent_can`).
  Without `--mapping` the import agent is asked, as before.

## D-150 C-2 against C-29: the CLI's MCP endpoint serves the one catalogue (for the owner)
- **Context:** C-2 asks for a small tool surface on the CLI's MCP endpoint (intro, next work,
  claim and heartbeat, intent, lock, check out, submit, report results). The endpoint serves
  the whole catalogue (62 tools), including deploy, freeze and hub administration. C-29 asks
  for identical tool signatures on the CLI's endpoint and the gateway's, a contract test and a
  drift check. D-138 point 4 chose one list over two. The second review reported it again as a
  contradiction of C-2's wording.
- **Decision:** Not changed in this pass. The finding is real as a reading of C-2 and is not
  closed. What a caller can do is limited by its credential, not by the list: a wrapped
  agent's session token is scoped to its project and to write permission at most, and each
  call is checked against the caller's permissions (hard rule 8), so a tool on the list that
  the caller may not use answers with a refusal. A second, shorter list for wrapped agents is
  possible without breaking C-29 (the signatures of the tools on it would stay identical), but
  it changes `docs/mcp-contract.json`, `scripts/check-mcp-drift.sh` and what agents already
  written against the endpoint can call, and which read tools an agent keeps is a product
  choice.
- **Consequence:** C-2 stays "done, with a limit" in `docs/11-build-spec-audit-and-plan.md`.
  **For the owner:** decide whether a wrapped agent's `tools/list` is cut to the eight
  workflow tools (plus the read tools), with the drift check comparing signatures per tool
  instead of the two lists.

## D-149 The Requirements tab stays (for the owner)
- **Context:** C6.9 says no extra tabs and no panels that duplicate the node's popups; C2.4
  says requirements live on Design graph nodes. The Requirements tab shows the requirement
  list with its editor, the philosophy editor and where requirements attach; the same
  requirements open from a node's pill. D-087 and D-090 kept the four tabs and read C6.9 as
  forbidding new ones, without a reason why this screen cannot live on a node. The second
  review called it a judgement call on a recorded decision, not a defect.
- **Decision:** The tab stays in this pass. The reasons, which the earlier decisions did not
  give: (1) it is the only place that lists every requirement of the project at once,
  including requirements attached to no node yet, which no node's popup can show; (2) the
  build spec names the tabs it removes (C2.4 and C4 step 17: Settings, Releases and Use
  Cases) and the Requirements tab is not among them; C2.4 says requirements "also" live on
  Design graph nodes, so removing the tab is a change to the product's shape that the spec
  does not ask for in words; (3) nothing on it writes
  anything a node's overlay does not also write through the same API, so it cannot disagree
  with the graph. What it duplicates is the editor, which since D-141 is the same component
  as the one opened from a node.
- **Consequence:** No code change. **For the owner:** if C6.9 is meant to remove the screen,
  the list of all requirements and the philosophy editor need a home on the project node of
  the Design graph first; that is a design change to be asked for, not a gap to close alone.

## D-148 A work item's target is a node of a known type (tightens D-098)
- **Context:** H-6 says every work item names a target node and its acceptance tests, checked
  deterministically. D-098 relaxed two things: a signed-in person may queue with no
  acceptance tests, and that the target exists is not checked. The second review queued
  `symbols/<name>` (no such type of node) and got a queued item.
- **Decision:** The target's type is checked for every caller: the part before the slash must
  be a node type of the ontology (`check_new_work`, `crates/kodehub-store/src/workflow.rs`),
  else 400 "`symbols` is not a type of node". The two relaxations of D-098 stay, for the
  reasons given there: planning work is queued about nodes that are still to be made (the
  kickoff chain queues work for containers a planner has only named), and a person's first
  request comes before any test exists; an agent's item is still refused without acceptance
  tests.
- **Consequence:** `crates/kodehub-server/tests/gaps_pass2_api.rs`:
  `a_work_items_target_is_of_a_known_type`. `s9_orchestration_agent.rs` queued its items at
  `symbols/s{i}` and now uses `code/s{i}`. H-6 remains "done, with a limit": existence of the
  target and a person's empty list are not checked.

## D-147 Who does an agent role's work is chosen in the UI; sessions, locks and negotiations are shown
- **Context:** (a) Under default settings the hub's own engine takes queued work of every
  role, so an agent a customer starts with the CLI is not offered it. Handing a role to your
  own agents meant writing `hub_runs.agent_roles` through the API; the web app said the
  setting was "set by the hosted service". The hub's own agents have no CLI session, no
  heartbeat and no locks of their own (D-138 points 2 and 3). (b) The web app showed no
  locks, wrapped-agent sessions or negotiations (D-114 listed the screen as not built).
- **Decision:**
  1. Every agent type node of the Configuration graph that is a role of `hub_runs` has a row
     "Who does this work": this hub's own agents (default) or my own agents through the
     Kodehub CLI. It writes `hub_runs.agent_roles` at the project and keeps the other parts
     of the setting; all eight roles is stored as null, as the default is. Custom types and
     the import agent go with planning, as on the server, and the help says so.
  2. The default is not changed: a new project still builds with the hub's own agents and
     nothing else installed. The hub's own agents still run inside the orchestrator without
     a CLI session or locks of their own (D-138 stands: locks bind them, a tree
     compare-and-set guards their writes). Making them wrapped CLI agents is not done here.
  3. The Work tab has a card "Agents at work": wrapped sessions that are alive (ended ones
     on request), each live lock with its holder, work item and end time, and every
     negotiation with its state and outcome. A locked node carries a padlock badge on the
     Design graph that names the holder. Sessions and negotiations are about agents and not
     about one node, so they are on the Work tab beside the queue, not on a node.
- **Consequence:** `app/src/lib/settingsMeta.ts` (`hubRoleOf`, `hubRunsAgent`, `withHubRole`,
  unit tests in `settingsMeta.test.ts`); `ConfigurationScreen.tsx` (`agent-runs`);
  `WorkScreen.tsx` (`LiveAgents`); `NodeBadges.tsx` (`badge-lock-*`). Playwright
  (`app/e2e/s3_ui.spec.ts`): "A5.5 who does an agent type's work is chosen on its node" and
  "H-8 H-10 H-11 the Work tab shows the agents connected through the CLI…". **For the
  owner:** whether Local should default to the customer's own agents (A1.1) and whether the
  hub's own agents should run as wrapped sessions (C-24, F-2) remain open, as in D-138.

## D-146 UI and sync repairs of the second review
- **Context:** The second review found: badges and documentation buttons were dropped from
  small nodes of the Design graph (C3.1, C6.8); badges were a fixed size and covered
  neighbouring labels when zoomed out, and the graph ran under the "Start the build" bar
  (C3.4); the path pill could not be cleared with × while the requirement's editor was open
  (C3.3); a new agent type's name was not validated, so a space gave a 500 with a raw
  database message (C1.6, C2.1); a Git sync at container granularity did not write the
  context's README that the root README links to (C-15, C-16).
- **Decision:**
  1. Badges are drawn on every node at every size. They scale with the graph's zoom between
     0.55 and 1 (`badgeScale`), never smaller, so they stay readable and can be hit; their
     offset above a code node scales with them. A box's row is inside its top edge and a
     code node's row is just above the node, so the two covered each other when a node sat
     at the top of a box (a real click on the box's test badge then hit the node's badge):
     when they would, the box's row is drawn on the box's top edge instead
     (`data-on-edge`). Below a zoom of about 0.54 the rows of neighbours can still touch,
     because the badges no longer shrink.
  2. While the "Start the build" bar is shown, the graph's canvas ends above it, so a fit
     never puts a node under the bar.
  3. Opening a requirement lights its path once. Clearing the pill is not undone by the open
     editor.
  4. An agent type's name is `custom:<name>`, the name being letters, digits, `-` and `_`,
     starting with a letter or digit, at most 40 characters. The form says so and does not
     send a refused name; the hub answers 400 with the same rule (`agent_type_name_error`).
  5. A sync of one container (or component) also holds the files that belong to the context
     above it and to no container (its README), so every link of the root README leads to a
     file (`Scope::holds`, `crates/kodehub-cli/src/sync.rs`).
- **Consequence:** Playwright (`app/e2e/s3_ui.spec.ts`): "C3.1 C6.8 small nodes keep their
  badges…", "C3 the Start the build bar does not cover the graph", "C3.3 the path pill is
  cleared with × while the requirement's editor is open…", "C1.6 C2.1 a new agent type's name
  is checked…". Rust: `gaps_pass2_api.rs` `a_new_agent_types_name_is_validated`;
  `kodehub-store` `agents::name_tests`; `s8_git_sync.rs`
  `a_container_sync_carries_the_readme_of_its_context`; the unit test of `Scope` in
  `sync.rs`. Vitest: `labels.test.ts` (`agentTypeNameError`).

## D-145 A10.2 properties that had no way in; `created_by` is a reference; `written_against`; a context hangs from the project
- **Context:** The second review found: (a) optional and system properties of A10.2 that
  nothing could set (`users.email`, `remote_agents.profile` and `last_seen_at`,
  `secrets.expires_at`, `builds.size_bytes`) and work-item properties the ontology said were
  "held inside proposal today" (`plan`, `change_log`, `review_findings`, `test_results`);
  (b) `created_by` holding bare words (`seed`, `human`, `kodehub`) where N-8 and D-085 say a
  reference or `system`; (c) `PUT /api/documents` accepting any string as `written_against`
  (DOC-4); (d) a context made through `POST /api/nodes/contexts` hanging from nothing (N-20).
- **Decision:**
  1. `email` is given at registration or with `PATCH /api/me` (checked for shape; null
     removes it). A remote agent's `profile` is given when it is made or with
     `PUT /api/agent-users/{key}/profile`; it is stored as a reference (a URL or id without
     spaces) and the hub does not fetch it. `last_seen_at` is written by the authentication
     layer when a remote agent calls, at most once a minute. A credential takes
     `expires_at` (RFC 3339, in the future); past it the credential is listed as expired and
     handed to nothing. `size_bytes` is recorded for artifacts kept in object storage and
     left out (not null) for others.
  2. A work item carries `plan`, `change_log`, `review_findings` and `test_results` as its
     own properties, written when the proposal is (they are also still inside `proposal`,
     which readers of the API already use).
  3. `prepare_insert` replaces a `created_by` that is neither `system` nor a
     `<collection>/<key>` id with the caller's id; the routes that passed words now pass the
     caller.
  4. `written_against` must be a version of the documented node (a release: itself; the
     project: none), else 400.
  5. A context made through the generic node API is placed under the project by a
     `contains` edge, like one made on the Design graph. `check_invariants` reports any
     context, container, component or code node no `contains` edge leads to.
- **Consequence:** `gaps_pass2_api.rs`: `optional_and_system_properties_of_a10_2_have_a_way_in`,
  `created_by_names_a_node_or_system`, `the_documents_api_checks_written_against`,
  `a_context_made_through_the_node_api_hangs_from_the_project`; `kodehub-store`
  `tests/gaps_pass2.rs`: `a_work_item_carries_its_plan_findings_results_and_change_log`,
  `written_against_names_a_version_of_the_documented_node`,
  `a_node_that_hangs_from_nothing_is_reported`. `docs/ontology.md` is regenerated. Not done:
  no UI field for a person's e-mail, an agent's profile or a credential's end date (API
  only); `profile` is not validated against anything outside the hub.

## D-144 A lease that has ended is written down
- **Context:** After a wrapped agent died, its claim and locks stopped binding (D-097), but
  the records did not say so: the work item stayed `claimed` with a lease in the past and
  the dead session's id, and the session stayed `active`. Lists by state showed dead agents'
  work as claimed (H-10, C-1).
- **Decision:** `end_expired_leases` (`crates/kodehub-store/src/workflow.rs`) runs before
  sessions, locks and work items are listed: an active session past its lease becomes
  `expired` with `ended_at` (the end of its lease); its expired locks are removed; a claimed
  work item whose lease has passed returns to `queued` with no owner and a history entry
  `lease_expired` naming the session. D-097 is otherwise kept: the CLI releases nothing on
  exit, and the three missed heartbeats decide.
- **Consequence:** `gaps_pass2_api.rs`: `records_follow_a_lease_that_has_ended`; Playwright
  "H-8 H-10 H-11 …" (the dead agent's lock, row and claim go). The records are corrected
  when somebody reads them, not by a timer: a database read directly between the end of a
  lease and the next list call still shows the old state.

## D-143 One resolver decides an agent's model
- **Context:** `GET /api/inherited` for an agent reported a model from the hub chain (N-5)
  while the engine chose the model from settings (`agent_model`, `documentation_model`), so
  the API could name a model the agent did not run on.
- **Decision:** `agent_model(role)` in `crates/kodehub-store/src/hubs.rs` is the one
  resolver, used by the inherited-property API and by the engine: the agent type's own
  model; else the setting for the role when any layer sets it (`documentation_model` for
  the documentation agent, `agent_model` for the others); else the hub, organization and
  cluster chain; else the documentation agent's setting default; else none (the backend's
  default). The answer says where the value came from (`via`, `source`, `layer`).
- **Consequence:** `gaps_pass2.rs`: `an_agents_model_has_one_resolver`; `gaps_pass2_api.rs`:
  `the_api_reports_the_model_an_agent_runs_on`.

## D-142 One stream: one open release at its head, hotfixes beside it, work in flight follows
- **Context:** B3 and H-18 say there is one stream and no branches. `POST /api/releases`
  opened a second, third and fourth open release beside the current one, each `based_on`
  whatever the caller named, so several open releases diverged from one base: branches in
  all but name. B4.9: when a release froze, work items in flight stayed on the frozen
  release and their proposals could no longer be accepted. D-059 and D-136 described "every
  open release".
- **Decision:**
  1. The stream has exactly one open release, its head. Opening the next release freezes
     the head (reason "the next release was opened"), bases the new one on it, makes it the
     current release, and moves the head's unfinished work to it. `make_current: false` is
     refused for a stream release.
  2. A hotfix is the only other open release: it is made from a frozen release
     (`hotfix_of`), stands beside the head, and nothing continues it. Naming an open hotfix
     as `based_on` is refused. A hotfix's change reaches the head by a work item on the
     head; nothing is merged automatically (a merge would be a second way to decide which
     version belongs to a release, against hard rule 1).
  3. Freezing the head by hand opens the next release and moves the work the same way.
     Freezing a hotfix opens nothing; if it was current, the head is current again.
  4. Work that moves: work items not done, cancelled, absorbed or failed whose proposal is
     not accepted or rejected; their `release` and `has_work_item` edge are rewritten. A
     work item may be queued on the head or an open hotfix, never on a frozen release, and
     a retry goes to the head when its release has frozen.
- **Consequence:** `crates/kodehub-store/src/tree.rs` (`create_release_with`,
  `freeze_release`, `move_open_work`, `stream_head`), `queue.rs` (`still_open`),
  `routes/deploy.rs`. Tests: `gaps_pass2.rs`
  `the_stream_has_one_open_head_and_hotfixes_stand_beside_it`,
  `work_in_flight_follows_the_stream_when_its_release_freezes`; `gaps_pass2_api.rs`
  `one_stream_through_the_api_and_work_in_flight_follows_it`. Tests written for several open
  stream releases were rewritten for the rule (`a11_documentation.rs`, `b1_releases.rs` and
  those named in the plan's status table). This supersedes D-059 and D-136 where they speak
  of several open releases: "every open release" now means the head and the open hotfixes.
  Hard rule 4 is unchanged: a frozen release is never edited.

---

## D-141 The UI gaps of the review: the requirement editor, the status bar, help, and smaller things
- **Context:** The review of the build found, in the running UI: a requirement still opened in
  a full-height drawer on the left, over the top bar, and ignored Escape (C3.2, C6.9), while
  the test that said "no side panel, anywhere" looked for class names the app never used; the
  status bar had a second agent-backend selector with other names, no explanation, and a
  hub-wide effect that any signed-in user could trigger (C1.3); Git sync, Credentials and
  Object store had one help icon per node instead of one per setting (C1.5); documentation
  buttons disappeared from the Configuration graph when a node was drawn narrower than 40 px,
  which is the default view with about eleven releases (C6.8); and five smaller things (the
  word "map" in the new-project form, a raw node id as the name of the level a requirement is
  inherited from, "21 settings" on a node whose overlay has 20, menu forms placed on the node,
  the philosophy popup on the node).
- **Decision:**
  1. The requirement editor is an overlay (`.req-editor`, `placeEditor`): beside the node it
     was opened from (the same anchor as the overlay or form that opened it), below the top
     bar, at most 680 px high. Opened from a list and not a node, it is a centred card. Escape
     closes it and only it. The `.drawer` classes are no longer used by any component.
  2. The status bar shows the backend and no longer sets it. It shows what the engine will
     use: the project's layered `agent_backend` when any layer sets it, else the hub-wide
     default, under the same names as the Configuration graph, with a help icon that explains
     the three backends and says where to change it. `PUT /api/settings` and
     `PATCH /api/settings/agents` are for the system admin only. The agent-login selector
     (hub-wide) is shown to the admin only.
  3. Every control on the Git sync, Credentials and Object store nodes has its own help icon
     stating what it does, its default and when to change it.
  4. Every release node and the project node keep their documentation button at any size.
  5. The small things are fixed as found: the form says "Design graph" through the one
     constant; a level is named "the context Authentication"; the project node counts the
     settings its overlay shows; a menu form opens beside its node (`anchorOf`), on the other
     side when there is no room; the philosophy opens beside the requirements on the side
     away from the node (`besideCard`).
- **Consequence:** Playwright (`app/e2e/s3_ui.spec.ts`): "C3.2 C6.9 a requirement opens in an
  overlay next to its node…", "the requirements overlay names the level…", "C1.5 every control
  of the Git sync, Credentials and Object store nodes has its own help", "C1.3 the status bar
  shows the backend…", "C6.8 with many releases…", "the new-project form calls the graph by its
  name"; the old "no side panel" assertion now also looks for `.drawer`. Rust:
  `the_hub_wide_agent_configuration_is_the_admins` (`gaps_api.rs`). A project whose backend
  differs from the hub's default is changed on its project node only; there is no longer a
  one-click switch of the whole hub in the bar.

---

## D-140 The CLI in a real cluster, the harness's tools, the wrapper's lifetime, a change from Git
- **Context:** Four findings about the CLI and what it wraps.
  1. C-25 did not work in the Kind cluster: the CLI inside a pod uses the gateway's full
     service name (`core-gateway.kodehub.svc.cluster.local`), which the gateway's host
     allow-list did not hold, and neither the gateway nor the orchestrator was allowed to
     create a TokenReview. The only test used a stand-in TokenReview server.
  2. C-24: `kodehub agent start -- clauded 2`, the owner's own form and the example in the
     help text, started Claude Code with a heartbeat but without the Kodehub tools, unless the
     caller added `--mcp-config "$KODEHUB_MCP_CONFIG"` in one quoted string.
  3. C-1/H-10: ending the CLI with a plain `kill`, or Ctrl-C with a harness started by a shell
     function, left the agent running with no heartbeat and no endpoint.
  4. C-20: a commit from Git became a `git_change` work item and nothing carried it further:
     no handling, no prompt, no acceptance tests, the project as its target.
- **Decision:**
  1. The full service names are in the allow-lists of the gateway and the orchestrator, and
     `core-gateway` has its own service account; a ClusterRole `kodehub-token-review` (create
     `tokenreviews`, nothing else) is bound to the gateway's and the orchestrator's accounts.
     This closes the half D-104 and D-114 had left open.
  2. The CLI tells the harness about the endpoint itself (`wire_command`). `--harness auto`
     (the default) adds `--mcp-config <file>` when the command's first word is `claude` or a
     shell function or alias whose definition runs `claude` (asked of the user's interactive
     shell with `whence -f`; the definition is read and never printed or kept). `--harness
     claude` says so outright, `--harness none` adds nothing, and `--mcp-args '…{config}…
     {url}…{token}…'` serves any other harness. A command that already names the endpoint is
     left as it is. The CLI prints one line saying which of these happened.
  3. SIGINT, SIGTERM and SIGHUP all end the agent and every process below it (`end_tree`:
     TERM to the whole tree found with `ps`, then KILL after two seconds). `kill -9` of the
     CLI cannot be caught; the lease then expires at the hub as before, and the agent is not
     ended. That limit is the operating system's.
  4. The item is decided: apply, adapt or reject (`decide_git_change`; the architect's
     `git_decision` action, the MCP tool `decide_git_change`, `POST
     /api/sync/changes/{work_item}/decision`). Apply and adapt queue one coding work item of
     kind `apply_git_change` that names the node, carries the files (adapted where given) and
     the tests of the nodes as its acceptance tests; it goes through lock, review and formal
     tests like any change, and only its acceptance changes the code. Reject records why. A
     `git_change` item now names the one node its commit touches (the project when several)
     and their tests (H-6). The negotiation of A3.4 is not started automatically for a change
     from Git: the decision is one agent's or one person's, and a second opinion is asked for
     with the ordinary negotiation tools.
- **Consequence:** Tests: the cluster smoke test (`scripts/k8s.sh in_cluster_cli`, part of
  `make check`) runs the real CLI in a pod with its own service account: refused while the
  account is unbound, signed in by the cluster's real TokenReview once a person bound it;
  `the_harness_is_told_where_the_endpoint_is`, `a_shell_function_that_runs_claude_is_recognised`
  (`kodehub-cli/src/agent.rs`); `ending_the_cli_ends_the_agent_and_its_children` (`s6_cli.rs`,
  the real CLI, SIGTERM, a grandchild process); `a_change_from_git_is_decided_and_carried_to_coding_work`
  (`gaps_api.rs`: three commits, one applied, one adapted, one rejected, the applied one
  accepted with its tests). A CLI on another machine that reaches the gateway by a real host
  name still needs that name in `KODEHUB_ALLOWED_HOSTS` (deploy/README.md): that is the host
  check doing its work, not a defect. Not run in this step: a live `clauded 2` session
  (`make live-agent-test`); the recognition of the function is tested with a stand-in shell.

---

## D-139 The hosted layer runs in a cluster in the throwaway cluster; compute is chosen per role
- **Context:** P-3, P-6 and F-1 say hosting adds the `hosted-` files on top of the core,
  selected by the customer's modules. Until now `deploy/k8s/hosted/` was only applied with
  `--dry-run=server`, the Secret its Deployment needs was created nowhere, and `hosted-ops`
  ran only as a local process. F-3 also gives the customer "any compute level they want" for
  the roles they hand over; only the model per role was built.
- **Decision:**
  1. The developer's own hub (the Kind cluster `kodehub`) is Local and never gets the hosted
     layer: `hosted-ops` signs in as an administrator and switches the whole hub, which a test
     must not do to the hub in use. There the smoke test checks that the hosted files apply
     (dry run), that nothing hosted is deployed, and now also that the `hosted-ops` image runs
     as a pod in the cluster.
  2. `make fresh-up` (the throwaway cluster of D-130) applies the hosted layer for real on
     top of the running core (`hosted_layer` in `scripts/fresh-up.sh`): it creates the
     operator's account and the Secret `hosted-ops` as a customer's set-up would, applies
     `deploy/k8s/hosted/`, waits for `hosted-ops`, and checks that the hub was switched to the
     ConfigMap's modules, that changing the ConfigMap changes the hub, that a module off the
     menu is refused and changes nothing, and that taking the files away leaves the core
     running. `make fresh-up` is not part of `make check` (it loads every image again).
  3. Compute: a project setting `agent_compute` maps an agent type (or `default`) to a level
     (`small` 500m/512Mi, `medium` 1/2Gi, `large` 2/4Gi, `xlarge` 4/8Gi) or to exact amounts
     (`{"cpu": "3", "memory": "6Gi"}`). The agent's Job gets it as its Kubernetes `resources`
     (request = limit). It is chosen with `hosted-ops compute`, on each agent type node of
     the Configuration graph, or through the settings API. With nothing chosen a job keeps
     the small default it always had.
- **Consequence:** Tests: `scripts/fresh-up.sh` (run in this step; see docs/STATUS.md),
  `an_agent_job_gets_the_compute_it_was_given` (`kodehub-runner`), `compute_levels`
  (`kodehub-store`, also checks the web application offers the same levels), the
  `hosted-ops compute` test in `s9_modules.rs`, and Playwright "F-3 the compute level of an
  agent type is chosen on its node". Compute has no price (D-128): seconds are metered, the
  level is not yet part of the meter. The Docker runtime of `make dev` ignores the level; it
  applies to Kubernetes Jobs.

---

## D-138 Locks bind every writer; what "the same workflow" means for the hub's own agents; the tool list
- **Context:** F-2 says Kodehub's agents get work, lock, negotiate and submit through the
  same API as a customer's agent, and C-24 that the same CLI wrapper is used inside the
  cluster. As built, the engine in `core-orchestrator` claims an item and hands a prepared
  task to `hosted-agent` (`/api/agent-tasks/{id}`); `hosted-agent` has no agent session and
  never calls `next_work`, `claim`, `lock` or `submit_change`. The review showed the real
  hole behind that: the proposal path (the hub's agents, and people through MCP) never looked
  at locks, so a node a CLI-wrapped agent had locked could still be changed. B5.7's lock half
  (a lock stays on the identity node across versions) had no test. C-2 also calls the CLI's
  tool surface "small", while the local endpoint serves the whole catalogue.
- **Decision:**
  1. A lock binds everyone who writes through the hub. `propose_version` refuses a node (or
     a new node's component) while another holder has a live lock on it or on something that
     contains it (`refuse_locked_by_another`); the work item's own session is not "another".
     The hub's dispatcher does not start its coding or test-author agents on an item whose
     target another session has locked: the item waits in the queue.
  2. The hub's own agents stay as they are: the engine claims for them from the same queue
     with the same claim, their writes go through the same store calls behind the same API,
     and they hold no credential but their task's token (D-124). They are not started through
     `kodehub agent start` and take no locks of their own. Moving them onto the wrapper
     (session, heartbeat, their own locks) is a rewrite of the engine and is not done in this
     build. What that leaves open: a CLI-wrapped agent can lock a node the hub's agent is
     already working on; the hub's agent is then refused at its proposal and its item goes
     back through the ordinary retry.
  3. With the default `hub_runs` (everything) the hub takes queued coding work within
     seconds, so a CLI-wrapped agent in Local finds `next_work` empty. That is what the
     setting means: whoever is to do a role's work must be the one the role is given to.
     To have your own agents code, take `coding` (and what else they do) out of
     `hub_runs.agent_roles` (README, "Who does the work").
  4. C-2 against C-29: the local endpoint and the gateway serve one catalogue (C-29: same
     tools, same parameters, same results on both sides; the drift check enforces it), so the
     local endpoint is not small. `intro` names the eight workflow tools, which are the ones
     an agent needs; the rest are there for reading and for people's work. One list was
     chosen over two because two lists are what drift.
- **Consequence:** Tests: `a_lock_binds_the_hubs_own_agents_and_people` and
  `a_lock_stays_on_the_identity_node_across_new_versions` (`kodehub-store/tests/s7_guardrails.rs`;
  the second also shows a version node cannot be locked), `a_lock_refuses_another_sessions_change_through_the_api`
  (`gaps_api.rs`, through MCP). F-2's "lock, negotiate and submit" is met for the rule (locks
  bind them) and not for the mechanism (they hold none): this is a known difference from the
  spec's wording, for the owner to weigh.

---

## D-137 Document images in object storage; the coding agent never writes the document
- **Context:** DOC-11 says an image in a document is a reference to a file in object storage.
  D-090 had left it as "links only". DOC-5 and DOC-8 keep coding and documentation apart, but
  the rule was enforced only for the hub's internal agent types: a CLI-wrapped agent holding
  a coding work item could write the document of the node it had just changed, and where the
  hub does not run the documentation role the `document_node` items could be claimed but
  never finished.
- **Decision:**
  1. `POST /api/documents/images` (MCP `upload_document_image`, and "Add image" in the
     document editor) stores a PNG, JPEG, GIF or WebP of at most 1 MiB under the project in
     object storage. The type is read from the bytes; the name is the content hash. A
     document refers to it as `![alt](object:<hash>.<ext>)`; rendering turns that into
     `/api/documents/images/<name>`, which the hub serves to a signed-in reader of the
     project only. The web application loads such an image with the session and shows it
     from memory. A web address is still allowed as an image. SVG is refused (it can carry
     script).
  2. An agent outside the hub may not write a node's document while its session holds a
     claimed work item that is not documentation work, nor when it wrote the node's current
     version (`remote_document_author`). A session that claimed the `document_node` item of a
     node finishes the item by writing that node's document (`completed_work_item` in the
     answer); `submit_change` on a documentation item says so instead of answering
     "accepted, nothing changed". The public profile `documentation@1.1.0` tells the agent to
     take the item, write, and go on.
- **Consequence:** Tests: `a_documents_image_is_kept_in_object_storage`,
  `the_coding_agent_never_writes_the_document_and_the_documentation_item_closes`
  (`gaps_api.rs`), the unit tests in `kodehub-core/src/markdown.rs` and `app/src/lib/docs.test.ts`,
  and Playwright "DOC-11 an image added to a document…". Images are never deleted (a
  revision that used one is immutable); the Git push does not export them yet, so a pushed
  document keeps its `object:` reference. The separation is by session and by authorship of
  the current version: two sessions of the same remote agent user can still code and
  document the same node one after the other, when the second did not write the version.

---

## D-136 Releases: the whole label everywhere, unknown properties refused, every open release summarizes
- **Context:** H-17 and B4.6: the new-release form took major, minor, patch and a name only;
  a pre-release suffix or build metadata could be given through the API, MCP or CLI flags,
  nowhere in the UI, and there was no relabel control. The short form D-077 describes
  (`1.2.3a`) could be entered nowhere. `POST /api/releases` silently ignored a property it
  did not know (N-2). DOC-6: only the current release's document got `summarizes` edges.
- **Decision:** `version` is accepted on `POST` and `PATCH /api/releases` (and by the MCP
  tool and `kodehub release new --version`): the whole label as text, read by
  `ReleaseLabel::parse`, which also reads `1.2.3a` as the pre-release `a`; it is taken apart
  into the stored label properties and not stored itself, and it cannot be combined with the
  separate properties. A property a release does not have is refused with the list of the
  ones it has. The new-release form has pre-release and build fields with a preview of the
  label, and an open release has "Relabel" (a frozen one keeps its label). When a context's
  document is written, every open release that holds the context gets the `summarizes` edge,
  not only the current one; frozen releases are never touched.
- **Consequence:** Tests: `a_release_takes_its_whole_label_and_refuses_what_it_does_not_know`
  (`gaps_api.rs`), `every_open_release_document_summarizes_its_contexts`
  (`a11_documentation.rs`), Playwright "H-17 a release takes a pre-release suffix…". A
  client that sent extra properties to `/api/releases` is now told so with a 400.

---

## D-135 Inherited properties are read where they are used, and can be set from the UI, the CLI and MCP
- **Context:** N-5 and N-11: `color`, `time_zone` and `rate_limit` were stored and resolved
  by `/api/inherited`, and nothing read the result: the Design graph drew no colour, node
  reads returned no inherited values, the rate limiter read only the `agent_rate_limit`
  setting, `time_zone` was read nowhere. B4.10, A10.4: build targets, inherited properties
  and hubs could be changed only by raw HTTP calls; the ontology view showed one level of
  child hubs. N-15: a hub could not be named when a node was created.
- **Decision:**
  1. Consumers. `/api/map` gives each context, container and component its resolved
     `color` (with `color_source` and `color_inherited`) and the Design graph tints the node
     with it; a node with none is drawn exactly as before. `/api/node` (and MCP `get_node`)
     returns `inherited`: every inherited property that has a value, with where it comes
     from. A remote agent's `rate_limit`, found by walking up (the agent, its hub chain, the
     cluster), wins over the project's `agent_rate_limit` setting. `/api/me` returns the
     user's resolved `time_zone`, and the web application shows exact times in it (the
     tooltip of a relative time); the user sets their own on their name in the top bar.
  2. Surfaces. UI: colour and build targets on the overlay of a context, container or
     component (value, where it comes from, set, clear); in the ontology view, hubs to any
     depth, and for the system admin a hub's defaults, child hubs and members (move), and the
     cluster's defaults. CLI: `kodehub build-targets`, `kodehub inherited`, `kodehub hub`.
     MCP: `get_inherited`, `set_inherited`, `get_account_inherited`, `set_account_inherited`,
     `get_build_targets`, `set_build_targets`, `list_hubs`, `create_hub`, `update_hub`,
     `list_hub_members`, `move_hub_member`, `set_cluster_defaults`.
  3. A hub is named at creation: `hub` in the body of register, new project, new org and new
     agent user (`creating_in_hub`). It must exist and hold that kind; left out, the top hub.
     Work items and audit entries always join their top hub: their hubs are never walked and
     have no child hubs in use.
- **Consequence:** Tests: `inherited_properties_are_read_where_they_are_used`,
  `a_node_is_created_in_the_hub_that_is_named` (`gaps_api.rs`), Playwright "N-5 a colour and
  build targets are set on a node and inherited…" and "N-16 the ontology view shows nested
  hubs…" (which also checks the time zone from hub to tooltip), unit tests in
  `app/src/lib/health.test.ts`. Not built: a UI for a remote agent's own `rate_limit` or an
  org's colour (CLI and MCP only); removing a hub (no API). The `language` of a container
  is still set only through `set_inherited` or the CLI.

---

## D-134 Hub membership follows every removal, and an older database is repaired once
- **Context:** N-14, N-19: deleting a project (and the start-up clean-up of rows of deleted
  projects) removed work items without their `has_member` edges and without lowering
  `hubs/work_queue.member_count`; the owner's database had 104 dangling edges and a counter
  104 too high. N-2, N-3, N-8: the same database, written partly by earlier builds, still
  held nulls, documents without `created_at`/`created_by`, work items without `title`, and
  properties the ontology does not describe (`project_version` on four test logs). D-085
  set the schema level to `moderate` so old documents stay readable, and nothing repaired
  them.
- **Decision:** Every bulk removal of hub members goes through `hubs::remove_where`, which
  removes the membership edges and lowers each hub's counter by the edges that went. Two
  repairs run once per database at start-up and are recorded in `meta/repairs`
  (`kodehub-store/src/repair.rs`): `hub_membership` removes edges whose member is gone and
  sets each counter to its real number of edges (the only place edges are counted);
  `ontology_documents` brings every stored document of every validated collection into line
  (`Ontology::repair_document`): retired property names move to the current ones, nulls and
  undescribed properties are dropped, a missing creation stamp is set (the document's own
  time when it has one, for an edge the time of the node it points at, else now; `created_by`
  `system`), constant, copy and slug defaults are filled, a work item without a title gets
  one from its kind and target. A document that still cannot pass (a required value nobody
  can invent) is left untouched and listed in the repair's summary. A database with no
  project yet is marked as needing none.
- **Consequence:** Tests (`kodehub-store/tests/gaps_hub_repair.rs`):
  `deleting_a_project_takes_its_work_items_out_of_the_hub`,
  `a_database_with_dangling_memberships_is_repaired_once`,
  `documents_an_earlier_build_wrote_are_brought_into_line_with_the_ontology`. The owner's
  database is repaired the first time the new orchestrator starts against it (the deploy
  step of `make check`); docs/STATUS.md records what the repair reported. The repair drops
  data the ontology does not describe: that is the rule N-2 states, applied to old rows. The
  schema level stays `moderate`: raising it to `strict` is safe only when the summary lists
  no unrepairable document, and is left to the owner.

---

## D-133 A10.2 compared type by type: the test now fails on any unrecorded difference; the differences stay
- **Context:** The conformance test `every_a10_2_node_edge_and_property_is_defined` compared
  names, rules and cardinalities only. Compared property by property, the stored ontology
  differs from the A10.2 tables in about 31 names (D-083) and in several types and most
  enumerations, among them: `work_items.state`, `deployments.state`, `agent_chats.state`,
  `use_cases.state`, `requirements.state` and `requirement_versions.state` are open text;
  `work_items.intent`, `requirement_versions.content` and `deploy_logs.detail` are documents;
  `test_logs.status` is `pass|fail|error` as text and `duration_ms` a number; contexts,
  containers, components, code and tests carry an optional `lifecycle` (planned, in_build,
  ready_for_test, live) where A10.2 has `state active|retired`; `schedules.action` has no
  `sweep` or `git_export`; `tests.level` is not stored; `secrets.kind` was free text.
- **Decision:**
  1. The test now compares every property's type and, for an enumeration, its values, and
     every node kind A10.2 names at an end of an edge. Each difference must be in the list
     `TYPE_DIFFERENCES` in `kodehub-core/src/ontology.rs` (24 entries since D-152 added the code kind `module`, each with its reason);
     a difference that is not listed, and a listed one that no longer exists, both fail.
     There are no edge-end differences.
  2. `secrets.kind` is now an enumeration (`api_key`, `subscription_token`, `git_token`,
     `deploy_key`): the write boundary refuses anything else. A10.2's `llm_key` is the two
     model-credential kinds the credential rules tell apart; there is no `cloud_key` yet.
  3. The other differences stay. The state vocabularies are the working system's: they are
     written from many places (queue, review, negotiation, deployment, governance), a
     survey of the databases at hand showed only part of each vocabulary, and turning them
     into enumerations from an incomplete list would make the hub refuse its own writes. The
     renames and the `active|retired` state were already put to the owner in D-083.
     There is no `sweep` schedule because nothing is swept: a lease or a lock that ran out
     is expired by its time and is treated as gone when it is next read (claims and locks
     compare `lease_expires` with now). `git_export` has none because the CLI runs the Git
     sync (D-116). `tests.level` stays unstored: it is where the test hangs.
- **Consequence:** The ontology still contradicts A10.2 in the recorded places, and N-2 is
  not enforced for the values of the open-text state properties: a state the code never
  intended would be stored. This is disclosed, not closed. The owner's choices: adopt the
  A10.2 names and enumerations (a migration of stored data and of every reader), or accept
  the stored vocabulary and amend A10.2 from `TYPE_DIFFERENCES`. Until then the list is the
  exact statement of the gap, and the test keeps it from growing unnoticed.

---

## D-132 A submission does not rewrite the manifest; the checkout after acceptance does
- **Context:** After `submit_change` the checkout's manifest (`.kodehub/manifest.json`) is as
  it was: a file added with `kodehub new-file` is still under `new`, and an edited file still
  carries the hash it was checked out with. The reviewer of step S10 asked for the manifest
  to be updated after a submit (new entries moved to `files` with their node ids, hashes
  refreshed) or for proof that a second submit from the same directory works as it is.
- **Decision:** The manifest is not changed by a submit, because nothing it could record is
  true yet. A new node exists only once its proposal is accepted (`propose_version`): before
  that there is no node id to write, and the hub answers "not in the current release" for
  one. An edited file still differs from the release until acceptance, and its checked-out
  hash is what keeps a later checkout from overwriting it. A second submit therefore sends
  the same files again, and the hub keeps one proposal per node and per new name, so nothing
  is doubled. Two real defects sat behind this and are fixed in `write_checkout`
  (`kodehub-cli/src/files.rs`):
  1. After acceptance the next checkout sent the new node, and the CLI wrote a second copy
     of the file at the hub's path while the agent's own file stayed "new" (or, at the same
     path, overwrote an edit made since). Now the file that is here becomes that node's file
     where it is: matched by path, else by being the same item (language and name); it leaves
     `new`; an edit made since is kept and is a change to the node.
  2. A file whose edit was accepted kept its old hash, so every later submit sent it again.
     Now a file the hub reports as identical to what is here takes that hash.
- **Consequence:** Tests: `a_second_submit_from_the_same_directory_doubles_nothing_and_the_new_file_gets_its_node`
  (`kodehub-server/tests/s6_cli.rs`, the real CLI against a real hub: partial submit, second
  submit, one proposal per node and one candidate version, acceptance, then a checkout and a
  submit that sends nothing), and the unit tests
  `a_new_file_becomes_its_nodes_file_at_the_checkout_after_it_was_accepted` and
  `an_edit_the_hub_now_holds_is_not_submitted_again`. `s10_system.rs` now also asserts the
  one `new` entry after its submit. Not covered by a test of its own: a second submit after a
  review sent the work back (the item must be claimed again first; from the manifest's side
  it is the same as the second submit that is tested).

---

## D-131 Defects found by the system test (step S10) and how each was fixed
- **Context:** Step S10 adds no feature. It runs the whole thing from nothing and writes down
  what broke. Six things did.
- **Decision:**
  1. **A deployment from nothing could not finish its own smoke test.** On a hub nobody has
     signed up to, the smoke test's account is the first one, so it is the system admin and
     inherits the hub's built-in first project; it could not delete itself afterwards, and it
     would have stayed the admin of the owner's new hub. Now the *only* account of a hub can
     be deleted: the projects the hub made itself and that account inherited by being first
     (`created_by` exactly `system`, the built-in first project) are without an owner again,
     and the next person to sign up is the admin and inherits them. The admin of a hub with
     other people still cannot be deleted, and nobody can while they own any other project
     (`Store::delete_user`; test `the_only_account_of_a_hub_can_leave_it_as_new`).
     *Corrected in review:* the first version released every project not `created_by` the
     account, which included every project with no `created_by` at all (26 of the 33 in the
     live hub, written before the field was stamped), so a hub's only account could delete
     itself and leave real work without an owner. The test now covers a project with no
     `created_by` and one made by somebody else; both refuse the deletion.
  2. **Acceptance failed with a database error when another writer touched the same
     documents** (`409/1200 write-write conflict`, shown as a 500). It is one transaction, so
     nothing was half-written, but the caller got an error for a proposal that was ready. An
     acceptance refused for that reason is made again from the start, up to six times, with
     every check run again (`Store::accept_inner`). Found by the Playwright journey, where the
     documentation agent was writing while a person accepted.
     `Store::accept_conflicts` counts the acceptances made again; the test
     `acceptance_that_meets_another_writer_is_made_again_and_lands_once`
     (`kodehub-store/tests/o4_work_item_proposals.rs`) holds a document the acceptance writes
     in a second transaction and shows both ends: held throughout, the conflict surfaces after
     the sixth attempt with nothing written; let go, the acceptance lands exactly once and the
     release verifies.
  3. **The audit log had no entry for what the hub does on its own.** The middleware logs
     every API call, but an acceptance by the hub's engine and a document written by the
     documentation agent are not API calls. `Store::audit_hub` writes them: action
     `proposal.accepted` by `internal/orchestrator` and `document.written` by
     `agents/<project>.documentation`, with `actor_class` `containerized_agent`.
  4. **The Configuration graph showed an old root hash.** The list of releases was reloaded
     on release and deployment events only; an accepted proposal or a written document also
     moves the open release's hash. The app now reloads the list on those events too
     (`app/src/lib/useKodehub.ts`).
  5. **Playwright's teardown looked for ArangoDB on the wrong port** when
     `KODEHUB_ARANGO_URL` was unset (8528 instead of the cluster's 18529), so its database
     stayed. `app/e2e/arango.ts` is now the one place the address comes from, for the
     configuration and the teardown; the teardown lists the databases afterwards and fails if
     its own is still there, and refuses to drop a database not named `kodehub_e2e_*`.
  6. **`scripts/k8s.sh` could only ever address one cluster** (name and host ports written
     out in many places), so a second deployment could not be tried without touching the
     first. Cluster name and ports are now variables with the old values as defaults
     (`KODEHUB_KIND_CLUSTER`, `KODEHUB_HUB_PORT`, `KODEHUB_ARANGO_HOST_PORT`,
     `KODEHUB_STORAGE_HOST_PORT`).
  7. **One existing test's bound was changed**, and this is the only one:
     `runaway_functions_are_killed_after_ten_seconds` (`kodehub-runner/tests/m2_render_build_run.rs`)
     required the whole call, build included, to take between 9.5 and 15 seconds. On this
     machine, with the other tests of the file building at the same moment, the build alone
     took 5.4 seconds and the run was stopped at 10.003 seconds, so the test failed at 15.4
     seconds, four times out of four (and passed alone, in 10.6). The limit under test is on
     the run. The test now requires the run itself to take 9.5 to 12 seconds (tighter than
     before) and the call without its build to take 9.5 to 15; the time of the build is no
     longer bounded by this test, and its message prints both times. No code of the runner
     was changed.
- **Consequence:** No other test was changed, and none was removed or skipped. One rule
  changed on purpose (1): "the system admin's
  account cannot be deleted" is now "… while other people have accounts". What a submission
  does to the checkout's manifest was first noted here and left; it is decided and fixed in
  D-132.

---

## D-130 "`make up` from a deleted cluster" is proven in a second cluster; the live hub is never a test's
- **Context:** S10 criterion 1 says `make up` from a deleted cluster, then `make check`,
  both green. The Kind cluster `kodehub` on this machine holds the owner's account and
  projects, and the final acceptance step is a project the owner will keep working in.
  Deleting that cluster to prove a point would delete them. Criterion 4 says tests leave the
  live hub's database without new users or projects.
- **Decision:**
  - `make fresh-up` (`scripts/fresh-up.sh`) deletes and creates a *second* Kind cluster,
    `kodehub-fresh`, on its own host ports (27878, 28529, 29000), runs the unchanged
    `make up` against it (images, deploy, smoke test, SeaweedFS check), asserts that the new
    hub has no account and only its built-in project without an owner, and deletes that
    cluster again. It never names the cluster `kodehub` or `arango-platform`.
  - `make check` runs on the live cluster as before, and now starts with `make live-before`
    and ends with `make live-after` (`scripts/check-live-hub.sh`): the users and projects of
    database `kodehub` are listed before and after, and the run fails if one was added or
    removed, or if any test database (`kodehub_e2e_*`, `lt_*`) is there at the end, whether
    this run made it or an earlier one did. `make live-before` also stops at once when one is
    already there, so a stale database costs seconds and not a whole run. `make
    sweep-test-dbs` (`scripts/check-live-hub.sh sweep`) drops databases with those two
    prefixes and nothing else; it is run by hand, never by `make check`, so the gate itself
    still only reads the live ArangoDB.
  - `make fresh-up` is not part of `make check`: it takes about six minutes and a second
    cluster's worth of memory. Run it when the deployment scripts or manifests change.
- **Consequence:** The literal sentence "delete the cluster, then `make check`" was not
  carried out on the live cluster, on purpose. What is shown instead: a cluster that did not
  exist comes up green with `make up`, and `make check` is green on the live cluster without
  changing who or what is in it. `make check` still redeploys the live hub's workloads (it
  always did); it does not drop its database. A test run that is killed can still leave its
  own `lt_*` database behind, and so does a test that fails before its last line;
  `make live-after` then fails and names it, and so does the next `make live-before`, until
  `make sweep-test-dbs` is run. (Round 2 of S10: one new test never dropped its database, and
  ten such databases had gathered because only new ones were reported; both are fixed.)

---

## D-129 ArangoDB is told its memory limit; a heartbeat reads the clock once
- **Context:** Two faults showed while the suite ran a third time (through a forwarding
  gateway). (1) The cluster's ArangoDB has a 2 Gi container limit, but it sized its caches
  from the machine's memory (12 GB detected, a 3 GB block cache). After some hours of test
  databases it sat at the limit, the kernel spent its time reclaiming, every call slowed to
  seconds, and tests with one-second heartbeats failed or stood still; earlier the same day
  it had been killed for memory. (2) `session_heartbeat` read the clock twice, once for the
  beat and once for the lease, so a lease was sometimes three intervals and one millisecond
  (the existing assertion "a lease is three heartbeat intervals" failed once on it).
- **Decision:** `deploy/k8s/core/10-arangodb.yaml` sets
  `ARANGODB_OVERRIDE_DETECTED_TOTAL_MEMORY` to the limit. `session_heartbeat` takes one
  reading and derives both times from it. No test was changed.
- **Consequence:** The database stays inside its limit (a 256 MB block cache). Test
  databases left behind by a killed test run (`lt_*`) still take memory until they are
  dropped; a passing run drops its own.

---

## D-128 What step S9 does not do
- **Context:** Step S9 is the hosted service layer (A5, A6). The spec leaves some of it open
  or for later, and some choices here are the smallest thing that meets the criteria.
- **Decision:**
  - **O-10 (the outage reservoir) is not built.** The spec says "to be built after version
    one". A forwarding gateway that cannot reach the core answers every call with an error
    (`core_unreachable`); it grants nothing and buffers nothing. Agents keep what they
    already hold until their leases run out, which is the lease behaviour that was there.
  - **Pricing (F-4) is not built.** Usage is metered per module (tokens, model calls,
    compute seconds, runs). Compute has no price, so a budget counts the estimated token
    cost only, as it did in v0.1. There is no entry price, no markup and no invoice.
  - **Licensing limits (A9) are not built.** `hub_runs` is an ordinary layered setting: an
    administrator of the scope can change it, and nothing checks it against what a customer
    has bought. `hosted-ops` puts it back on its next pass when it serves that scope.
  - **The marketplace (F-9) and Kodehub's own backup of a hosted core (H-27) are not
    built.** Both are "later" in the spec. A hosted core is backed up like any hub (H-30).
  - **Upgrades of the cluster are not an action.** O-2 names upgrades among what the
    orchestration agent looks after; O-12's list of six actions does not hold one, and O-12
    says "nothing else". The six are built.
  - **Scaling sets limits, not node counts.** `scale_containers` sets how many of the
    installation's own build, test and agent containers may run at one time. Adding or
    removing cluster nodes (F-5: "probably on a public cloud") is outside a Kind cluster.
  - **Deploy-to-target delivers the release archive** to an address with the customer's
    credential as a bearer token. Other ways to deploy (SSH, a cloud's own tooling) are new
    deployer kinds, not built.
  - **A release's download holds the artifacts that are in object storage.** A build that
    exists only in a build container's cache is listed in the manifest as not included.
  - **The forward mode has one test of the whole server suite** (`make test-forward`), on one
    machine: the two gateways and the hub are processes, not two clusters.
- **Consequence:** The criteria of step S9 are met by code and tests; what is above is
  stated in the README, the status page and the plan (section 5).

---

## D-127 Delivery: a release is one archive; a customer's target needs their credential
- **Context:** F-6 and F-7: everything is handed back to download by default; deploying to
  a target the customer names happens only with credentials the customer provides, under
  the credential rules of `CLAUDE.md`.
- **Decision:** `GET /api/releases/{key}/download` answers a tar archive: `release.json`,
  `manifest.json`, the project as files under `source/` (the layout the Git sync writes),
  and each built artifact of the release under `artifacts/`, named by target and
  `closure_hash`. `/contents` gives the manifest without the bytes; the release node in the
  web application has a Download button. A deployer has a kind: `k8s_namespace` (as before)
  or `customer_target` with an `address` (an http or https URL with no credential in it),
  set with `PUT /api/deployers/{key}` by a person who administers the project. A new
  credential kind, `deploy_key`, is stored on the project for one deployer (provider
  `deploy:<environment>-<target>`), encrypted like every credential. A deployment through a
  `customer_target` deployer fails with a plain reason when there is no such credential.
  With one, the hub writes the archive and a job input (archive, address, label; no
  credential) to storage, starts one `deploy` job of the worker with the credential in its
  environment (`KODEHUB_DEPLOY_CREDENTIAL`, a Kubernetes Secret for the length of the job),
  and removes the job's files afterwards. The job sends the archive to the address with the
  credential as a bearer token, and writes neither the credential nor the address's reply
  body anywhere.
- **Consequence:** The credential exists in plain text only in the hub's memory while it
  starts the job and in the deploy container while it runs. A test reads every collection
  and the job's output for it and finds only the ciphertext.

---

## D-126 Modules are one setting of the hub; `hosted-ops` switches it through the API
- **Context:** F-1 (a fixed menu of modules and bundles), F-2 (a module moves work, not
  rules), F-5 (metering and a budget cap), A7 (module switching is hosted code).
- **Decision:** The hub has one neutral layered setting, `hub_runs`: `{testing,
  build_release, agent_roles}`, default everything, so Local is unchanged. The hub's own
  claim paths read it: its dispatcher takes agent work only for the roles listed, its
  worker takes test runs only when `testing` is on, builds only when `build_release` is on.
  Work the installation does not run stays in the same queue for the customer's own agents
  and workers. The hub refuses a value that is not made of those parts. The menu itself is
  hosted code: the crate `kodehub-hosted-ops` (binary and image `hosted-ops`) knows the five
  modules, the eight roles and the four bundles (`core`, `core_and_testing`,
  `core_testing_and_build`, `everything`), refuses anything else before it calls the hub,
  and writes `hub_runs` and `budget_usd` through the public settings API, signed in as the
  operator's account. The Testing module brings the test agents with it (`test_author`,
  `security`). `hosted-ops serve` keeps the hub in step with the `hosted-modules` ConfigMap.
  The security role is a new built-in agent type (`security`) that sweeps and queues
  fixes; it changes no code. Metering: every `usage` record carries its `module`
  (`testing`, `build_release`, `agents`, `core`); work claimed by the installation itself is
  marked `hub_run` and its time from claim to end is recorded as compute seconds.
  `GET /api/usage` reports by module and by role. The cap is `budget_usd` as in v0.1: at the
  cap every claim path stops for the project and claimed work finishes.
- **Consequence:** A new module or bundle is a change to one list in `kodehub-hosted-ops`
  and a decision here. The model for a role is the `model` of its agent type
  (`hosted-ops model`), else the `agent_model` setting when someone set it.

---

## D-125 The orchestration agent: six actions, rules, its own token; the sysadmin agent is gone
- **Context:** O-2 and O-12: the orchestration agent is deterministic rules with exactly six
  actions, sees operational metadata only, and this is enforced by access control. v0.1 had
  a `sysadmin` agent type: a timer queued a model-driven agent that set the agent caps.
- **Decision:** The orchestration agent is `kodehub_server::ops::OrchestrationAgent`, a loop
  in `core-orchestrator` (every `KODEHUB_OPS_SECS` seconds, default 15, 0 turns it off). It
  is a client of the hub's API with its own token (`KODEHUB_ORCHESTRATION_TOKEN`, shared by
  the hub and its gateway; a hub without a gateway makes one up at start). `auth::check`
  lets that token reach `/api/ops/` and refuses it with 403 on every other route and on MCP.
  It reads `GET /api/ops/metrics` (container health, queue depth by state and type, lock and
  lease counts, the error rate, budgets as numbers, backup ages, what the settings ask for,
  what is in effect, its own recent actions), decides with the pure function `decide`, and
  acts with `POST /api/ops/actions`, which accepts `scale_containers`, `adjust_caps`,
  `restart_container`, `set_claiming`, `trigger_backup` and `raise_alert` and nothing else.
  Each action, done or failed, is a document in `ops_actions` and a line in the audit log.
  People never call the actions; they change a setting. `pause_all_work` (app, owner or
  project) pauses and resumes claiming; `ephemeral_containers` (app) limits containers by
  type. The other rules: at 80% of a budget the project's agent caps go to one of each (a
  system row, never above the human hard limit), and back when there is room; an unhealthy
  service container is restarted at most every ten minutes, and after three restarts in a
  day people are told instead; a backup twice overdue is queued; a budget reached, or a
  fifth of the hub's calls failing, raises an alert once. The `sysadmin` agent type, its
  prompt and the agent action `set_caps` are removed; `KODEHUB_SYSADMIN_SECS` is no longer
  read. What is in effect is `meta/ops`, read by every claim path.
- **Consequence:** Cluster care calls no model. A cap a person set stays as set: nothing
  second-guesses it. The spec's section 11.4 behaviour ("form a hypothesis, apply it") is
  replaced by the rules above; a decision model can be put behind `decide` later (O-2).

---

## D-124 The hub calls no model: every model call is made by `hosted-agent`, a client of the API
- **Context:** A2 and O-3: the hub itself runs no generative LLM. F-2: Kodehub's agents are
  first-party clients with no private access. Until this step the orchestrator process
  held the Messages API client and started the `claude` CLI itself, and an agent container
  was the worker program reading its task from object storage.
- **Decision:** The two model backends moved out of `kodehub-agents` into a new hosted
  crate, `kodehub-hosted-agent` (binary and image `hosted-agent`), marked `llm = true` in
  its manifest. `scripts/check-no-llm.sh` (in `make check`) fails when a core crate depends
  on a crate marked `llm`, directly or through others, when such a crate is put in the core
  layer, or when the source of a core crate names a model provider's endpoint. The engine
  stays in the orchestrator as the deterministic driver of the workflow. For each step it
  writes the task to `agent_tasks`, issues the short-lived read-only token it always
  issued, and starts `hosted-agent --role <role> --task <id>` (a subprocess with a cleared
  environment on a laptop, a Job in the cluster). The agent takes the task with
  `GET /api/agent-tasks/{id}`, calls the model with the credential it was handed for that
  run, and answers with `POST /api/agent-tasks/{id}/result`. Only the task's own token
  opens a task; everyone else gets "not found". The agent has no database or storage
  address and refuses to start when it finds one in its environment. The role is the agent
  type, so one image serves every role. The `recorded` backend calls no model; outside a
  cluster it still replays in the hub's process, and in a container the hub hands the agent
  its recorded answer. The worker's `agent` role is removed.
- **Consequence:** The model credential and the model traffic are in the agent's process,
  never in the hub's. The kickoff chain, cadence and escalation are unchanged (the existing
  agent tests pass unedited except for where the agent program is found). The transcript
  is still kept on the work item's proposal by the engine.

---

## D-123 One core for several people and agents is the hub as built
- **Context:** O-1 and O-9: one core per customer, several people and agents under roles,
  every action audited.
- **Decision:** Nothing new is built for this; a test proves it through a forwarding
  gateway (`one_core_serves_several_people_and_agents_under_their_roles_and_audits_each_action`):
  two people with different roles and their agents work on one project in one core, each is
  held to their role, and each write is in the audit log under its own identity.
- **Consequence:** A hosted core is a hub with more than one person in it.

---

## D-122 The gateway's forward mode: a proxy with no state of its own
- **Context:** O-5: in a hosted customer's own cluster the gateway forwards to the hosted
  core, returns the same results, and reports a write only after the core confirms it. The
  core is the single owner of locks, claims, the queue and the graph.
- **Decision:** `core-gateway --forward <core>` (or `KODEHUB_FORWARD_URL`) opens no
  database and holds no secret. It sends every API and MCP call, with the caller's own
  credential and Host header, to the core's gateway, which authenticates and authorizes it;
  the web application is still served locally. It never answers for the core: when the
  core cannot be reached, or the connection ends before the core's answer arrives, the
  caller gets 502 `core_unreachable` with `confirmed: false`. A read is tried once more; a
  write never is, because the gateway cannot know whether the core applied it, and the
  error tells the caller to read before trying again. It buffers nothing ("may buffer" in
  the spec is not used). Exactly one of `--orchestrator` (Local) and `--forward` is given.
- **Consequence:** Locks and claims exist only in the core. The whole server suite runs a
  third time through a forwarding gateway (`make test-forward`). A write whose confirmation
  was lost on the way back may have been applied; the caller is told it is unconfirmed.

---

## D-121 One rule for taking the credential out of a repository address
- **Context:** The hub's `redact_url` cut a repository address at its first `@`. A password
  that itself contains an `@` (`https://user:p@ss@host/repo.git`) left its tail in the stored
  sync state and on Git-change work items. The CLI also sent the address it was given on
  `--remote` to the hub as typed.
- **Decision:** One function, `kodehub_core::gitsync::redact_remote`, used by both sides. It
  takes the authority of a URL (up to the first `/`, `?` or `#`) and drops everything up to
  its last `@`. The whole user part goes, the plain `git` of `ssh://git@host/...` included,
  because a token can sit in that place too; the stored address is for showing, not for
  connecting. The scp form (`git@host:owner/repo.git`) and paths are left as they are. The
  CLI applies the rule before an address goes to the hub or into its own output; Git on the
  customer's machine still gets the address as typed. The `git_sync_remote` setting keeps
  its own stricter check (`remote_url_problem` refuses such an address outright).
- **Consequence:** A credential typed on `--remote` never leaves the customer's machine, and
  the hub removes one anyway if another client sends it. A stored SSH address reads
  `ssh://host/...` without its user name.

---

## D-120 What step S8 does not do
- **Context:** Step S8 is the Git sync (A4.2 to A4.4). Some things near it were left out on
  purpose.
- **Decision:**
  - A change from Git is one work item for the `architect` agent type (kind `git_change`),
    with the commit's files, the nodes they map to and the release it was based on in its
    task. It writes no `intends_changes` edges: the agent that takes it declares what it will
    change like any other work. There is no agent prompt special to Git changes.
  - A hotfix release on an older line, frozen after a newer release was pushed, is not pushed:
    the repository has one branch and it does not go backwards. It is listed as waiting with
    that reason.
  - A merge commit is read as one commit against its first parent. A file that is not text
    is refused and listed on the item; one call carries at most 64 MiB.
  - A file added in Git under `src/` or `tests/` is carried on the item as `added`, with the
    component its folder maps to. Making a node of it is the agent's work, not the pull's.
  - The hub has no "sync now" button. The Git sync node shows what is ready, what waits and
    what was last pushed and pulled; the CLI does the work.
  - Not tested against GitHub itself: every test uses a local bare repository (the plan's
    acceptance says so). Nothing in the CLI is specific to GitHub; it runs `git`.
- **Consequence:** Each of these is a later, additive change.

---

## D-119 Git import moves to the CLI, the Git export is removed
- **Context:** C-19: Kodehub's servers never reach into Git. v0.1 cloned and pushed from
  container jobs the hub started (`kodehub-worker git-import` and `git-export`), with a Git
  token the hub handed to the job.
- **Decision:** Both jobs are removed, with their container work types and the `git_export`
  setting and schedule. `POST /api/git/export` answers 410 Gone and names `kodehub sync push`.
  The one-time import is now `kodehub import <directory or repository> [--ref] [--user]`: the
  CLI clones (or reads the directory), parses Rust and Python into units with the code that
  was in the worker (now `kodehub-cli/src/import.rs`), and posts them to
  `POST /api/git/import`, which stages them and queues the `import` agent as before. The
  route takes units only, refuses a second import of a project (409, pointing to
  `kodehub sync pull`), and stays a person's action: an agent's token is refused (403), so
  the command signs in with `--user`. The hub no longer hands a Git token to anything.
- **Consequence:** `kodehub-worker` does builds and tests only and no hub crate runs `git` or
  links a Git library (`s8_git_sync.rs::the_hub_never_runs_git` reads the sources and
  manifests to check). `s9_git.rs` drives the import through the CLI's scanner, and its
  round trip is now a CLI push to a bare repository and an import of the clone. The stored
  `git_token` credential kind remains but nothing reads it.

---

## D-118 Pull: one work item per commit, labelled from the manifest
- **Context:** A4.4: a change made in Git comes in as a work item labelled with the exact
  release it was made against; Kodehub never overwrites its own code; unchanged files are
  skipped.
- **Decision:**
  - The CLI walks the first-parent commits since the last one the hub knows, and hands each
    commit that is not a sync's own to `POST /api/sync/pull`. A sync's own commit is one the
    hub recorded when it was pushed, or one whose message carries the `Kodehub-Sync:` trailer.
  - The release a commit was based on is read from the manifest as it was in the commit's
    parent (`release.label`). The spec's example holds: pushed at 1.2.0, edited in Git, hub
    moves to 1.2.1, the item says 1.2.0. The work item carries `based_on_release` and `git`
    (commit, author, message, repository with any credential removed).
  - Files are matched through the manifest by path. A renamed file is still its node (Git's
    rename detection, then the manifest). The CLI sends only the files the commit changed;
    the hub then drops any whose path and hash equal what that release holds (C-21), so
    handing all 200 gives the same item of 2. Nothing left means no item.
  - Refused, and listed on the item: an edit to a generated read-only README, an edit to the
    manifest, a symlink, a path that leaves the repository. A file outside `src/`, `tests/`,
    `docs/` and the READMEs (a licence, CI configuration) is not Kodehub's and is left alone
    in both directions.
  - The pull writes no version. The item is taken by an agent, which applies, adapts or
    rejects the change through the normal gates. The same commit handed in twice is the same
    item. `kodehub sync push` always pulls first, so no remote commit is passed over, and
    the next push is made on top of the developer's commit: Git keeps it in history, the
    hub's content wins in the tree.
- **Consequence:** `work_items` gained `based_on_release` and `git`. Tests:
  `the_nine_ten_eleven_noon_example`, `two_hundred_files_two_changed_make_an_item_of_two`.

---

## D-117 The repository layout and its manifest
- **Context:** A4.3 fixes the layout and asks for a manifest mapping every path to its node.
  The CLI already had a manifest for `kodehub pull` (A4.1).
- **Decision:**
  - Layout: `README.md` (the project's document), `docs/<release label>.md` (the release's
    document), `src/<context>/<container>/<component>/` with a `README.md` at each level and
    one file per code node, `tests/` with the same folders for tests. Folder and file names
    come from the nodes' names (`gitsync::path_segment`).
  - A README is the node's document with its `::children` and `::child[...]` directives
    written as plain relative links; the project's README links "Explore the code" to the
    contexts. A node with no document gets a generated README, whose first line is
    `<!-- kodehub:generated read-only -->`; an edit to it is refused on pull.
  - The manifest is the A4.1 one, `.kodehub/manifest.json`, committed with each sync. It
    gained the release it was written from (`key`, `label`, `root_hash`, `project`), the
    folder-to-node map, and on each entry `generated` and `kind`. Each node is at one path;
    no symlink is written; a symlink or a manifest edit coming from Git is refused.
  - `src/` and `tests/` are exactly the graph: on push the CLI removes a file there that the
    export does not hold (a developer's renamed copy, for instance), so no node ends up at
    two paths. Everything else in the repository is left alone.
- **Consequence:** The path logic is shared with `kodehub pull` (`workflow.rs::layout_dirs`,
  `leaf_file`). Tests: `a_complete_release_is_pushed_as_one_tagged_commit_in_the_fixed_layout`.

---

## D-116 Git sync: run by the CLI, one granularity setting, what "complete" means
- **Context:** A4.2 (C-4, C-9 to C-13, C-19): the CLI runs the sync in both directions, the
  user picks one granularity, nothing syncs before it is complete, one sync is one commit, a
  release sync is tagged, the timer is in 15-minute steps with an overlap and a warning. The
  spec leaves open what the hub stores, what "complete" is below a release, the tag's form,
  where the timer runs and whose Git credentials are used.
- **Decision:**
  - Commands: `kodehub sync plan|push|pull|run` (`run` pulls then pushes; `--watch` keeps
    going, `--every` sets how often it looks). The CLI keeps its own clone under
    `.kodehub/sync/<project>/` in its working directory, or `--dir`. The hub's part is four
    routes: `GET /api/sync/plan`, `POST /api/sync/export`, `POST /api/sync/record`,
    `POST /api/sync/pull`. The hub keeps one document per project in the system collection
    `git_sync`: the pushes it was told of, the commits pulled, when the timer last ran.
  - Settings (layered like the rest): `git_sync_granularity` (`major_release`,
    `minor_release`, `release` = default, `context`, `container`, `timer`),
    `git_sync_timer_minutes` (15 by default; multiples of 15 from 15, so 10 and 20 are
    refused), `git_sync_remote` (`{repo_url, branch}`; an address with a password or token in
    it is refused: any user part of a URL, so `https://token@host/…` as much as
    `https://user:password@host/…`. Only the plain user name of an SSH address,
    `ssh://git@host/…` or `git@host:owner/repo.git`, is let through, because it is not a
    secret. One rule, `kodehub_core::gitsync::remote_url_problem`, mirrored in the UI by
    `gitRemoteProblem`, which shows the reason and disables Save). There is no per-change level.
  - A release syncs when it is frozen and complete (`release_status.complete`: every test and
    use case passed, every declared target built and tested), is of the chosen kind (major:
    x.0.0; minor: x.y.0; pre-releases never at those two), has not been pushed, and is newer
    than the last release pushed. An open release is not whole, so it waits. Releases go
    oldest first, one commit each, always a commit (`--allow-empty`) so the tag has its own.
  - The tag is the label itself (`1.2.0`, no `v`), annotated, pushed with the commit in one
    atomic push.
  - Context and container granularity: one commit for each unit of the current release that
    is complete and differs from what the repository holds. A unit is complete when every
    test inside it, or attached to code inside it, passed at its current closure hash, and
    every live use case that exercises something inside it has tests and they passed. The
    project's README and `docs/` travel with whichever unit is committed. An incomplete
    unit's files stay as they were.
  - Timer: the CLI runs it (`kodehub sync run --watch`); the hub only says when a run is due
    and records when one read. There is no hub schedule for it, because hub schedules start
    hub work and the hub does no Git. A run takes the current release as it stands, tests
    passed or not, which is why the UI and the CLI say "not recommended". The window starts
    120 seconds before the last run (`TIMER_OVERLAP_SECS`); files changed in the window are
    sent again and reported as `changed_since`, and a file's content hash decides whether it
    is written, so a change is neither lost nor committed twice. No change, no commit.
  - Git credentials: the CLI uses the Git credentials of the machine it runs on. The hub
    holds none for the sync and hands none out. Commits are made as
    `Kodehub <sync@kodehub.invalid>` unless `KODEHUB_GIT_NAME` / `KODEHUB_GIT_EMAIL` say
    otherwise.
- **Consequence:** The CLI's token is an agent user's; `/api/sync` is among the writes a remote
  agent may make. Tests: `kodehub-server/tests/s8_git_sync.rs` (ten tests),
  `kodehub-core/src/gitsync.rs`, `kodehub-cli/src/sync.rs`, `app/e2e/git_sync.spec.ts`.

---

## D-115 Deleting a project removes its work, and the cluster smoke test had been passing on old work
- **Context:** Making `core-worker` do the test run in the cluster (D-108) added one assertion
  to the smoke test: the run was done by `internal/core-worker`. It failed, and showed that the
  end-to-end part of the smoke test had not been testing anything since the smoke test began
  deleting its project (S5). Work items, schedule triggers, notifications and locks live in
  collections all projects share, and `delete_project` did not remove a project's rows from
  them. The smoke test's project gets the same id each time (`smoke_22` on this machine), so
  each new run found the finished test run of an earlier run, took it for its own, passed in
  under a second and deleted the project, after which the real test run failed with
  "not found: project".
- **Decision:** `delete_project` now removes the project's rows from `work_items`,
  `schedule_triggers`, `notifications` and `locks` (the audit log and the usage records stay:
  they are history). At start-up the hub removes rows of those four collections whose project
  no longer exists (`migrate::remove_orphaned_project_rows`), which clears what earlier builds
  left behind. The smoke test now fails when its new project already has work items, and
  asserts which worker did the run. A worker's claim that cannot be planned (the project is
  gone) fails that item and takes the next one.
- **Consequence:** A project made with the id of a deleted one starts with an empty queue.
  Test: `kodehub-store/tests/o1_tenancy.rs`.

---

## D-114 What step S7 does not do
- **Context:** Step S7 is the local worker, backup and restore, platforms on results, rollback,
  guardrails, the decision model and negotiation. These neighbouring things are not built; they
  are listed so nobody assumes they exist.
- **Decision:** Not built in S7:
  - A Windows or macOS worker in the Kind cluster. Kind runs Linux containers only. A Windows
    worker needs a Windows node; macOS results are reported from outside the cluster with
    `POST /api/test-results` by a worker or CI token. This is said in `deploy/README.md`, in
    the README and in the help of the External agents and Test containers nodes.
  - Rework queued from an externally reported failure. A failing result reported from outside
    is recorded and blocks its target; it does not queue a rework item, because the hub did
    not run the test and cannot tell a new failure from a known one on that platform.
  - Rolling back work in a frozen release. A frozen release is immutable (hard rule 4); the
    fix is a hotfix release.
  - A screen for negotiations, sessions and locks. Negotiations are reached through the API,
    the MCP tools and `kodehub negotiate`; the web application shows the settings, the
    suspended agents and the rollbacks, not the negotiation records.
  - The TokenReview RBAC binding noted in D-104. `core-worker` signs in with its own token
    (D-108), not with a service account, so the binding is still not needed by any workload.
  - An S3 run of `kodehub backup` in `make check`. The S3 dump target uses the same client as
    the storage service's S3 path, which `make seaweed-check` exercises against SeaweedFS; the
    backup tests use folders.
- **Consequence:** The audit table in `docs/11-build-spec-audit-and-plan.md` says the same.

## D-113 Negotiation: two rounds, five outcomes, then priority
- **Context:** H-11 to H-13 ask that a blocked agent sees who holds a node and opens a
  negotiation, that five outcomes can be chosen, and that after two rounds without agreement
  the higher-priority item goes first, with no LLM. The v0.05 code sent a deadlock to an
  architect agent (an LLM) after `negotiation_rounds` rounds (default 3).
- **Decision:** `negotiation_rounds` now defaults to 2 and may not exceed 2. A lock refusal
  names the holder and says how to negotiate. `open_lock_negotiation` writes a `negotiations`
  record (A is the holder, B the agent that asked); each side answers with one of the five
  outcomes (`a_absorbs_b`, `b_absorbs_a`, `independent_then_merge`, `a_then_b`, `b_then_a`),
  or accepts the one the hub recommends. When both name the same outcome it is applied: one
  item absorbs the other, one item is sequenced after the other and the locks are handed over,
  or the lock is shared (`shared_with`) so both work and merge. After two rounds
  without agreement `default_outcome` asks the decision model (D-110), whose rules put the
  higher-priority work item first; on equal priority the holder of the lock goes first. The architect agent
  is no longer asked. The assertions of `s6_queue.rs` that expected the architect were replaced
  by assertions of the two-round default: the specification changed, the test follows it.
- **Consequence:** No model is called anywhere in a negotiation. MCP tools `open_negotiation`,
  `negotiations`, `get_negotiation`, `respond_negotiation`, routes under
  `/api/workflow/negotiations`, and `kodehub negotiate`.

## D-112 Agent guardrails: quota, rate limit, circuit breaker
- **Context:** H-23 asks for a per-agent write quota and rate limit that refuse the call over
  the limit, and a circuit breaker that suspends an agent whose changes keep failing and rolls
  its recent changes back. No LLM.
- **Decision:** The gateway's check (`auth::check`) counts each call of a remote agent or a
  CLI-wrapped session in `agent_guard`, per agent per minute. Over `agent_rate_limit` (calls
  per minute, default 600) the call is refused with 429 and `retry_after`; over
  `agent_write_quota` (writes per hour, default 2000) a write is refused the same way and
  reads still work. Heartbeats, hook signals and the worker routes are not counted, so a
  refused agent keeps its claim alive and a worker is never throttled. A failed test round of
  a change an agent handed in, and a formal test that newly fails on code that agent last
  changed, each count as one failure; at `circuit_breaker_failures` (default 3) inside
  `circuit_breaker_window_minutes` (default 60) the agent is suspended: every write is refused
  with 403 `agent_suspended`, its work accepted inside the window is rolled back (D-111), and
  people are notified. The score is the decision model's anomaly score (D-110). A person lifts
  a suspension (`POST /api/guardrails/resume`, or Resume on the External agents node).
- **Consequence:** People are never limited. The hub's own agents run in-process and are
  governed by `agent_caps`, as before. 0 turns a limit off.

## D-111 Rolling work back
- **Context:** H-4, H-19 and H-20: rolling back an agent's work walks downstream, flags the
  dependants and queues retests, keeping them by default; a setting reverts them too; the
  action is in the audit log and on the timeline.
- **Decision:** Accepting a proposal now records `prior_edges`: for every node it changed, the
  version the open release pointed at before. `rollback_work` (by agent, by work items, or
  since a time) points those nodes back at their prior versions and removes from the release
  the nodes the work added. No version node is deleted or edited (hard rule 2). It then walks
  inbound build-dependency and `tested_with` edges from the rolled-back nodes. With
  `rollback_mode` = `flag` (default) each dependant is flagged and one high-priority `test_run`
  item of kind `retest_after_rollback` is queued per component; with `revert` the dependants
  that were changed after the rolled-back work are put back to their prior versions as well.
  A `rollbacks` record, an audit entry (`rollback`, with who did it) and a `rolled_back` mark
  on each work item are written; the timeline shows the rollback as its own stop and marks the
  accepted change it undid. Only work in the open release can be rolled back. Rolling back is
  a person's decision (the route refuses agents); the circuit breaker is the one automatic
  caller.
- **Consequence:** In the application: Roll back on an accepted proposal's card, and Roll back
  its work per agent on the External agents node.

## D-110 One decision model behind four choices
- **Context:** H-24 and H-25 ask for one `DecisionModel` trait returning a choice, a score or
  yes / no, with a rules backend, used for queue priority, lock recommendation, negotiation
  outcome and anomaly score, so a learned model can replace the rules later.
- **Decision:** `kodehub_core::decision::DecisionModel` has one method that takes a `Question`
  (`QueuePriority`, `LockRecommendation`, `NegotiationOutcome`, `AnomalyScore`) and returns a
  `Decision` (`Choice`, `Score`, `YesNo`). `Rules` is the only backend shipped; it is plain
  arithmetic and never calls a model. The store holds the backend (`Store::decisions`) and the
  four call sites go through it: the queue's priority (the score times 100, so the stored
  priorities are unchanged under the rules), the locks recommended with an intent, the default
  outcome of a negotiation, and the circuit breaker's score. An answer of the wrong shape or
  out of range falls back to the rules (`decide_bounded`).
- **Consequence:** `s7_guardrails.rs` swaps in a stub backend and sees each of the four uses.
  `GET /api/guardrails` names the backend in use.

## D-109 Platform on every result; a target needs its own platform; the required worker
- **Context:** O-7, O-8 and H-28: every result has a platform, a target passes only with a
  result from its platform, results can be reported from outside, each result and artifact
  records who made it, and a project can require one worker.
- **Decision:** Every `test_logs` document of a formal test carries `platform` (the worker's,
  or the hub's own operating system when the hub ran it), `worker` (the authenticated
  identity: `remote_agents/<key>`, `internal/core-worker` or `internal/runner`) and the
  `closure_hash`; `builds` carry the same. An artifact for the hub's own platform keeps its
  key (`<language>-test`); one for another platform is `<language>-test-<platform>`.
  `POST /api/test-results` accepts results from a worker or CI token with the platform the
  reporter states; for a platform a release targets, it also records an `external` build so
  the release's completeness check sees that platform. A release with targets linux and macos
  is complete only when every test has a passing result from each. With the project setting
  `required_worker` set, creating a deployment above the lowest environment is refused until
  every test of the release has a passing formal result from that worker at the version and
  closure hash it has in the release.
- **Consequence:** A Linux pass never satisfies a macOS target. The lowest environment stays
  open so a required worker has something to test.

## D-108 The worker is its own service and holds no hub credential
- **Context:** C-23, O-4 and O-6: `core-worker` takes build and test work through the API,
  runs it in ephemeral containers and uploads artifacts and results through the API only, with
  no database or storage credentials.
- **Decision:** `kodehub-worker serve` is the long-running worker. It is given the hub's
  address (`KODEHUB_HUB_URL`) and a token (`KODEHUB_WORKER_TOKEN`) and refuses to start when a
  database or object-store variable is present. It claims a test run
  (`POST /api/worker/claim`), which returns the plan and the source it needs; builds each
  bundle in a build container or fetches it by closure hash (`GET /api/worker/artifacts/…`);
  uploads what it built (`PUT`, the hub checks the hash against the plan); runs the tests in
  test containers; and reports (`/api/worker/complete` or `/fail`, with heartbeats between).
  Its containers read and write the worker's scratch space: a directory, served to the Jobs of
  a cluster on port 9100 behind a token made anew at each start and given to each Job in its
  own short-lived Secret. The Jobs get no hub storage address or token and no model credential.
  A worker's identity is a remote agent flagged `worker` with a personal access token, or the
  installation's own worker: when `KODEHUB_WORKER_TOKEN` (32 characters or more) is set on the
  gateway, that token is the principal `internal/core-worker`, which opens the worker routes
  and nothing else. With `KODEHUB_BUILDS=worker` the orchestrator leaves `test_run` items to
  workers; without it (tests, `make dev`) it runs them itself, through the same plan and record
  functions. In Kind, `deploy/k8s/core/45-core-worker.yaml` runs the worker with its own
  service account (Jobs, pods, Secrets of the namespace) and the orchestrator has
  `KODEHUB_BUILDS=worker`; the smoke test asserts that the test run was done by
  `internal/core-worker` and that the worker's environment holds no hub credential.
- **Consequence:** `core-worker` is a seventh workload of the core. The base image
  `kodehub/core-worker:dev` is now loaded into the cluster.

## D-107 Who may back up and restore, and where restore is staged
- **Context:** A dump of the whole hub holds every project and every stored credential (as
  ciphertext). H-30 gives no rule for who may take one.
- **Decision:** The dump, backup and restore routes (`/api/hub/…`) are for the system admin,
  signed in as a person; tokens of agents are refused. `kodehub backup` and `kodehub restore`
  therefore sign in with `--user` and a password read from `KODEHUB_PASSWORD` or standard
  input, never from an argument. `backup_destination` is an app-scope setting only the system
  admin changes; its secret is sealed with the hub's key when stored, and the settings API
  shows `has_secret` instead of the secret or its ciphertext. A restore uploads the dump into a
  staging folder on the hub (`<home>/restore/<id>`), which is verified against the manifest
  (every hash) before anything is loaded, and removed afterwards. Credentials in a dump stay
  encrypted with the source hub's `KODEHUB_SECRET_KEY`: the restored hub needs the same key to
  use them.
- **Consequence:** A project owner cannot take the whole hub home. S3 keys for the CLI come
  from `KODEHUB_BACKUP_S3_ACCESS_KEY` and `KODEHUB_BACKUP_S3_SECRET_KEY`.

## D-106 What "an empty hub" means for restore
- **Context:** H-30: restore loads into an empty hub and refuses a non-empty one. A hub that
  has just started is never literally empty: it has its own `hubs` record, the ontology, the
  default settings, and the admin who is signed in to run the restore.
- **Decision:** A hub is empty when it holds no contexts, containers, components, code, tests,
  requirements, use cases, work items, test results, builds or deployments, no user other than
  the caller, and no object in the object store.
  Anything else is refused with 409 and the reason. Restore then replaces every collection of
  the dump (documents and edges, with their keys) and writes every object. The caller's own
  session is kept so the command can finish; the restore writes one audit entry.
- **Consequence:** After a restore every collection and every object equals the dump, except
  `audit_log` and `has_member`, which are one longer (the restore's own entry and the caller),
  and the `hubs` record, which the running hub refreshes. `s7_backup.rs` compares every
  collection and object; `s7_hub_api.rs` does the same through the CLI across two hubs.

## D-105 The whole-hub dump format, and how the backup schedule drives it
- **Context:** H-30 asks for a dump of the whole database and the object store to a local
  folder or an S3-compatible store, driven by the `schedules` node of kind `backup`. The
  existing backup wrote one project's graph into the object store.
- **Decision:** A dump is a folder (or an S3 prefix): `manifest.json` (format
  `kodehub-hub-backup/1`, time, every collection with its type, count and BLAKE3 hash, every
  object with its size and hash), `db/<collection>.json`, and `objects/<bucket>/<key>`. The
  manifest is written last: no manifest, no dump. `kodehub-storage::dump` reads and writes it
  for both the hub and the CLI. The per-project backup into the object store is kept
  (`db_backup_hours`, the schedule of kind `backup`). When `backup_destination` names a folder
  or an S3-compatible store, the same schedule also writes a whole-hub dump there, each run in
  its own `hub-<time>` folder; every project has such a schedule, so a run is skipped when a
  whole-hub dump was written less than 30 minutes ago. The Backups node of the Configuration
  graph edits the interval and the destination, shows the last whole-hub backup, and has
  "Back up the whole hub now" for the system admin.
- **Consequence:** `kodehub backup --to <folder | s3://bucket/prefix>` writes the same format
  from the customer's machine through the API (`/api/hub/dump…`), so the two can restore each
  other's dumps.

---

## D-104 What step S6 does not do
- **Context:** Step S6 is the customer-side CLI. Some neighbouring things could have been
  pulled in; they are listed so nobody assumes they exist.
- **Decision:** Not built in S6, each with its owner:
  - Quotas, rate limits and agent caps on CLI claims (H-23): S7. A CLI-wrapped agent and the
    hub's in-process dispatcher take work through the same atomic claim, so an item is never
    given twice, but nothing yet limits how much one agent claims.
  - Deleting a node by deleting its file. A file that is gone is simply not submitted; the
    node stays. Removal is a design change made in the application.
  - Files other than `.rs` and `.py`. Opaque imported modules have no file form; they are not
    checked out.
  - Releasing locks at submit. Locks stay until the session ends or its lease runs out, so an
    agent can hand in file by file under one lock.
  - RBAC for TokenReview in the manifests. The in-cluster sign-in (D-099) needs the gateway's
    service account bound to `system:auth-delegator`. That binding is not in `deploy/k8s/core`
    yet, because no workload in the cluster runs the CLI until S7 (the local worker) and S9.
    It is tested against a stand-in TokenReview server, not against the Kind cluster.
  - A view of sessions and locks in the web application. The API serves both
    (`GET /api/agent-sessions`, `GET /api/workflow/locks`); no screen shows them yet.
- **Consequence:** The plan's S7 and S9 pick these up; the audit table in
  `docs/11-build-spec-audit-and-plan.md` says the same.

## D-103 Public agent profiles are signed with a development key
- **Context:** C-5 asks for profiles that are versioned, signed and pinnable, with the public
  key shipped in the CLI. There is no release signing infrastructure yet.
- **Decision:** Profiles are Markdown files in `crates/kodehub-core/profiles/`
  (`<name>@<version>.md`). `cargo run -p kodehub-core --example sign_profiles` signs each one
  (Ed25519 over name, version, title and body) and writes `signed.json` and `public.key`, both
  checked in and compiled into the hub and the CLI. The private key is
  `.kode/profile-signing.key` (mode 0600, git-ignored), or the file named by
  `KODEHUB_PROFILE_SIGNING_KEY_FILE`. The hub serves the signed set (`list_agent_profiles`,
  `get_agent_profile`); the CLI verifies every profile it fetches against the key it was built
  with and refuses one that fails. `kodehub profile pin <name> <version>` stores an exact
  version in the CLI configuration; a fetch of any other version is then refused.
- **Consequence:** A new machine that changes a profile must sign with its own key, which
  replaces `public.key`: fine for the pilot, not for a public release, where the key must
  live with the release process. Changing a profile's text without re-signing fails a unit
  test (`kodehub-core/src/profiles.rs`).

## D-102 One recorded contract for both MCP servers
- **Context:** C-29: the CLI's local MCP endpoint and the gateway's MCP service must have
  identical tool signatures, with a contract test and a drift check. Both already build their
  list from one catalogue (`kodehub-core/src/tools.rs`), so today they cannot differ by
  accident; the check has to keep that true when someone gives one side its own list.
- **Decision:** Each binary prints the list it serves (`kodehub mcp-tools`,
  `kodehub-server --print-mcp-tools`). `scripts/check-mcp-drift.sh` (in `make check` as
  `make mcp-drift`) fails when the two differ in a tool's name, parameters, result or
  description, when one of the eight workflow tools is missing or declares no result, or when
  either differs from `docs/mcp-contract.json`, the checked-in contract.
  `scripts/check-mcp-drift.sh --update` rewrites the contract, only when the two agree. The
  workflow tools declare their results (`outputSchema`) and return them as
  `structuredContent`. Behind the same signature the CLI does more: `checkout` also writes
  the files, and `submit_change` without `files` collects them from the working directory.
- **Consequence:** A change to any tool shows up as a change to `docs/mcp-contract.json` in
  review. The contract test (`s6_cli.rs`) runs one suite against both servers and checks each
  result against the declared result.

## D-101 Node files: one node per file, matched by tag, inode, then content
- **Context:** A4.1 and C-3, C-6, C-7, C-8: agents work on ordinary files; the CLI maps them
  to nodes and a round trip with no edits must leave the graph unchanged.
- **Decision:** A code or test node is one file holding one item (a Rust `fn`, `struct`,
  `enum` or `trait`; a Python `def` or `class`), at
  `src|tests/<context>/<container>/<component>/<name>.<ext>`. The file is the node's
  signature and body rendered by `kodehub-core/src/nodefile.rs`, and parsing it back gives the
  same signature and body, so an unedited file proposes nothing. `.kodehub/manifest.json` maps
  each path to its node, content hash, version and inode; the file also carries the node id in
  the extended attribute `user.kodehub.node` where the file system allows it. At submit a file
  the manifest does not know is matched by the attribute, then by inode (a rename), then by
  content similarity of at least 0.8 against a missing file's last checked-out text (a delete
  and recreate). A file still unmatched stops the submit with a question naming it; nothing is
  accepted while a question is open (`kodehub submit` exits with code 3). `kodehub new-file`
  and `kodehub move-file` record the intent up front, and the `intro` text tells agents to use
  them. The file hash is BLAKE3 of the text; the Merkle root is the hash of the sorted
  `node:hash` lines, a tree of two levels. Checkout sends the hashes the CLI holds and the
  root; the hub returns only the files that differ.
- **Consequence:** Files with more than one item, or with text outside the item, are answered
  with a question instead of being guessed at. A deeper Merkle tree (per directory) is not
  needed at this size and can replace the root without changing the tool signature.

## D-100 Wrapping is proved by a session credential; a direct session never claims or locks
- **Context:** C-28: the gateway refuses claim and lock from a session that is not wrapped by
  the CLI, and a header must not be enough. D-061 and the A10 text say a remote agent "never
  changes code".
- **Decision:** `kodehub agent start` opens an agent session with the CLI's own credential
  (`POST /api/agent-sessions`) and receives a session credential (prefix `khw_`, stored as a
  hash). That credential is valid only while the session's lease lasts and is the only thing
  that may call `claim` and `lock` (`auth::check`, which runs in the gateway). Any other
  caller, a person included, gets 403 with kind `cli_wrap_required` and a text that says to
  start a CLI-wrapped sub-agent with `kodehub agent start -- <your agent command>`. The
  wrapped agent never sees a hub credential: it is given a loopback MCP address and a token
  that is good only for the CLI's local endpoint. A session acts as its remote agent and keeps
  that agent's limits (no accepting proposals, no deploying, no settings). The older rule is
  now read as: a direct session cannot change code; a CLI-wrapped one hands in a proposal,
  which still passes the hub's all-or-nothing gate before anything reaches a release.
- **Consequence:** There is no attestation: a program that imitates the CLI's protocol with a
  valid token can open a session. What the rule buys is that every agent that changes code is
  watched by a heartbeat and holds leases that end when it goes silent. Stronger proof (a
  signed CLI build) would be a later step.

## D-099 Inside a cluster the CLI signs in with its service account, checked by the cluster
- **Context:** C-25: inside a cluster the CLI uses the internal gateway address and its
  service identity; the gateway authenticates both paths.
- **Decision:** The CLI is inside a cluster when the service-account token and namespace
  files exist and `KUBERNETES_SERVICE_HOST` is set. It then uses
  `http://core-gateway.<namespace>.svc.cluster.local:7878` and sends the service-account
  token, unless an address is given by flag or environment. The address order is flag,
  `KODEHUB_SERVER_URL`, cluster, configuration file, default; the service-account token is
  used only when the address came from the cluster. The hub checks a token that looks like a
  JWT with the cluster's TokenReview API (`KODEHUB_TOKEN_REVIEW_URL` overrides the address,
  for tests) and maps the reviewed account name to the remote agent whose `service_account`
  property names it (`PUT /api/agent-users/{key}/service-account`, people only). An account
  bound to no agent is refused.
- **Consequence:** Being inside the cluster grants nothing by itself. The service identity is
  a direct identity like a token: it opens a session, and only the session claims.

## D-098 Acceptance tests are checked when work is queued; a person's first request is the exception
- **Context:** H-6: every item names a target node and its acceptance tests, checked
  deterministically. The application already lets a person ask for the first code or the
  first test of a component that has no tests or requirements yet (Design menu, covered by
  Playwright). Such a request has nothing to name.
- **Decision:** `POST /api/work-items` (and so the `queue_work` tool) requires `target` as a
  node id. `acceptance_tests` are ids of tests, requirements or use cases, each of which must
  exist. When none are given the hub takes the target's own tests and the requirements that
  apply to the target or to anything it is inside. If that is still empty the request is
  refused (400) for every agent and token. For a signed-in person it is accepted with an empty
  list: the person who asked accepts the result, as they do for anything else they define.
  Items the hub creates itself (kickoff, retries, rework, flags) are not checked. The target
  must have the form of a node id; that the node exists is not checked, because planning
  items are queued about nodes that are still to be created.
- **Consequence:** An agent can never queue work that nothing decides. A person still can,
  for the first step of a new node only; the spec's sentence is stricter than that, and this
  is the one place it is relaxed. Requiring a requirement before any work could be queued
  would close it, at the cost of the Design menu's two actions on an empty component.

## D-097 Agent sessions and locks are lease records, renewed by the CLI's heartbeat
- **Context:** H-8, H-10, H-22, C-1, C-24: the CLI starts the agent, watches its process and
  owns the heartbeat; locks and claims of a silent agent expire after three missed beats.
- **Decision:** Two system collections, `agent_sessions` and `locks`, hold lease records that
  carry their project (they are not graph nodes of the ontology's project scope, like `tokens`
  and `sessions`). The interval is the setting `agent_heartbeat_secs` (default 30); a lease is
  three intervals. Each heartbeat from the CLI extends the session, the work items it claimed
  and its locks, and reports the agent's process id. A lock is on an identity node (context,
  container, component, code or test) and covers what is inside it; a lock is refused while
  another session holds the node, something above it or something inside it, and the refusal
  names the holder. `GET /api/workflow/locks` shows live locks to everyone in the project.
  When the agent's process ends the CLI sends one `exit` signal and stops beating; it does not
  release anything, so the locks and the claim end by missed heartbeats exactly as they would
  for a crashed agent. A session whose lease has run out is not revived: its credential stops
  working, and a CLI that is still running opens a new session without the old claims. Only
  the first word of the agent command is stored, because a command line can carry secrets.
  The command string runs through the user's interactive shell (`$SHELL -ic`), so shell
  functions and aliases start agents (`kodehub agent start -- clauded 2`). One word after
  `--` is shell text used as given; several words are the words of one command, each kept
  as one word. Hook signals
  (`kodehub agent signal`) are recorded as activity on the session and print nothing.
  `lease_secs` (900) and the in-process engine's leases are unchanged.
- **Consequence:** A dead agent holds work for at most 90 seconds by default. A submission is
  validated against the claim and the locks of the session that sends it (H-22).

## D-096 The cluster script reads ArangoDB through one helper
- **Context:** The owner's pre-commit secret scan (gitleaks, rule `curl-auth-user`) blocked the
  S5 commit on the new check in `scripts/k8s.sh` that the smoke test's user and project are
  gone. The line repeated `curl -u` with the root user and the local development default
  password written inline, as two older lines of the same script already did.
- **Decision:** The script sets the root credential once (`ARANGO_ROOT`, from
  `KODEHUB_ARANGO_PASSWORD` with the Makefile's local default) and every read of the cluster's
  database goes through one function, `arango_get <path>`. All four call sites use it. No
  `gitleaks:allow` comment and no `.gitleaksignore` entry were added, and the hook was not
  skipped.
- **Consequence:** The scan passes on the staged changes with the owner's own configuration.
  The default password is still the documented local development value; a real deployment
  sets `KODEHUB_ARANGO_PASSWORD`.

## D-095 Deleting an account, so the smoke test can clean up after itself
- **Context:** Plan step S5 requires the cluster smoke test to remove the user and project it
  creates. A project could already be deleted; an account could not. Earlier runs left a
  `smoke<time>` user and project in the live hub's database each time.
- **Decision:** `DELETE /api/me` deletes the caller's own account (a signed-in person only).
  It removes their sessions, their agent users and those agents' tokens, their shares and
  memberships, and the credentials and settings stored at their user scope. It is refused
  (409) while the account owns a project, and for the system admin. The audit trail keeps what
  the account did. The smoke test deletes its project, then its account, also when it fails
  (an exit trap), and then asserts that neither is in the database.
- **Consequence:** There is no admin route to delete someone else's account; nothing needs it
  yet. The users and projects left by smoke runs before this step are still in the live
  database (20 users and 21 projects named `smoke…` on 2026-12-11): this step did not delete
  data it did not create. Their owner, or the system admin through the database, can remove
  them.

## D-094 Large source bodies live in object storage (H-3): what moves and what does not
- **Context:** H-3: large files do not go into the graph database; the graph holds the
  location and a content hash. Code bodies were always stored in the version document.
- **Decision:** A project setting, `source_inline_max_bytes` (default 262144; 0 means never;
  below 1024 is refused), sets the limit. When a code or test version is written with a larger
  body, the body goes to `core-storage` at `projects/<project>/sources/<blake3 of the body>`
  and the version document keeps `body: ""` and `body_ref {hash, location, size}` (a new
  system property in the ontology). The same holds for a proposed version and for the copy of
  it inside the work item's proposal. Every reader gets the body back unchanged: node reads,
  the code graph, version loads, a node's version history, listings of versions
  (`/api/query`, the `query_nodes` tool), graph walks that reach a version (`traverse`), the
  documentation agent's input, release verification, proposals and acceptance. The version's
  `content_hash` is computed from the whole body before it moves, so hashes do not change
  (hard rule 3) and a version stays immutable (hard rule 2).
- **Consequence:** Not moved: rows of `import_staging` (short-lived), and bodies below the
  limit. Two reads keep the stored form (`body: ""` with the `body_ref`) on purpose: the list of
  proposals (a summary; opening one proposal gives the bodies back) and a backup, which
  copies the version documents as stored and the objects beside them. A backup restored
  under a new project id still points at the old project's object path, so it reads only
  while those objects exist (a known gap, not fixed in this step). Changing the limit
  does not move bodies already written. If the object store loses an object, the read fails
  with an error that names the location; it never returns an empty body as if it were the
  source.

## D-093 The object store is a setting, changed while the storage service runs
- **Context:** A7: "the customer chooses in settings in the web application where objects are
  kept: SeaweedFS run locally, or their own S3 bucket". Before, a deploy-time switch
  (`KODEHUB_STORAGE_BACKEND`) chose between the service's disk and SeaweedFS.
- **Decision:**
  1. Three choices: the storage service's own disk (`local`, the default, what every existing
     installation has), the SeaweedFS in the cluster (`seaweedfs`), or an S3 bucket (`s3`:
     endpoint, bucket, region, access key, secret key).
  2. It is an installation-wide setting, shown as the "Object store" node on the Configuration
     graph. Everyone signed in can see which store is in use; only the system admin can change
     it, and only from the app (not with an agent's token).
  3. The orchestrator tells `core-storage` first (`PUT /_config`, which checks that the store
     answers) and saves the choice only when that worked, so a bucket that cannot be reached
     changes nothing. The orchestrator re-sends the saved choice every 30 seconds, so a
     restarted storage service follows it without anyone acting.
  4. The S3 secret is encrypted with the same key as credentials and stored inside the
     setting (scope `system`, key `object_store`). It is never returned by any API, never
     logged, and the generic settings routes do not expose it. `core-storage` reports only a
     fingerprint of its live configuration.
  5. Objects are not moved when the choice changes. Reads fall back to the service's disk and
     to the cluster's SeaweedFS, so what was written before is still read.
  6. SeaweedFS is now always deployed with the core (it was optional), so the choice can be
     made without a deploy. `KODEHUB_STORAGE_BACKEND` is no longer read; `scripts/k8s.sh
     deploy` says so if it is set.
- **Consequence:** An installation that had deployed with `KODEHUB_STORAGE_BACKEND=seaweedfs`
  (the hybrid mode with scheduled backups to SeaweedFS) comes up on `local` after this step
  and must choose SeaweedFS once in the app; its objects on disk stay readable. Moving old
  objects to a newly chosen store is not built. With a customer bucket chosen and then
  unreachable, writes fail with an error; they are not silently written elsewhere.

## D-092 Packaging names (A7, P-1 to P-6): what was renamed and what was kept
- **Context:** Every image and workload must be named `core-…` or `hosted-…` and labelled
  `kodehub/layer`. A7 also says the container list is a draft and "do not split or merge
  containers only to be tidy".
- **Decision:**
  1. **Renamed:** images and workloads (the full list is `deploy/README.md`). Jobs are named
     `core-worker-<role>-…` and `hosted-agent-…` and carry `kodehub/layer` and `kodehub/role`.
     The default test container types now point at `kodehub/core-worker-<type>:dev`; a
     default row written before the rename is updated at start-up, a row someone edited is
     left alone.
  2. **Kept:** program names inside the images (`kodehub-server`, `kodehub-storage`,
     `kodehub-scheduler`, `kodehub-worker`, `kodehub`), the Kubernetes secret
     `kodehub-secrets`, and the volume claims `server-data` and `storage-data` (renaming a
     claim would abandon the data in it). The rule is about images and workloads.
  3. **`core-scheduler` stays its own workload**, a sixth next to the five A7 names. Merging
     it into the orchestrator would be a merge only to be tidy.
  4. **Stock images** (ArangoDB, SeaweedFS) keep their names and carry the layer label.
  5. **One worker base.** `kodehub/core-worker:dev` is Python plus the `kodehub-worker`
     program, which is told its role when it starts. The build image and each test type's
     image are that base plus what the role needs; they are separate images because a Rust
     toolchain or a browser does not belong in every worker.
  6. **`hosted-agent`.** The container that runs one coding agent is what the hosted "Agents"
     module will run, so it is named and labelled hosted now. Until plan step S9 moves agent
     runs out of the hub, the core orchestrator still starts it in Local when a project uses
     the container backend. The crate `kodehub-agents` is marked `core` until then, because
     the orchestrator links it. `scripts/check-layers.sh` therefore finds ten core crates and
     no hosted crate today; its test plants a hosted crate to prove it fails.
  7. **`deploy/k8s/hosted/`** holds one ConfigMap (the hosted modules that are on: none).
     Hosted workloads arrive in S9. The smoke test applies the directory with
     `--dry-run=server` and checks Local deployed none of it.
  8. **Host ports.** `core-gateway` is the only port for the API, MCP and the web
     application. ArangoDB (18529) and `core-storage` (19000) keep a host port on the Kind
     cluster because the tests in `make check` use them directly; both still require their
     own credential. The smoke test asserts that exactly these three services have a port.
  9. **The packaging check parses YAML in Rust** (`crates/kodehub-core/examples/
     check_packaging.rs`, run by `scripts/check-packaging.sh`), because the machine's Python
     has no YAML library and the check must not need one installed.
- **Consequence:** A cluster deployed before this step is moved by `scripts/k8s.sh deploy`:
  the old workloads, services and service account are deleted and the new ones mount the same
  volumes. ArangoDB restarts once (its pod template gained the label); its data is on its
  volume. Anything outside this repository that used the old image names must use the new
  ones.

## D-091 The gateway (O-5 in Local form, H-21): where callers are checked
- **Context:** A7 and O-5: one entry point for the API and MCP that authenticates and
  authorises every call, for people and agents alike, in front of an orchestrator that is not
  reachable any other way. The server did all of this in one process.
- **Decision:**
  1. `core-gateway` is a second program in the `kodehub-server` crate. It runs the same
     check the server ran (`auth::check`: session, personal access token, internal agent
     token, project scope, permission level, agent permissions) and refuses with the same
     answers (401, 403). It reads the graph to do so; it holds no state of its own.
  2. A call that passes is forwarded to `core-orchestrator` with two headers: a secret the two
     share (`x-kodehub-gateway`) and the verdict (`x-kodehub-auth`: who the caller is and which
     project the call is for). The gateway removes both headers, and `x-kodehub-ui`, from
     whatever the caller sent.
  3. An orchestrator that is given the secret refuses every call without it (401,
     `gateway_required`), valid session or not. Only `GET /health` is exempt, for the
     cluster's probes. With the secret present it trusts the verdict and does not check again.
  4. Without a secret (`make dev`, most tests) the server checks callers itself, as before.
     The check is one function used by both, so the two cannot drift.
  5. Routing: `/api`, `/mcp`, `/oauth`, `/.well-known` and `/health` go to the orchestrator;
     everything else is the web application, served by `core-web`. `/mcp` without a valid
     bearer token is answered at the gateway with the OAuth challenge. Live event streams
     (WebSocket) pass through after the same check. Sign-in, registration and the OAuth
     endpoints are public by nature and are forwarded as they are.
  6. Jobs and agent containers the orchestrator starts call back through the gateway
     (`KODEHUB_INTERNAL_URL`), with their own short-lived token, so they are checked like any
     other caller.
  7. Tests: `s5_gateway.rs`; the server's whole integration suite a second time through a
     gateway (`make test-gateway`); every Playwright test (the e2e hub runs behind a gateway);
     the smoke test from inside and outside the cluster.
- **Consequence:** The secret is generated by `scripts/k8s.sh` into `kodehub-secrets` and is
  read from the environment only. The gateway needs database access to check callers; in
  Hosted, where a customer's gateway forwards to Kodehub's (S9), that changes. A rate limit
  and per-caller metering at the gateway are not built here (S9, O-9). Found while testing and
  left as it was: `GET /api/me` with an agent's personal access token answers 404, because the
  route looks the caller up among people; it did so before this step.

## D-090 Documentation in the UI (build spec C6): the page, the buttons, and what "fast" was measured as
- **Context:** C6 makes the project document the project's front page, puts a documentation
  button on every documentable node, asks for children as accordions that load one at a time,
  and sets a speed target that must be measured (C6.4). C6.9 forbids new tabs and side panels.
  Several points needed a choice.
- **Decision:**
  1. **Front page, not a tab.** Opening a project (or the app with a project selected) shows
     the project page. It is a screen reached by the Kodehub mark at the left of the top bar
     (`project-home`), not a fifth tab; the tabs are still Design, Requirements, Work and
     Configuration. The page links to both graphs. Existing Playwright tests that assumed the
     app opens on the Design graph now click the Design tab first; nothing else about them
     changed.
  2. **Text before graphs.** The page asks for one thing: `GET /api/projects/{id}/document`.
     Every other load of the app (the graph, requirements, work, releases, health, polling) is
     held back until that text is in the DOM, or until the person leaves the page first. The
     Design graph's canvas is created the first time the graph is shown (a hidden canvas has
     no size to lay out in) and stays mounted afterwards, as before.
  3. **Children.** The project page reads the project document only, so the list of contexts
     is behind an "Explore the code" control that asks for it when opened (one request for the
     titles of one level). Every other document arrives with the titles of its children in the
     same response; opening a child is exactly one request for that child. Where a body has a
     `::children` line the list stands there; otherwise it stands after the text. "Open as
     page" gives the document its own address (`#/doc/<node>`, with `@<release>` when read
     through a release), which survives a reload.
  4. **Releases on the page** are listed newest first in the order the API returns (semantic
     versioning). Each opens in place like a child. An open release's document is marked "not
     final"; a frozen one is marked frozen, is not editable, and its children are read through
     the release, so they show the revisions it pinned.
  5. **Buttons.** On the Design graph the button is one more badge in the node's badge row
     (contexts, containers, components; code nodes too when `documentation_depth` is `code`).
     On the Configuration graph, whose nodes are canvas-drawn, an HTML layer puts the same
     button on the project node and each release node. Current: quiet. Stale: amber with a
     dot. None: greyed. One click opens the same overlay as requirements, beside the node.
  6. **Editing** is in the overlay or on the page: Markdown, a preview rendered by the server
     (`POST /api/documents/render`, the same renderer and sanitiser as a saved document), Save
     writes a revision by the signed-in person. A revision an agent wrote over a person's is
     shown under the text as a proposal with "Use this" and "Discard".
  7. **Safety twice.** The server removes raw HTML when a body is written and sanitises what
     it renders (D-089). The browser then passes the HTML through its own allow-list
     (`app/src/lib/docs.ts`) before inserting it. Mermaid runs with `securityLevel: "strict"`
     and is fetched only when a document has a diagram.
  8. **The measurement.** `app/e2e/docs.spec.ts` loads the project page five times and takes
     the time from the start of navigation to the document being in the DOM
     (`performance.mark("kodehub:project-page-rendered")`). The slowest of the five must be
     under 1000 ms. It also holds the graph's data back by 1.5 s and checks the text is shown
     meanwhile, and checks in the browser's resource timeline that only sign-in, the project
     list and the document were requested before the mark. The numbers are in
     `docs/STATUS.md`.
- **Consequence:** The measurement is on this machine, against the Vite development server and
  a local hub: it shows the page does not wait for the graph and costs one small request, not
  what a remote user on a slow link sees. A production build is one bundle and would add its
  download time. Mermaid is built as separate, lazily loaded chunks (about ninety files, one
  set per diagram type), so a document without a diagram downloads none of it.
  Images in documents are links only: uploading an image into object storage (DOC-10) has no
  UI or API yet and is left for the storage work in S5/S8. A defect found on the way: in a
  development build (React StrictMode) a Design graph mounted with its data already loaded
  stayed empty, because the "already built" marker outlived the canvas; the marker is now
  cleared with the canvas (`SystemMap.tsx`). The drawing itself is unchanged.

---

## D-089 Documentation in the graph (build spec A11): one document per node, computed staleness, a separate agent
- **Context:** A11 (DOC-1 to DOC-16) adds documents as graph data: `docs` and `doc_versions`,
  `documents` and `summarizes` edges, staleness, a documentation agent, roll-up, a depth
  setting, release documents frozen with their release, Markdown with a child directive, and a
  project document that must be readable by key. The spec leaves the mechanics open.
- **Decision:**
  1. **One document per node, by key.** A document's key is derived from the node it
     documents: `readme` for the project, `rel-<release key>` for a release, `d-<hash of the
     node id>` otherwise. So a node cannot have two documents (creating a second is refused
     with 409), and any document is one primary-key read. A retired document is made active
     again by writing it again.
  2. **Revisions are `doc_versions`,** immutable, joined by `has_version`. The `docs` node
     carries only presentation: `node`, `current` (the current revision), `rendered` (the
     sanitised HTML of the current revision with who wrote it and what it was written
     against), `frozen`, `updated_at`. `rendered` is the cache C6.4 asks for: it is replaced in
     the same write that makes a revision current, so it cannot be stale. A second, in-memory
     cache keyed by revision id serves proposals and pinned revisions.
  3. **Staleness is never stored.** A revision records `written_against` (the node version it
     was written from). Reading compares it with the node's version in the current release.
     Because versions are a Merkle tree, a code change gives new versions to the component,
     container and context above it, so their documents become stale too. The project document
     and release documents are never stale.
  4. **A proposed revision** is a `has_version` edge in state `candidate` (the API says
     `proposed`). An agent's revision written over a person's becomes one; a person accepts or
     discards it. The system's own regenerated project document never replaces a person's.
  5. **Markdown only.** Raw HTML is removed when a body is written, dropped again at render,
     and the output passes an allow-list (ammonia): no script, iframe, style, event handler or
     non-http link survives. Tables, fenced code and Mermaid blocks (as
     `<code class="language-mermaid">`) do. The child directive is a line `::children` (all
     children, from the graph) or `::child[<collection>/<key>]` (one); they render as empty
     marker elements the UI fills.
  6. **The documentation agent** is a ninth default agent type, `documentation`, with one
     permission that no other type has, `write_documents`. The API refuses a document written
     by an internal agent without it, so the coding agent cannot document its own code. It has
     its own model setting, `documentation_model` (default `claude-haiku-5-5`), and a cap of 1.
     After a work item is accepted (its tests have passed by then) one work item
     `document_node` is queued per node whose document is missing or stale, deepest first, and
     each run documents exactly one node. Its input is the node, the work item's change log,
     the current document, and either the code beneath it (the lowest documented level) or its
     children's documents and no code (roll-up through `summarizes`). Acceptances that bypass
     the gates (imports, the seed) queue nothing; `POST /api/documents/refresh` queues the
     backlog on request.
  7. **`documentation_depth`** is a layered setting: `contexts`, `containers`, `components`
     (default) or `code`.
  8. **Release documents are written by the hub,** not a model: the label, what it is based
     on, the accepted work items ("what was done") and a `::children` line. They are refreshed
     when the release is created and after each acceptance. Freezing writes a last revision
     that pins every child's current revision (`pins`: node id to revision id) and marks the
     document frozen; reading through a frozen release returns the pinned revisions.
  9. **Recorded mode.** A recording that scripts no documentation answers gets a fixed,
     built-in document that names the node, so existing recordings and the demo keep working
     with no credential. A recording that does script them fails loudly when it runs out.
  10. **API and MCP.** `/api/documents` (read, create, write, retire), `/children`,
      `/revisions`, `/status`, `/render`, `/proposals/decide`, `/refresh`, and
      `GET /api/projects/{id}/document`. Remote agents may write documents (DOC-8) under the
      same rule as everyone: over a person's revision they propose. MCP tools `get_document`
      and `write_document` are in the single catalogue.
- **Consequence:** Two existing tests changed because the data changed, not to make them pass:
  `b1_releases::a_database_from_the_previous_build_is_migrated` compares edge counts before
  and after migration and now leaves out the new project document's own `has_version` edge;
  `o6_governance_agents` counts nine default agent types (ten with its custom one). Not built
  here, as the plan says: exporting documents to a Git repository's README (DOC-10, step S8)
  and the signed delivery of the public documentation profile (DOC-8, step S6); the profile
  itself is the built-in `documentation` prompt (`crates/kodehub-agents/prompts/documentation.md`).
  The hub still calls no model: the agent runs through the same backends as every other agent.

---

## D-088 A run that waited for a build under way is not a cache hit
- **Context:** `make check` failed at `m5_agents_demo` on `duration_ms < 1000` for a run reported
  as a cache hit (about two runs in three on this machine). The run had asked for a build while
  the warm-up build of the same code, started when the proposal was accepted, was still
  compiling. It waited about 0.8 s for the build lock, found the finished artifact, and was
  reported as `cache_hit: true` with the wait counted in its duration. The UI would have shown
  that run as "cache hit · 1028 ms".
- **Decision:** A build outcome now carries `waited`: true when the artifact was not there when
  the build was asked for and appeared while the caller waited for another build. For a build,
  `cache_hit` keeps its meaning (this call compiled nothing), so build artifacts are still
  recorded once. For a run, `cache_hit` is true only when the run was served straight from the
  cache (`cache_hit && !waited`). The test was not changed.
- **Consequence:** A run that waits for someone else's compile is shown as "compiled", with its
  real duration; the next run is the cache hit, and it is fast. Covered by
  `a_run_that_waited_for_a_build_under_way_is_not_a_cache_hit` in
  `crates/kodehub-runner/tests/m2_render_build_run.rs`.

---

## D-087 Part C of the build spec: what was confirmed, chosen and left out in the UI
- **Context:** Build spec Part C (C1 to C5) is the product owner's UI review. Most of it was
  applied once already (D-065). Step S3 audited every item against the running UI, closed the
  gaps and gave each item its own Playwright test (`app/e2e/s3_ui.spec.ts`). C5 asks for the
  conflicts with the v0.1 spec and the open choices to be recorded.
- **Decision:**
  - **Names (C2.1, C2.6, C5 "Names").** The former Map is **Design**; the former Settings is
    **Configuration**. Both words live in `app/src/lib/labels.ts` and nowhere else:
    `app/src/lib/labels.test.ts` reads every source file of the app and fails when either
    word is typed outside that file.
  - **Recorded backend (C1.3, C5).** Confirmed in the code: `recorded` calls no model and
    replays the answers saved in a recording file (`kodehub-agents/src/engine.rs`,
    `default_recording`); it needs no credential. It is explained in the help text and stays
    selectable, because the demo and every automated test depend on it. It is not hidden.
  - **Kickoff (C1.7, C5).** v0.1 spec 14.2 started the chain when a project was created. The
    `kickoff` setting stays, default off; creating a project queues nothing; a person starts
    the chain with "Start the build" (`POST /api/projects/{id}/kickoff`), once.
  - **Human engagement (C1.2, C5).** v0.1 spec 4.5 and 11.2 are overridden: there is no such
    setting in the registry, the API refuses to set it, and nothing reads it. What a person
    has not defined on the Design graph is planned by agents. The v0.1 rule that a context
    *an agent* proposes waits for a person's approval is kept; a node a person adds is placed
    at once.
  - **Tabs (C2.3, C2.4, C5).** v0.1 spec 8.4 listed screens for use cases and releases. The
    tabs are Design, Requirements, Work, Configuration. Use cases are nodes on the Design
    graph; releases are nodes on the Configuration graph.
  - **Agent caps (C1.6 against C2.2).** C1.6 asks for a list of rows (agent type + number);
    C2.2 says the cap is a property of the agent type node. C2.2 is later in the order of C4
    and wins: each agent type node carries its own row, where the cap is added, changed or
    removed, validated as a whole number of 0 or more. The stored `agent_caps` value is the
    same map of type to number as before; removing a type's entry makes that type run one at
    a time, which is what the queue already did for a type without an entry.
  - **Test containers on the graph (C2.1).** Test container types hang from the Test schedule
    node (the node that holds the cadence), one node per type up to four and one node standing
    for all of them above that. They are not repeated under every single schedule, because any
    schedule's run may use any container type; drawing each type under each schedule would
    multiply nodes without saying more.
  - **Which settings are shown (C1.5).** Every row has a help icon that states what the
    setting does and its default. Four settings that had no row got one, under "Advanced":
    `agent_caps_hard_limit`, `negotiation_rounds`, `overlap_absorb_threshold`,
    `parent_ready_requires_children`. `app/src/lib/settingsMeta.ts` lists the settings edited
    on other nodes (`SHOWN_ON_OTHER_NODES`) and those not shown, each with its reason
    (`NOT_SHOWN`). A unit test in `kodehub-store/src/settings.rs` walks the registry and fails
    when a setting is in none of the three lists, or when a row's help does not state a
    default.
  - **Editing next to the node (C2.5).** A click on a context, container or component now
    opens an overlay beside it, where its description is edited (through the existing
    `PATCH /api/nodes/{collection}/{key}`) and the menu's actions are one click away. A
    double-click still folds and unfolds, and closes that overlay. An overlay opens to the
    right of its node, or to the left when the right has no room, so it does not cover it.
  - **Philosophy (C3.2).** The requirements overlay never prints the philosophy. Its link
    opens the philosophy in a second overlay beside the first.
- **Consequence:**
  - Found while writing the help texts, and **not fixed here**: three settings are in the
    registry but no code reads them: `lease_secs` (workers and the scheduler pass their own
    lease length), `test_levels_up` and `agent_model`. Showing a control that changes nothing
    would mislead, so they are in `NOT_SHOWN` with that reason. Proposed fix: wire each one or
    delete it, in the step that owns leases (S6) and in the completeness review (S11).
  - `git_export` (the scheduled Git mirror) has no editor on the graph; the Git bridge node
    exports on demand. GitHub sync (S8, build spec A4.2) replaces it.
  - A node as wide as the window leaves no room on either side; its overlay is then kept on
    screen and overlaps the node. The tests use nodes that leave room.

## D-086 Hubs are nodes again (D-056 reversed), kept apart from project walks
- **Context:** D-056 made each collection its own hub: "all users" was a query on `users` and no
  hub documents or membership edges existed. Build spec A10.4 (N-14 to N-19, N-22) asks for hub
  nodes: six top hubs hanging from the cluster, every singular node in exactly one hub, child
  hubs, hub defaults, a maintained `member_count`, and no walking of the work queue's or the
  audit log's members. `docs/ontology.md` said the opposite.
- **Decision:** The spec wins and D-056 is reversed.
  - `hubs` is a collection. A top hub's key is its kind (`hubs/users`); a child hub's key is
    `<kind>.<slug>` (`hubs/users.sales`). `has_hub` joins `meta/cluster` to the six top hubs and
    a hub to its child hubs. The cluster node is the existing `meta/cluster` document.
  - `has_member` joins a hub to each member. The edge's key is `<collection>.<member key>`, so
    the database itself cannot hold a second membership for one node.
  - A member is inserted, joined to its hub and counted in one AQL statement
    (`Store::insert_member`); a write conflict on the hub document is retried. `member_count`
    is that counter; nothing counts edges.
  - A database from an earlier build gets its existing orgs, users, remote agents, projects,
    work items and audit entries joined to their top hubs once, at start-up.
  - What D-056 protected is kept by other means. The hub edges are in their own named graph,
    `kodehub_global`; the project graph `kodehub` does not contain them, so a walk of a project
    cannot reach a hub. `Store::traverse` and `GET /api/hubs/{key}/members` refuse the
    `work_queue` and `audit_logs` hubs. Work items are listed by an indexed query on
    `work_items` (the test reads the query plan).
  - Only the system admin creates hubs, changes their defaults and moves members.
  - The six pairs are stored as the spec names them: hub kinds `orgs`, `users`,
    `remote_agents`, `projects`, `work_queue`, `audit_logs`; member types `org`, `user`,
    `remote_agent`, `project`, `work_item`, `audit_log`. The member collections keep their
    names (`work_items`, `audit_log`): N-22 says collection names do not change.
- **Consequence:** Every work item and audit entry now costs one extra edge and one counter
  update. Under heavy concurrent enqueueing the counter update is a point of contention on one
  document (retried up to 40 times); if that shows up at scale, the counter can be moved to
  periodic reconciliation. There is no UI to manage hubs yet beyond the read-only ontology view;
  the API is there.

## D-085 How the ontology is stored and enforced
- **Context:** N-1 and N-2 ask for the ontology to be stored in the graph, readable through the
  API and MCP, and enforced on every write by the API and by ArangoDB schema validation, all
  from one definition. The plan left open whether properties are embedded or separate nodes.
- **Decision:**
  - **One definition:** `crates/kodehub-core/src/ontology.def`, a small text format parsed once
    (`kodehub_core::ontology`). The stored documents, the collection schemas, the write check,
    the API and MCP output, the named-graph definitions and the reference part of
    `docs/ontology.md` are all produced from it. `model.rs` no longer has its own edge
    definitions.
  - **Stored:** one document per node type in `ontology_node_types` (key: the singular type
    name) and one per edge type in `ontology_edge_types` (key: the edge name). **Properties are
    embedded** in the type's document. They are never read on their own, and one document per
    type keeps "the ontology of a `user`" one read. The documents are rewritten at start-up
    only when the definition's hash changed (`meta/ontology`).
  - **Write check in the store:** every insert, replace and patch goes through
    `Arango::prepare` / `patch` / `db_raw`, which now apply the ontology: unknown collection,
    unknown property, wrong type, missing `req`, disallowed edge pair, update of an immutable
    node. There is no switch that turns it off. `db_raw_unchecked` exists for migrations and
    for the one test that builds a database the way an earlier build left it.
  - **ArangoDB schemas:** every validated collection gets a JSON Schema
    (`additionalProperties: false`, required properties, types). Level `moderate`: all new
    documents and changes to valid documents are checked, while a document an earlier build
    wrote that does not pass can still be read and repaired. `strict` would make the live
    database's older documents unwritable until each was migrated.
  - **Nulls:** a null is never stored. Inserts drop null properties; patches run with
    `keepNull=false`, so a null in a patch removes the property. Removing a `req` or `fill`
    property is refused.
  - **`created_at` / `created_by`:** stamped by the store on every node and edge that has them.
    `created_by` is the authenticated caller (`users/<name>`, set per request by the auth
    layer), or `system` for work the hub does itself.
  - **`sys` properties:** the generic write routes (`/api/nodes`, `/api/edges`) refuse a body
    that names one. The dedicated routes never copied client fields into them.
  - **Immutable types** refuse every update. `requirement_versions` is the one exception: the
    decision about a candidate (`state`, `decided_at`, `decided_by`, `note`, `proposal`,
    `rationale`) is recorded on the version after it is created. Those properties are marked as
    lifecycle properties in the definition and only they may be patched.
  - **System collections** (`settings`, `sessions`, `tokens`, `oauth_clients`, `oauth_codes`,
    `usage`, `notifications`, `schedule_triggers`, `import_staging`, and the two ontology
    collections) are listed as system types so that no collection is undescribed. They are not
    validated: they are plumbing outside the graph. `meta` holds the cluster node and
    bookkeeping documents, so it has no database schema; the store checks `meta/cluster`.
  - **Generic reads:** while adding the type label to node reads, the generic read routes
    (`/api/node`, `/api/nodes/{collection}`, `/api/query`, `/api/traverse`) turned out to accept
    any collection name, including `users` (password hashes), `tokens`, `sessions` and
    `secrets` (ciphertext), for any authenticated caller. They now read project types, the
    request's own project node and its own work items only; other known collections are
    refused with 403 and unknown ones with 400. A test covers it.
- **Consequence:** Adding a property or a type is one line in `ontology.def`; writing a
  property the definition lacks fails immediately, in tests and in production. The hub does a
  little more work per write (one in-memory check). `interacts_with` and `exercises` (D-065)
  stay as edge types marked "not in A10.2".

## D-084 What ArangoDB itself can refuse about edge endpoints
- **Context:** Plan step S2, criterion 2, asks that an edge with a disallowed endpoint pair is
  rejected "directly against ArangoDB ... by collection schema validation or the named graph".
  Probing ArangoDB 3.12 showed two limits. A collection schema does not validate `_from` and
  `_to`. The named-graph (gharial) API refuses an edge only when an endpoint's collection is
  not part of the graph at all (error 1947); it does not check the edge against its own edge
  definition. So `has_version` from a code version to a code node is accepted by the graph API
  even though the definition says `code` to `code_versions`. A plain document insert into an
  edge collection checks nothing about the ends.
- **Decision:** The exact pair check is in the store (`Ontology::prepare_insert`,
  `Store::insert_edge`), which every API and MCP write passes; the API is the only way to
  write the graph (CLAUDE.md). Both named graphs (`kodehub`, `kodehub_global`) are generated
  from the ontology, so through the graph API ArangoDB refuses edges that leave the graph, for
  example any project edge from or to a hub. The tests state exactly this: the store test
  checks exact pairs; the direct test checks unknown collection (1203), schema violations
  (1620) and out-of-graph endpoints (1947).
- **Consequence:** Criterion 2 is met in full through the API and in part directly: a client
  with database credentials that bypasses the hub can store an edge between two collections of
  the same graph that the edge type does not allow. **Proposed fix if that matters:** a
  computed value or a persistent index cannot express it either; the remaining options are
  one edge collection per pair (a large change to every query) or withholding database
  credentials from everything but the hub, which is already the rule.

## D-083 The ontology describes what is stored; A10.2 names are kept as `spec_name`
- **Context:** Build spec A10.2 lists every node and edge with its properties. The running
  system stores many of those under other names, chosen in earlier steps and used by every
  query, route, agent prompt, the UI and the seed: a user's `username` (A10.2: `name`) and
  `disabled` (`status`); `title` on contexts, containers, components and use cases (`name`);
  `display_name` on code; `order` on environments (`rank`); `interval_secs` on schedules
  (`every_minutes`); `owner` and `lease_expires` on work items (`claimed_by`,
  `lease_expires_at`); `pass` on test logs (`status`); `lifecycle` on design nodes (`state`);
  and others. Some A10.2 properties are edges in the graph (a deployer's image and secret).
  Some A10.2 enumerations do not match the states the code uses (work-item states, design
  node lifecycle). Renaming all of it inside this step would touch most of the code base and
  every stored document, against "layer, do not rewrite", and N-22 says collection names, keys
  and routes do not change.
- **Decision:** The stored ontology is exact about what the database holds, because it is the
  thing that validates writes. Where a stored name differs from A10.2, the property carries
  the A10.2 name as `spec_name`, shown in the API, in MCP and in `docs/ontology.md`. A unit
  test (`every_a10_2_node_edge_and_property_is_defined`) reads the A10.2 tables from the spec
  and fails unless every node, edge and property listed there exists under its own name or a
  `spec_name`, and every edge has the listed cardinality.
  - Properties the system stores that A10.2 does not list are in the ontology marked
    `in_spec: false` ("not in A10.2").
  - An A10.2 property that is held as an edge is listed with `via_edge` and is not stored
    (`deployers.image` is `runs`, `deployers.secret` is `secures`).
  - State properties whose vocabulary in the code differs from A10.2 are typed `text`, not the
    A10.2 enumeration, so the ontology does not reject states the system uses (work-item
    states `queued`, `claimed`, `blocked`, `done`, `failed`, `cancelled`, `needs_human`, …;
    design lifecycle `planned`, `in_build`, `ready_for_test`, `live`).
  - Ten rules differ from A10.2 on purpose, and the same unit test fails if the list changes:
    `projects.owner` is `opt` (a project made before the first user exists has no owner until
    that user registers; the API always sets it afterwards); `work_items.title` is `fill`
    (filled with the kind and target when left out; nothing sets a title today);
    `work_items.intent` and the five `lifecycle` properties are `opt` (absent means "not
    declared" or "computed from the children"); `agents.prompt` is `opt` (a built-in agent
    type uses its prompt file); `tests.level` is `opt` and not stored (the level is where the
    test hangs).
  - `contains` allows a level to be skipped (code directly under a context), as the importer
    and the seed do. `intends_changes` may also name the project, the philosophy or a
    requirement, for project-level work.
- **Consequence:** A10.2's property names are not the stored names in about thirty places (31 properties carry a `spec_name`). The
  spec's tables and the database disagree in name only; every A10.2 property can be found
  through `spec_name`. **Proposed fix:** either correct the A10.2 tables to the stored names
  (cheap; the generated reference in `docs/ontology.md` is the exact list), or rename the
  stored fields in a dedicated step with a migration and a full pass over the UI, prompts and
  seed. This needs the owner's decision; nothing in later plan steps depends on which. The next
  free number is D-087.

## D-082 Deploy order: no scheduler from the previous image against a migrated database
- **Context:** The first `make check` with the release rename failed in the cluster smoke. The
  new server migrated the live database at start-up (D-076: 29 releases, 3051 edges). The
  scheduler deployment was restarted only after the server, as a rolling update, so a scheduler
  pod from the previous image was still running for some seconds. It claimed the smoke's
  *Test now* trigger, marked it fired, and never created the work item (its code expects the
  old names). The smoke waited ten minutes for a test run that did not exist. Repeating the
  same steps by hand after the old pods were gone passed.
- **Decision:** `scripts/k8s.sh deploy` now scales the schedulers to zero and waits until their
  pods are deleted, then restarts storage and the server (both `Recreate`), then applies the
  rest, which starts the schedulers on the new image. No test or smoke step was changed.
- **Consequence:** A deploy has a short time with no scheduler; schedules and triggers wait in
  the database and fire when it returns. Noted, not changed here: `fire_triggers` marks a
  trigger fired before it creates the work item, so a scheduler that dies between the two
  loses that trigger. One such trigger (project `smoke_10`) is left in the live database; it is
  harmless.

## D-081 The retired-terms check: what it looks for, what it skips, and CLAUDE.md
- **Context:** Build spec Part B and plan step S1 (criterion 12) ask for a check in `make check`
  that fails when a retired term comes back: the old name of the releases collection, the old
  word for a proposal, validity timestamps deciding release membership, and release membership
  by `supports` edges. Some files must keep the old words: the decision log, the historical
  design documents, the specs themselves, and the check.
- **Decision:**
  - `scripts/check-terms.sh` (Makefile target `terms`, part of `check`) scans every tracked and
    untracked-but-not-ignored file for four patterns. With a directory argument it scans that
    directory with no allow-list; `crates/kodehub-core/tests/terms_check.rs` uses that to plant
    each term in a temporary directory and see the check fail.
  - Allow-list: `docs/decisions.md`, `docs/00-…` to `docs/10-…`, the plan
    `docs/11-build-spec-audit-and-plan.md`, the specs (`docs/Kodehub *`, `docs/Claude Code
    prompt*`), `docs/reviews/*`, `docs/STATUS.md` (the v0.1 status, history), `CLAUDE.md`, the
    check itself, lock files and generated Tauri files.
  - The migration (`crates/kodehub-store/src/migrate.rs`), the check's test and the Playwright
    spec are **not** on the allow-list: they assemble the old words from pieces, so the literal
    never appears in code.
  - The old word for a proposal is also gone from the wire: the agents' JSON key is `work_item`,
    the chat action is `open_proposal`, the requirement status is `no_work_item`.
  - `CLAUDE.md` is not edited by a build step (a step may not change the project's instruction
    file). Its hard rule 1 already describes the rename ("being renamed `releases`").
- **Consequence:** **For Stephen:** hard rule 1 in `CLAUDE.md` can now read "A **release**
  (collection `releases`)". Short local variable names such as `pv` remain in Rust code; they
  are not on the wire and the check does not look for them. `m5_live_claude_code.rs` (the live
  test that needs a model credential) was updated to the current routes but cannot run here.

## D-080 Build targets, `platform` on builds, and when a release is complete
- **Context:** H-28 and B4.10: a platform is a build target, not a branch. One release may be
  built for several platforms; a component declares its targets or inherits them from its
  container; an interpreted component has none. The spec does not say where the list lives, how
  a platform is written, or exactly what "complete" means. N-11 (the general inheritance
  resolver) belongs to S2.
- **Decision:**
  - `build_targets` is a property of the **identity** node of a container or a component (it is
    lifecycle/presentation, not content, so it does not make a new version): a lowercase,
    sorted, de-duplicated list of platform names (`linux`, `macos`, `windows`, or any name with
    letters, digits, `-`, `_`, `/`, `.`). A context refuses it. `null` clears it.
  - Inheritance is resolved at read time: the component's own list, else its container's, else
    none (`GET /api/build-targets?node=` reports the list, its source and whether it is
    inherited). S2 replaces this plain fallback with the ontology's resolver.
  - A component is interpreted when it says `language: python` or all its code is Python
    (`INTERPRETED_LANGUAGES`). An interpreted component has no build targets whatever its
    container declares.
  - `builds` documents carry `platform`. It is part of the build's key and of the unique index
    (`project, closure_hash, target, platform`), so one closure can have one build per platform.
    The platform is recorded only when the component has declared targets; other builds are as
    before (no `platform` field, never stored as null). In a cluster the platform is the job's
    (`linux`); in-process it is the host's.
  - `complete` = every test in the release has passed at its current closure hash, and every
    live use case has tests that all pass, and every (component × declared target) has a build
    that did not fail with that `platform` and its tests passed on that platform. A release with
    no declared targets is complete when its tests and use cases pass.
  - "All tests passed" is true for a release with no tests, and "all use cases passed" is true
    for a release with no live use case; a live use case with no test has not passed.
- **Consequence:** Results for platforms that Kind cannot run (Windows, macOS) come from outside
  through the API (S7, O-7); until they arrive such a release reports `complete: false`, which
  is the truth. The release-level sync (S8) reads `complete`.

## D-079 Candidate, open and frozen: two kinds of state, reconciled
- **Context:** B4.9 and N-12: the spec speaks of a "candidate release", while the ontology has
  version states `candidate | live | retired | discarded` (D-057) and release states
  `open | frozen` (D-059).
- **Decision:**
  - A **release** has exactly two stored states, `open` and `frozen`. "Candidate" is not a
    third state: it is computed, `candidate = open and not all tests have passed`, and returned
    by `GET /api/releases/{key}` with `tests_passed`, `use_cases_passed` and `complete`.
  - A **node version** keeps its four states. They say how one version fared at its gates
    (candidate: proposed and waiting; live: accepted into a release; retired: replaced by a
    newer accepted version; discarded: refused). They never decide which version belongs to a
    release: the release's tree does (hard rule 1).
  - Freezing is unchanged: the first deployment beyond the lowest environment, or by hand. A
    frozen release refuses every edit, including its label and name. A fix is a hotfix: a new
    release `based_on` (and `hotfix_of`) the frozen one.
  - The status fields are computed for one release at a time, not in the list (the list stays
    one cheap query).
- **Consequence:** The UI shows a `candidate` badge on a release's overlay; a frozen release is
  never a candidate, whatever its tests say.

## D-078 The root hash of a release
- **Context:** H-29, B4.8: every release carries a Merkle-style hash of all it contains, in its
  own field, so a release can be verified and two releases compared without walking both.
- **Decision:**
  - Every node version already has a `tree_hash` that covers its own content hash and the tree
    hashes of its children. `root_hash` = BLAKE3 of `"kodehub-release-v1\n"` followed by one
    line `<identity node id>\t<tree_hash>\n` per root context version, sorted by node id.
  - It is a `sys` field: written in the same transaction as the compare-and-set that moves the
    release's tree, never accepted from a client (400).
  - It covers the tree only. The label, name, state and timestamps are not part of it, so two
    releases with identical trees have equal root hashes, and freezing or relabelling does not
    change it.
  - `GET /api/releases/{key}/verify` (MCP `verify_release`, CLI `kodehub release verify`)
    recomputes every hash from the leaves up and compares.
- **Consequence:** An empty release has the hash of the prefix alone. The prefix carries a
  version so the construction can change later without ambiguity.

## D-077 Release labels: numbers, saved defaults, ordering, hotfixes
- **Context:** H-17, B4.5 to B4.7, N-10, A12 question 1: labels follow semantic versioning;
  numbers the user leaves out are filled and **saved**; `1.2.3a` must sort before `1.2.3b`.
  Open points: the first label, what a new minor does to patch, uniqueness, and the hotfix label.
- **Decision:**
  - Stored fields: `major`, `minor`, `patch` (integers, filled), `prerelease`,
    `build_metadata`, `name` (optional; absent when not given, never null). `label` is computed
    and stored by the server as `major.minor.patch[-prerelease][+build_metadata]`; a client
    cannot set it. The document key stays `r<number>` (creation order); every route also accepts
    the label.
  - Ordering is one function, `kodehub_core::semver::ReleaseLabel::precedence` (semantic
    versioning 2.0.0 precedence; build metadata ignored). Lists are newest first by it.
  - Lenient input: `1.2.3a` is read as prerelease `a` and written `1.2.3-a`, so it sorts before
    `1.2.3b` and before `1.2.3`.
  - Fill rule, relative to the highest existing release: major = given, else the previous
    major; minor = given, else the previous minor when the major is the same, else 0; patch =
    given, else one more than the highest patch on that major.minor, else 0. So giving only a
    new `minor` starts patch at 0. The first release of a project is `0.1.0`.
  - A label (without build metadata) is used once per project; a second use is a conflict.
  - The filled numbers are saved on the release. Relabelling an earlier release later does not
    change them. A release can be relabelled or renamed only while it is open.
  - A hotfix takes the frozen release's major and minor and the next free patch on that line.
- **Consequence:** The UI previews the next label with the same rule
  (`app/src/lib/releases.ts`); the server remains the authority. Deployments store
  `release_label`.

## D-076 `releases` and `has_release`: the rename and the start-up migration
- **Context:** B1, B5.1, N-9: the project-level snapshot is called a release everywhere. The
  code had the collection, the project's edge, the project's pointer, the routes, the MCP tools
  and the CLI under the old name. CLAUDE.md's pilot rule says no migration of v0.05 data, but
  the live Kind database was created by the previous build and plan criterion 1 asks for a
  migration.
- **Decision:**
  - Collection `releases`; the project's edge `has_release` (identity nodes keep
    `has_version` for their own versions); project field `default_release`; routes
    `/api/releases…`; MCP tools `list_releases`, `get_release`, `new_release`, `freeze_release`,
    `verify_release`; CLI `kodehub release new|list|show|verify|freeze|diff`; event
    `release.changed`; timeline stops of kind `release`.
  - `migrate_releases` runs at bootstrap, before the schema is ensured, and only when the old
    collection exists. It drops the named graph definition (not the data), copies each old
    document to `releases` under the same key with a label `0.1.N` in creation order, rewrites
    `_from` / `_to` of every edge and every stored reference to the old ids, moves the
    project's edges to `has_release`, computes root hashes, drops the old collection, and lets
    bootstrap re-create the graph. It is idempotent: a second start finds nothing to do.
  - The old collection name appears in code only inside the migration, assembled with
    `concat!`.
- **Consequence:** The live hub database in Kind is migrated the first time the new server
  starts (during `make check`'s cluster step). Releases created before this build are labelled
  `0.1.0`, `0.1.1`, … in creation order; their old free-text names are kept in `name`.

## D-075 N-22 (plural hub to singular member type): where it came from and how it is planned
- **Context:** While step S0 was being verified, the build spec gained N-22 in A10.4 and the
  drawing `docs/img/ontology-drawing-2026-11.png` appeared (both last written Dec 10, 20:20
  PST). N-22 is labelled "owner's clarification, 2026-12-10" and contains a passage marked
  "Build agent's reading, to be corrected if wrong". That clarification is not in the request
  that started this build, and the build steps cannot confirm who wrote it. For a short time the
  paragraph was unfinished; it is complete now and the file has not changed since. N-22 does not
  contradict N-14 to N-21: it makes the same hub pattern explicit and adds a singular type label.
- **Decision:**
  - N-22 is treated as a governing requirement, because it is in the build spec and the spec
    wins. It is owned by S2 (audit row, Covers line, criterion 11, section 4 of the plan).
  - The reading written in N-22 is the one built: each node type in the stored ontology has a
    singular type label and its plural collection name; the six hub kinds are presented as hub
    and member type joined by `has_member` with 1:M; for project-scoped types the project is the
    hub. Collection names, keys and routes stay as they are.
  - Where the drawing differs from the spec, the spec wins, as N-22 itself says.
  - Nothing in the spec was edited by the fixer of S0.
- **Consequence:** **For Stephen to confirm:** that N-22 and the drawing are yours and that the
  "build agent's reading" is what you meant. If not, S2 criterion 11 changes and nothing else.
  The next free number is D-076.

## D-074 Build-spec audit and plan: ownership of requirements, deferrals, the gate
- **Context:** Build spec instruction 2 asks for an audit and a step plan before any change
  (`docs/11-build-spec-audit-and-plan.md`). Some requirement ids span two steps, some are marked
  open or later, and the baseline `make check` was not green on the untouched tree.
- **Decision:**
  - **One owning step per id.** H-28 is owned by S1 (declared targets, `platform` on builds,
    completeness); S7 supplies per-platform results through O-7. O-5 is owned by S9 (forward
    mode); S5 delivers its Local form. C-23 is owned by S7 (the local worker); S6 delivers the
    CLI half. N-11 is owned by S2 (the inheritance resolver); S1 adds `build_targets` with a
    plain container fallback that S2 replaces. H-3 and H-21 go with the gateway and storage
    step (S5), H-5 to H-7, H-14, H-15 and H-22 with the CLI step (S6), H-4 with rollback (S7).
  - **Not built, with reason:** H-26 (nothing to measure without an external decision model),
    H-27, O-10 and F-9 (the spec defers them), F-4, the licence limit and A12 questions 2 to 5
    (open), O-11 (a stated limit), a second release head (B3), Windows and macOS test clusters
    (Kind is Linux; other platforms report results from outside, O-7).
  - **Workflow tools live in the one catalogue** (`kodehub-core/src/tools.rs`), so the CLI's
    MCP and the gateway's MCP are generated from the same definitions (C-29).
  - **The five-container core is reached by naming plus one new binary** (`core-gateway`),
    not by splitting crates (P-2).
  - **The gate installs its own browser.** The baseline failed only because the Chromium
    build for the installed Playwright (1.65.0, build 1254) was not on this machine.
    `make ui-test` now runs `npx playwright install chromium` first (a no-op when present).
  - **Numbering.** Two entries are numbered D-065 (the UI review of Dec 1, below, and the tier
    model). They are left as they are; refer to the first as "D-065 (UI review)".
- **Consequence:** Steps S1 to S12 in `docs/11-build-spec-audit-and-plan.md` each list the ids
  they close. The next free number after D-075 is D-076.

## D-065 UI review of Dec 1, 2026: two graphs, fewer clicks, settings that explain themselves
- **Context:** Stephen's review of the v0.1 build
  (`docs/reviews/20261201-Kodehub UI Feedback Update Guide for Claude Code.md`). Where the guide
  conflicts with the v0.1 spec, the guide wins (its own rule). This records the choices it left
  open and the spec sections it overrides.
- **Decision:**
  - **Names.** The Map tab is now **Design** (`DESIGN_LABEL` in `app/src/App.tsx`): what we are
    building, from contexts down to the code. Settings is now **Configuration**
    (`CONFIGURATION_LABEL` in `app/src/screens/ConfigurationScreen.tsx`): how we are building
    it. Each name is one constant, to change easily if Stephen prefers another (open question
    in the guide §5).
  - **Human engagement removed** (overrides spec §4.5, §11.2). The `human_engagement` setting
    is gone from the registry, the UI and every reader. Anything a human has not defined on the
    Design graph is the agents' to plan. Kept from the spec: a new context *an agent* proposes
    still waits for a human (the guide keeps that rule unless Stephen says otherwise). A
    context, container or component a *person* adds on the Design graph is placed at once.
    Human approval of every plan (the v0.05 demo flow, used by the recorded demo tests) is now a
    deployment switch, `[agents] human_approves_plans` in `config.toml`, not a project setting.
  - **Kickoff off by default** (overrides spec §14.2). Creating a project starts no agents. A
    person starts the build with **Start the build** on the Design graph
    (`POST /api/projects/{id}/kickoff`, once per project; write access). The `kickoff` setting
    still exists for anyone who wants the old behaviour; its default is now `false`.
  - **Recorded backend** stays selectable, labelled "Recorded (demo and tests)", with help text
    saying it calls no model and only replays a recording (verified in
    `crates/kodehub-agents/src/backend/recorded.rs`).
  - **Tabs folded into graphs** (overrides spec §8.4). Use cases are nodes on the Design graph,
    drawn inside the first node they exercise (new edge `exercises`: use case → context,
    container, component or code). Releases (project versions) and environments are nodes on
    the Configuration graph; the Releases and Use cases tabs are gone. The status bar's Releases
    button opens Configuration.
  - **Design relationships.** "Connect to another node" draws an `interacts_with` edge (C4 or
    code → C4 or code, optional `label`). It is design intent only: it changes no build, test or
    coverage, so the API writes it directly (code edges still go through proposals). Existing
    databases get the two new edge definitions added to the named graph at start-up.
  - **Adding code and tests from the menu** queues a work item (coding / test author) with the
    person's description; agents write code and tests, people never do directly.
  - **Concurrency caps** are edited on each agent type node; the stored `agent_caps` shape is
    unchanged. The **test cadence** is edited as rows (level, interval, unit), stored in the
    same `test_cadence` shape (hours, `code: "on_landing"`); removing a row returns that level
    to its default. The server now validates `test_cadence`.
  - **Password-manager prompt.** Secrets are typed into a masked text field
    (`-webkit-text-security`), never `type=password`, with distinct names and
    `autocomplete="off"`, so browsers do not offer to save them as a sign-in password.
- **Consequence:** Six tabs became four (Design, Requirements, Work, Configuration). The
  `docs/Kodehub v0.1 Requirements Layered Spec` sections named above no longer describe the
  product exactly; this entry is the record of the difference.

## D-073 Outage reservoir (spec update, 2026-12-10)
- **Decision:** The reservoir logic in O-10 is decided and built after version one. Items come from the bottom of
  the priority list with no dependencies either way, only when the work ahead would outlast the window,
  allowing for parallel agents (my refinement, accepted). Buffered changes replay on reconnect and conflicts
  become normal work items.
- **Consequence:** Build spec O-10 rewritten; open question closed.

## D-072 Core container list (spec update, 2026-12-10)
- **Addendum:** The "coordination service" is named the orchestrator (`core-orchestrator`), matching the repo's
  existing name and Stephen's wording. The orchestration agent of O-2 is its cluster-care role, with narrower access.

- **Decision:** The persistent core starts as five containers: gateway, coordination service, ArangoDB,
  storage and web app. Storage is S3-compatible, either a local object store (SeaweedFS is a candidate) or
  the customer's own S3 bucket, set in the web app. Ephemeral containers map to agent roles (coding, test,
  deploy, others) and are added later. In the first build the coordination service also holds the
  rules-based orchestration actions; that last point is my reading of "the coordination service is basically
  the orchestration".
- **Consequence:** Build spec A7 updated; the container-list open question is closed.

## D-071 Orchestration agent starts as rules and settings (spec update, 2026-12-10)
- **Decision:** Actions are scaling ephemeral containers by type, adjusting concurrency caps within the
  budget, restarting unhealthy containers, pausing or resuming new work, triggering backups and raising
  alerts, mostly driven by settings a person changes in the web app. It starts as deterministic rules; a
  decision model waits until required.
- **Consequence:** Build spec O-2 and O-12 updated; open question closed.

## D-070 Delivery of hosted builds (spec update, 2026-12-10)
- **Decision:** By default Kodehub hands the finished build back to the customer to download. Deploying to
  a server the customer names is an additional paid service, done only with credentials the customer provides.
- **Consequence:** Build spec F-7 and F-6 updated; the delivery open question is closed.

## D-069 What the orchestration agent may see (spec update, 2026-12-10)
- **Decision:** The orchestration agent sees operational metadata only (health, resource use, queue depth,
  lock and lease counts, error rates), never code, diffs, prompts, documents or test output, and acts only
  through a short logged list of cluster actions. It may be a decision model rather than an LLM; to be
  settled later.
- **Consequence:** Build spec O-2 and open question 8 updated.

## D-068 One gateway container; the CLI keeps its name (spec update, 2026-12-10)
- **Context:** The local gateway idea (D-067) generalised: every cluster needs one entry point, and the CLI
  now looked too small a name.
- **Decision:** Every cluster has one container named `gateway`, the same in every configuration, handling
  API, MCP routing, authentication and authorization. In Local it routes inside the cluster; with a hosted
  core it forwards to it. The admin web app is its own small container. The CLI keeps its name for the
  narrow job of wrapping an agent, heartbeat, checkout and a local MCP endpoint. It detects whether it is
  inside the gateway's cluster, and the gateway authenticates every CLI either way. People may connect
  Claude Code directly through MCP for additive work, or through the CLI for full agent behaviour.
  The name `local gateway` is dropped. The web-app separation and the in-cluster-is-not-trusted rule
  were my recommendations, accepted in conversation.
- **Addendum:** The CLI's MCP server and the gateway's MCP server must have identical tool signatures (C-29).
- **Consequence:** Build spec O-5, C-23, P-5, A4.5 (C-24 to C-27) and the container table updated.
  Supersedes the naming in D-067.
- **Addendum:** A direct Claude Code session takes no locks. The gateway refuses lock and claim calls from any
  session not wrapped by the CLI and tells it to start CLI-wrapped sub-agents, which carry the heartbeat (C-28).

## D-067 Local gateway for a local ephemeral side with a hosted core (spec update, 2026-12-10)
- **Context:** A hosted customer who runs their own ephemeral cluster needs the CLI to work unchanged.
- **Decision:** A lightweight local gateway (name is my proposal) beside the local cluster accepts the
  hub's calls, wraps them transactionally and passes them to the hosted core, which alone owns locks,
  claims, the queue and the graph. For outages, a reservoir of three to five low-dependency work items
  and a 30 to 60 second timeout are proposed, not for version one. Model calls fail when the customer's
  own network is down, which Kodehub cannot change.
- **Consequence:** Build spec A5 (O-5, O-10, O-11), C-23 and the container table updated.

## D-066 Local and Hosted with modules replace the three tiers (spec update, 2026-12-10)
- **Context:** The three-tier model forced a hard middle tier. Customers want different splits: testing
  local, build central, or all compute local. Tier one and tier three were easy; tier two was not.
- **Decision:** Two offerings. **Local**: everything on the customer's machine or cluster, free up to a
  license limit; company self-hosting is allowed and is Local. **Hosted**: Kodehub always runs the
  persistent core (graph, queue, locks, releases, API and MCP, access control, backups) and the
  orchestration agent, which tends the cluster and cannot see coding agents' work. The customer chooses
  which other parts Kodehub also runs from a short fixed module list: Testing, Build and release, Agents,
  or Everything, pre-bundled into a few standard packages so there are not as many cluster configurations
  as customers. Pricing: an entry price for the core, kept as low as possible while revenue positive, plus module
  compute and tokens plus a markup that must cover all costs (20% is an example), with an optional budget cap. D-065's placement rules (hub never calls a generative LLM; tier two
  work on the customer's side) now describe Hosted with only the core. I renamed the container prefixes
  to `core-` and `hosted-` (Stephen: hosting is a range of shades, so host and agent are one family) because the tier names are retired.
- **Consequence:** Build spec Overview, A1 to A2, A3 intro, A5 to A9, DOC-8, C-22, C-23, H-27, H-30 and
  A12 rewritten. A marketplace for third-party agents is noted as a future feature (F-9). Supersedes D-065.

## D-065 Tier model: one hub, three placements (spec update, 2026-12-10)
- **Context:** The first three-tier spec stacked the tiers as layers (hub, then monitor, then factory) and
  mixed up where the hub runs with who supplies the agents. Later talk showed two separate questions.
- **Decision:** The hub and the CLI are the same software in every tier, and the CLI only needs a hub
  address. Tier 1 (individuals, free): everything local, including agents, orchestrator roles, builds
  and tests, with the customer's own tokens; backup is a database dump to a folder or S3 (H-30), separate
  from the GitHub sync. Tier 2 (teams and regulated companies): Kodehub hosts one private central hub with
  deterministic central coordination; agents, orchestrator roles that use an LLM, builds and tests run on
  the customer's side with their own models, and finished work and results stream up. Tier 3 (hands-off):
  everything central, tokens passed through. The hub never calls a generative LLM in any tier. Tier 2
  orchestrator roles on the customer's side is proposed, not confirmed (A5, O-4).
- **Consequence:** `docs/Kodehub Build Spec - Tiers, Ontology, Releases and UI.md` sections Overview,
  A1 to A3, A5 to A9, A11 (DOC-8) and A12 were rewritten. Test and build placement (O-5) changed for tier 2.
  A local worker (`t1-worker`) and a configurable hub address are new build items. The code today runs
  its agents inside the orchestrator, which is the tier 3 shape; it is not changed until the tier split step.

## D-064 Releases, naming and GitHub sync (spec update, 2026-12-10)
- **Context:** The three-tier spec settled wording and rules the code and docs did not yet reflect.
- **Decision:** A *version* belongs to any node; a *release* belongs to a project. Release labels
  follow semantic versioning (major.minor.patch required, optional pre-release, build metadata
  ignored for ordering) and every release has a `root_hash`. Platforms are build targets of one
  release. One stream, no branches. Bidirectional GitHub sync is in scope, pushed per the
  user-chosen granularity (default every complete release; timer minimum 15 minutes).
  `project_versions` is to be renamed `releases` (see `docs/Claude Code prompt versioned releases model.md`).
- **Consequence:** `CLAUDE.md` hard rules 1, 4, 5, 6 and the non-goals were updated. Remaining
  leftovers in code (the word "changeset" in agent prompts, UI strings and engine names) are to be
  cleaned up with the rename.

---

## D-063 Choices made while porting the code to the ontology
- **Context:** Porting the server, agents, CLI and UI to the v2 ontology (D-055 to D-062)
  raised questions the ontology leaves open.
- **Decision:**
  - **History is per project version.** The time slider's stops are project versions (opened,
    frozen) and the proposals accepted into them; picking one shows that project version
    (`/api/map?at=<project version>`). A frozen version is an exact snapshot; an open one is
    shown as it is now, because its tree changes in place while open (D-057). Timestamps are
    no longer a way to address history.
  - **Decisions are not traceability.** Requirements of kind `decision` record a choice: they
    are listed with the nodes they apply to, but are not tested, do not count in coverage, and
    do not make code reachable (orphans). `/api/requirements` lists the others.
  - **Health and coverage do not cross a language binding.** `binds_to` makes code reachable
    (no orphan), but a wrapper's health and a requirement's tests are its own language's tests,
    as in v0.1.
  - **Settling a work item with its proposal.** Accepting a proposal completes its work item
    whatever state it is in (a human may drive a still-queued item). A human rejection cancels
    the item (never retried); an escalation fails it, so the queue retries or hands it to the
    architect.
  - **Remote agents never drive a proposal.** `/api/work-items/{key}/proposal/…` is refused to
    remote agents, as v0.1 changesets were; they may still create and follow work items.
  - **Proposing a version without `attributes` keeps the base version's** (imports, derives);
    an explicit `{}` clears them.
  - **Bisect follows the version line** (`based_on` from bad back to good); a hotfix branch is
    not on the line of later releases.
  - **Requirement history lists every version**, the current one included, newest first, with
    its state (accepted, proposed, rejected); the UI shows the earlier ones.
  - **A recording replays per project, from the server.** Agent containers are fresh for every
    task, so a container that loaded the recording itself always replayed its first answer
    (in the cluster a blind review could never pass). The server now keeps each project's
    position in the recording and hands every container its answer; the container still runs.
  - **Test ids in the UI use local keys** (`req-r1-…`, `badge-life-contexts/x`), so they read
    the same in every project.
- **Consequence:** The UI's history banner names a project version instead of a time. Tests
  cover each choice (server `m4`, `m7_deployments`, runner `m8`, store `o4`).

## D-062 Agents, schedules and audit in the ontology
- **Context:** The ontology (`docs/ontology.md`) gives agents, schedules, chat and audit their
  own places. Agent types were a fixed list in code; schedules were global records with a
  target string; negotiations, chat messages and intents were separate collections.
- **Decision:**
  - `agents` are per-project agent types seeded from the built-in defaults (coding,
    test_author, review, planning, architect, import, design, sysadmin). Each has a start-up
    `prompt` and `permissions`: the actions (MCP tools) it may use. Defaults are wide — one
    agent doing most of a build cycle is cheapest; review and testing stay separate for
    safety, not efficiency. The engine and the MCP server refuse a tool outside the agent's
    permissions, and whatever the permissions say, the reviewer of a work item is never the
    agent instance that wrote it.
  - `schedules` are project-scoped and point at what they act on with a `targets` edge.
  - Negotiations and agent conversation are `agent_chats` threads with `agent_chat_msgs`;
    messages are addressed to work items (which outlive the ephemeral agents) and may
    `refers_to` any node.
  - `audit_log` entries carry actor, on-behalf-of, project, action, target and time as
    properties (no edges: high volume, rarely traversed).
- **Consequence:** Adding an agent type or narrowing one is project data, not code.

## D-061 Identity: remote agents, secrets, access edges
- **Context:** Internal agents (coding, testing, review…) are ephemeral containers working
  for the orchestrator. External AI clients that sign in like a user are a different thing.
- **Decision:** `users` holds humans only; `remote_agents` holds external agents with an
  `acts_for` edge to one or more users (M:M: one agent may serve a team, a user may have many).
  Remote agents may add work items, edit requirements and start tests; they never change
  code, build or deploy (refused by the API). Credentials become `secrets` with `secures`
  edges to the holder (org, user, remote agent, deployer); the value stays ciphertext (D-040).
  Org membership is `works_with`, project access `has_access` with a permission; the
  project's `owner` (an org or a user) is a property that decides which credentials and
  settings layer apply, independent of how many admins it has.
- **Consequence:** Agent users and their tokens are re-created as remote agents; internal
  agent tokens are unchanged.

## D-060 Deploy targets, deployers, deployments
- **Context:** One project version may need compute in AWS, auth in GCP and data on internal
  servers in PROD, while in DEV everything runs in a local Kind namespace. The code must not
  change between environments.
- **Decision:** A `deploy_target` is a logical name the code uses ("aws"); cloud-specific
  versions say `deployed_to` it, everything else uses the project's `default` target. A
  `deployer` is exactly one (environment, deploy target) pair and holds the real setup
  (endpoint, image via `runs`, secret via `secures`). A `deployment` is one project version
  into one environment; it `uses` the environment's deployers for the targets the version
  needs, is retryable (pending → awaiting_approval → running → succeeded | failed) and
  `logs_to` immutable `deploy_logs`. The environment link of a deployment is explicit
  (`has_deployment` from both the project version and the environment), and all its deployers
  must belong to that environment (checked on write). v0.1 ships one deployer kind,
  `k8s_namespace` (the environment's namespace in this cluster); `k8s_remote` (another
  cluster through a kubeconfig secret) is the next kind and needs no model change.
- **Consequence:** "Which environments is v123 in" is a query over its succeeded,
  not-superseded deployments. Hard rule 5 changes: an environment may hold several project
  versions at once (prod plus a hotfix, one per cloud); `max_releases` stays as an optional
  per-environment limit.

## D-059 Releases are project versions
- **Context:** A release must be referencable and immutable once deployed, and several can be
  live at once (a hotfix while the next release is under way; one per cloud).
- **Decision:** There is no separate release node. A `project_version` is the release: open
  while work is accepted into it, frozen when the orchestrator or an architect agent decides
  it is done or on its first deployment beyond the lowest environment. `based_on` links it to
  the version it started from; a hotfix is a new open project version based on a frozen one,
  starting with the same tree. New project versions are created deliberately (a milestone, a
  hotfix), not per change. Selection rules, `supports` edges and `cloned_from` are removed.
- **Consequence:** Work items name the open project version their changes go into; with
  several open, the project's `current_version` is the default. A fix accepted into a hotfix
  is carried into the current version by the orchestrator when the node did not change there
  since, otherwise by a work item.

## D-058 No changesets: work items carry the proposal
- **Context:** Every code-changing work item owned exactly one changeset; code is changed only
  by internal agents; agents coordinate up front through intents and negotiation, never by
  merging after the fact.
- **Decision:** The changeset collection and `proposes` are removed. The work item holds the
  proposal (plan, candidate versions, edges, change log, review findings, test results) and
  its stage; candidate versions are `has_version` edges with `state: candidate` and the work
  item key. Agents write only the versions of nodes they change; the orchestrator builds the
  ancestor chain at acceptance, inside the transaction that moves the project version's root,
  against the tree as it is at that moment. Gates (orphans, affected formal tests, blind
  review) are unchanged.
- **Consequence:** Two agents on disjoint nodes never lose each other's work and need no
  rebase; a dependency that moved underneath a change changes its closure hash, so its tests
  rerun. Work items are kept after completion as the record of the change.

## D-057 The version tree replaces the single stable version
- **Context:** With one global stable version per node and validity intervals, two releases
  could not be live at once, and a release had to point at every version it contained.
- **Decision:** Versions link to their child versions (`contains`, written once), from
  `project_versions` down to code and test versions. A version's key is derived from its node
  and a hash of its content plus its children's ids, so unchanged subtrees are shared between
  project versions. "The version of N" always means "in project version P", by default the
  project's `current_version`. `validFrom` / `validTo` and the one-stable-edge index are
  removed; hard rule 1 becomes "at most one version of a node per project version". Code
  relationships (`calls`, `depends_on`, `member_of`, `binds_to`, `tested_with`) stay between
  unversioned nodes and are resolved through the project version; closure hashes are
  computed per project version.
- **Consequence:** A change writes one new version per ancestor level plus edges to all of
  their children (the sum of fan-outs along the path), not only deltas.

## D-056 Global collections, hubs and names
- **Superseded by D-086:** hubs are nodes again (build spec A10.4).
- **Context:** The drawing has hub boxes (orgs, users, remote agents, work queue, audit logs)
  so a project or the cluster is not saturated by edges to high-volume detail.
- **Decision:** In ArangoDB the collection is the hub: no edge is written from the cluster or a
  project to each work item, audit entry, user or org; they are indexed queries. Global
  collections drop the `kodehub_` prefix and take the ontology names. Plumbing collections
  (settings, sessions, tokens, OAuth, usage, notifications, schedule triggers, meta) stay
  outside the graph.
- **Consequence:** `docs/ontology.md` lists node and edge collections; the system collections
  are listed separately.

## D-055 One set of collections for every project
- **Context:** v0.05 gave every project its own collections (`<project>__<name>`) and named
  graph (kept in D-041). The schema grew with every project, adding a project was a structural
  change, and cross-project work was impossible.
- **Decision:** One fixed set of collections and one named graph. Every project-scoped document
  and edge carries `project` (indexed), and every project-scoped key starts with
  `<project>.`. The store enforces hard rule 9 on write (keys, `_from` and `_to` must belong
  to the request's project) and filters every collection scan to the request's project. The
  named graph's edge definitions list the exact from/to collections of the ontology, so the
  database itself refuses an edge between the wrong kinds of node. Supersedes the tenancy part
  of D-041.
- **Consequence:** A disjoint SmartGraph sharded on `project` is a deployment choice later, not
  a redesign. Deleting a project deletes its documents.

## D-054 SeaweedFS as the self-hosted S3 tier (MinIO dropped)
- **Context:** MinIO's community edition is no longer a dependable open-source option (no
  published community binaries or images, admin features removed, community edition in
  maintenance). D-046 had already replaced it with our own `kodehub-storage`, but only because
  its images could not be pulled here, and left no self-hosted durable object store.
- **Decision:** Two roles, deliberately separate:
  - `kodehub-storage` stays the only object interface Kodehub components talk to (project-scoped
    keys, Kodehub tokens, local / cloud / hybrid modes, per-project backups). It does **not**
    grow into an object store (no replication, erasure coding or healing).
  - **SeaweedFS** (Apache 2.0, `chrislusf/seaweedfs:3.97`) is the optional self-hosted S3 store
    behind it, reached as an ordinary SigV4 upstream. Garage was set aside as AGPLv3 (the same
    concern as MinIO); RustFS as too young; Ceph RGW as too heavy for one cluster.
  - `deploy/k8s/optional/seaweedfs.yaml`: one pod in single-server mode with its S3 gateway on a
    ClusterIP service. `KODEHUB_STORAGE_BACKEND=seaweedfs scripts/k8s.sh deploy` applies it,
    generates its S3 identity into `.kode/k8s-secrets.env`, and switches storage to hybrid with
    SeaweedFS as the cold tier through the `storage-profile` ConfigMap and the `storage-upstream`
    Secret. The default stays `local`.
  - The storage service creates its upstream bucket at startup (S3 CreateBucket, "already
    exists" is fine, retried while the store starts).
  - `make check` runs `scripts/k8s.sh seaweed-check`: `kodehub-storage/tests/s5_seaweedfs.rs`
    against the in-cluster SeaweedFS (bucket creation, a wrong secret refused, cloud-mode
    objects, hybrid full + incremental backups, single-project restore). With the SeaweedFS
    profile, the smoke test also checks that a backup reaches the cold tier.
- **Consequence:** Moving to AWS S3, GCS (S3 interop) or another S3 store is a change to the
  profile values only. SeaweedFS's S3 coverage is partial, but Kodehub uses only put, get,
  delete, list and create-bucket.

## D-053 Sysadmin timer and the test budget
- **Context:** Spec §11.4 (a cluster manager agent wakes on an interval, sleeps when all is
  well, sets caps to fit the compute) and §11.5 (turn a test budget into a concrete plan; the
  daily run is always kept).
- **Decision:** Every `KODEHUB_SYSADMIN_SECS` (600) the orchestrator runs a deterministic check
  (CPUs, 1-minute load, agent work queued vs running). All well → nothing, no LLM call. Work held
  back by caps or an overloaded machine → one low-priority `sysadmin` work item carrying the
  metrics and current caps; the agent answers `set_caps`, written at app scope as a
  system-managed value (human hard limits are never written this way). The scheduler scales the
  component / container / context intervals by `demand / budget` when the estimated test time
  per day (average formal run time × runs per day) exceeds `test_budget_pct` of the cluster's
  CPU-seconds (`KODEHUB_CLUSTER_CPUS`, else this machine); the daily project run is outside the
  budget.
- **Consequence:** The test author agent can still override individual cadences with `schedule`.

## D-052 S11: speech transcription and remote MCP over OAuth
- **Context:** Spec §14.1 (spoken philosophy and requirements) and §13A.2 (remote MCP with the
  standard OAuth flow, each assistant its own agent user).
- **Decision:**
  - The UI records audio (MediaRecorder) and uploads it to `POST /api/transcribe`; a
    `transcribe` job (`kodehub/transcribe:dev`: faster-whisper with the `tiny.en` model baked in,
    ffmpeg for decoding any browser format) returns the text. The audio is deleted after
    transcription. No browser speech service is used, so Chrome and Tauri's WebKit behave the
    same; audio never leaves the cluster. A raw transcript becomes the philosophy with
    `raw_transcript` kept, and the kickoff chain's first architect step cleans it up.
  - PyAV is not used (PyAV 16 broke faster-whisper's call and 14.x has no wheel here); ffmpeg
    decodes to 16 kHz mono PCM handed to the model as an array.
  - Remote MCP: `POST /mcp` (JSON-RPC; batches; notifications get 202) reuses the stdio server's
    handler and calls the API with the **caller's own token**, so the MCP service adds no logic
    or security of its own. Unauthenticated calls get 401 with `WWW-Authenticate:
    Bearer resource_metadata=…`.
  - OAuth 2.1: RFC 9728 / 8414 discovery, RFC 7591 dynamic registration (public clients;
    redirect URIs https or loopback http), `/oauth/authorize` = a Kodehub sign-in + consent page
    (the human re-enters their password, which also defeats CSRF), PKCE S256 only, single-use
    codes (2 min), access tokens (1 h) that are ordinary PATs of an agent user named after the
    client and acting for the approving human, rotating refresh tokens (30 days, never accepted
    as bearer tokens). Codes and tokens are stored only as hashes. Revoking in Settings takes
    effect on the next call.
- **Consequence:** `make check` transcribes real speech (macOS `say`) in the cluster.

## D-051 S10: the UI — screens, in-node badges and overlays
- **Context:** Spec §8: keep the graph rendering; information inside nodes; overlays next to the
  element instead of side panels; new screens.
- **Decision:**
  - The Cytoscape map is untouched. An HTML layer (`NodeBadges`) follows Cytoscape's render,
    pan, zoom and layout events and draws small chips on each visible node: lifecycle dot,
    tests passed/total (rolled up; colour by state), business / technical requirement counts
    (own · with children), work in progress, candidate marker, build dot. Code-node chips sit
    just above the node so its label stays readable.
  - Clicking a chip opens a `Popover` beside it: tests (runs, history, *Test now*),
    requirements (own and inherited, grouped by the level they come from, with the philosophy as
    tiebreaker), lifecycle (explanation, versions, work), work in progress. Clicking a code
    node opens the former node panel in the same kind of floating card.
  - The left and right sidebars are gone. A top bar holds the project switcher and screens:
    Map, Requirements (philosophy editor, requirements list, where each attaches, push-down
    suggestions), Use cases (draft → checking → live, link expected-outcome tests), Work
    (approvals and external blockers first, the queue, spend, the agents' activity and
    changesets), Releases (the former drawer), Settings (layered values with their source,
    schedules, credentials with the subscription-token warning, external agents and tokens, Git
    bridge, backups), Projects (list and the create flow: name, sharing, philosophy typed or
    spoken, starting contexts, template).
  - The map stays mounted while other screens show (a remount lost the layout).
  - Templates: `master` (built-in contexts with best-practice requirements at the lowest level)
    or `project:<id>` (copy contexts, requirement groups, requirements and their edges — never
    code).
  - The map endpoint carries `test_counts`, `in_progress`, `lifecycle`, `requirements` and
    `candidates` per node; `/api/node-tests` backs the test overlay.
  - An architect item that fails its own retry limit now stops (blocked + a human notification)
    instead of retrying forever.
- **Consequence:** The splitter / resizable-panes e2e spec was retired with the panes; the doc 08
  demo spec runs on the new screens, and `v01.spec.ts` covers project creation, badges,
  overlays, settings and use cases.

## D-050 S9: Git import and export, database backups
- **Context:** Spec §13 and §3.4: a one-time Git import through an import container and an
  import agent, a Git export container on demand or on a schedule, and off-site backup of the
  database as well as storage.
- **Decision:**
  - `kodehub-worker git-import` (the build image: git, Rust, Python) clones shallowly and parses:
    Rust with `syn` (spans enabled, so signatures and bodies are sliced from the original source),
    Python with the standard `ast` module (run with `python3 -I`), every other language as one
    opaque module per file (`decomposed: false`). Units carry references (identifiers used).
  - The orchestrator stages the units in the project (`import_units`) and queues an `import`
    agent item; the agent answers with one `import_mapping` action (contexts, containers,
    components with unit-id prefixes). Applying it creates planned C4 nodes (the import was a
    human's request, so no approval round), assigns leftovers to "unmapped imported code", gives
    every component a generated requirement ("Preserve imported behaviour: <component>",
    satisfied by it), and opens an **import changeset** of new code versions that promotes
    without the test and review gates (there are no Kodehub tests yet) but with the orphan check.
    Opaque units stay staged on their component.
  - Re-importing a repository URL already imported in the project is refused (409): it would be a
    reverse sync, out of scope.
  - `kodehub-worker git-export` renders every language (tests included) and `KODEHUB.md` (the
    philosophy and the C4 tree, and a note that the repository is a mirror), fetches the branch to
    keep history, commits only when something changed, and pushes. Git credentials are layered
    (`git_token` credentials) and reach the container only as `GIT_TOKEN` in a per-job secret;
    they are spliced into https URLs and scrubbed from error messages.
  - Per-project graph backups: `export_project` dumps every collection of one project into
    `projects/<p>/backups/db-<ts>.json` in storage (so hybrid storage ships it off-site with the
    project's bundle); `restore_project` loads a dump into a new project. Schedules now carry an
    `action` (`test_run`, `backup`, `git_export`): the scheduler plans a backup every
    `db_backup_hours` (default 24) and a mirror export when `git_export` is configured.
- **Consequence:** Opaque (non-Rust/Python) code is visible as staged units but not yet code nodes.

## D-049 S8: agents as ephemeral tasks on the work queue
- **Context:** Spec §4, §10, §12, §14: one tiny agent base image, ephemeral stateless agents,
  per-type caps, escalation to an architect, external blockers to humans, credentials only for
  the duration of the work, metering and budgets, the kickoff chain, tests before code.
- **Decision:**
  - **Agent types** live in each project's `agent_types` collection (built-ins seeded: coding,
    test_author, review, planning, architect, import, design, sysadmin; custom types
    `custom:<name>` with stored instructions). Each has a prompt (`prompts/*.md`), a tool role
    (read-only graph tools) and an optional model.
  - **Dispatcher** (`AgentDispatcher` in `kodehub-server`, started by `serve()`): claims agent
    work items (caps and budget enforced by the claim), registers the intent, then:
    coding work goes through the existing changeset engine (plan → tests → code → blind review
    → formal tests → promote); every other role is **one** agent task answering
    `{change_log, actions}`, applied through the store by `actions.rs` (create_nodes, enqueue
    with `after` dependencies, propose_requirement_change, set_philosophy (architect only),
    write_tests, schedule, set_caps (sysadmin only), external_blocker, use_case_verdict,
    import_mapping).
  - Requirement edits now **enqueue** a high-priority coding item instead of calling the engine.
    Plans approve themselves unless `human_engagement = plans` (a new value that keeps the
    v0.05 human plan approval; the M5 demo and the UI e2e set it). An item waiting on a human
    plan approval is `waiting_human`; it settles when its changeset ends.
  - **Approvals**: new contexts (and containers under `human_engagement = containers`) and every
    requirement change become `approvals` a human decides (`POST /api/approvals/{k}/decide`,
    human session only); approved proposals are applied.
  - **External blockers** (no credential, a revoked key …) mark the item `blocked` (no attempt
    counted) and create a notification flagged `unrelated_to_code`; `POST /api/work-items/unblock`
    requeues after a human fixed it.
  - **Tests before code**: `write_tests` opens a `tests_first` changeset of new tests only, which
    promotes without passing them (they fail until the code exists) and without a code review;
    orphan checks still apply. Tests are excluded from lifecycle roll-up, so a component holding
    only tests stays `planned` (and is not scheduled).
  - **Kickoff chain** on project creation (setting `kickoff`, default on): architect
    `cleanup_philosophy` (only for a raw transcript) → architect `evaluate_requirements` →
    one planning item per context; planning agents enqueue the next levels themselves (per
    container, then per component a test_author item before a coding item).
  - **Use cases** going live wait in `checking` for an architect's `use_case_verdict` (setting
    `use_case_check`, default on).
  - **Each agent task** gets a short-lived, read-only internal Kodehub token for its graph tools
    (`KODEHUB_TOKEN` for `kodehub mcp`, bearer for the API backend's tool calls), and its usage
    is recorded per project and work item.
  - **Credentials and backends**: the project's `agent_backend` (when set) or the server config.
    `api` uses only a stored API key (or the legacy `KODEHUB_ANTHROPIC_API_KEY`); `claude_code`
    uses only the owner's stored subscription token, handed to that one `claude` process as
    `CLAUDE_CODE_OAUTH_TOKEN`, or the developer's CLI login on a laptop. Missing credentials are
    an external blocker, never a fallback to the other kind.
  - **Agent containers**: in the cluster (or with `KODEHUB_AGENT_CONTAINERS=always`) every task
    runs as `kodehub-worker agent` in `kodehub/agent:dev` through `ContainerBackend`. The model
    credential goes into a per-job Kubernetes Secret deleted with the job; the task input
    (holding the Kodehub token) is deleted from storage afterwards. The image is the core test
    layer + the `claude` CLI's standalone native binary (Node only in the builder stage) + the
    kodehub CLI; ~720 MB, almost all of it the `claude` binary.
- **Consequence:** The smoke test runs an agent task in its own Kubernetes Job (recorded
  backend, no credential). Live agents in the cluster need a stored credential.

## D-048 S7: build and test containers, shell tests, formal runs
- **Context:** Spec §5.3–5.7: build once (deterministic, no LLM), test many times from the
  artifact, tests are plain shell scripts, only formal runs count, baseline blame, failures
  become rework.
- **Decision:**
  - A **test bundle** is the unit a build container produces: the tests of one language, keyed by
    language + every (test, version, closure hash) + renderer + toolchain. Rust: the crate's
    test binary from `cargo test --no-run`, checked with `--list` so a missing test can never
    pass. Python: the rendered package with dependencies and pytest vendored. Every test gets
    `tests/<fn>.sh`; its exit status is the result (one test per process, so a test's output
    cannot forge a pass). A test whose version has `attributes.shell = true` is an authored
    shell script run next to the language artifact.
  - Bundles live in the storage service at `projects/<p>/artifacts/<key>/<lang>-test.tar`; an
    `artifacts` node records it with `built_from` edges to the test versions. An existing
    bundle is never rebuilt.
  - Containers never write the graph: the orchestrator puts the job input in storage, runs
    `kodehub-worker <build|test> --input … --output …`, and reads the output. Runtimes:
    `kubernetes` (a `batch/v1` Job through the Kubernetes API with the pod's service account;
    no kubectl) and `local` (the same entrypoint as a subprocess, used by `make dev` and
    `cargo test`). Storage falls back to `file://$KODEHUB_HOME/objects` off-cluster.
  - Test container types are images layered on one core image (`kodehub/test-core` → `-rust`,
    `-python`; `-browser` adds Chromium and is built on demand with
    `scripts/k8s.sh images-browser`). A bundle names the type it needs.
  - The orchestrator loop (in `kodehub-server`, stateless, `KODEHUB_WORKER=off` disables it)
    claims `test_run` items, ensures bundles, runs them, and records `formal: true` runs. A
    failing test whose previous formal result was not a failure is new: it gets one
    high-priority `fix_failure` coding item. Coverage, lifecycle and merge checks count only
    formal runs (`formal != false`); agents' pre-submission runs will be `formal: false`.
  - Merge checks compare failures with the stable graph's latest formal result for the same
    test: already failing there → `preexisting_failures`, not blamed and not blocking.
  - PyO3 extension tests stay on the in-process path (not bundled) in the pilot.
- **Consequence:** `make check`'s smoke test now drives the full chain in Kind: sign-up, project,
  seed, *Test now* → scheduler → orchestrator → build Job → test Jobs → formal results.

## D-047 S6: one claim-and-lease protocol, work queue, scheduler, intents
- **Context:** Spec §3.3, §4.4, §4.5, §5.7, §10, §11.3, §12.2.
- **Decision:**
  - The claim step is a single AQL `UPDATE … OPTIONS {ignoreRevs: false}` filtered on the
    document's `_rev` and claimability; a competing replica gets a revision conflict (1200) and
    skips. Leases expire (`lease_expires`); expired claims are claimable again. The same protocol
    claims work items, schedules and triggers.
  - Work items, schedules, triggers and usage are **global** collections with a `project` field,
    so one query serves every project and every replica. Intents and negotiations live in the
    project's own collections.
  - Caps: per project and agent type from `agent_caps`, plus an optional
    `agent_caps_hard_limit`; container work (`build`, `test_run`, `git_*`) is uncapped. A project
    at its `budget_usd` claims nothing new; running items finish.
  - Failure: the item is closed and a fresh high-priority item carries the full history. When
    `retry_count` reaches `retry_limit` (default 3) the follow-up is an architect item
    (`resolve_hard_failure`). Combined (absorbed) items follow the retry and count once.
  - Overlap = Jaccard over intent nodes; ≥ `overlap_absorb_threshold` absorbs into the older
    item, smaller overlap re-queues the newer item behind the older (`depends_on`), and a
    shared-end-state intent opens a negotiation; after `negotiation_rounds` per side without
    agreement an architect item decides.
  - `kodehub-scheduler` is its own crate and container (two replicas, 16 MiB request). Each tick
    it rebuilds the default cadence from `test_cadence` and node lifecycles (only ready-for-test
    or live nodes; the daily project run always, and it cannot be disabled), then fires due
    schedules and triggers as `test_run` work items. Offsets per node spread runs over the
    interval; `next_due` = actual run + interval. A merge records a `version_landed` trigger per
    promoted symbol; *Test now* records a `test_now` trigger.
- **Consequence:** `test_run` items queue up until S7's orchestrator worker runs them in test
  containers.

## D-046 S5: Kind, one server-side image, the storage service
- **Context:** Spec §3: everything on Kubernetes (Kind on a laptop), including the test
  framework; a storage service with local / cloud / hybrid modes and per-project backups.
- **Decision:**
  - Kind cluster `kodehub` (`deploy/kind/cluster.yaml`), host ports 18529 (ArangoDB), 17878
    (server + UI), 19000 (storage) — 8529/7878 are often taken on a developer machine. The
    developer's current kubectl context is restored after cluster creation.
  - Images are built locally and imported into the node with `ctr images import` (`kind load`
    fails on single-platform pulls of multi-arch images). Pilot: **one** server-side image
    `kodehub/kodehub:dev` holds every binary (server, scheduler, storage, worker, CLI) plus the
    Rust and Python toolchains; the agent image (S8) and the test images (S7) are separate.
  - Secrets (ArangoDB password, `KODEHUB_SECRET_KEY`, storage token) are generated once into
    `.kode/k8s-secrets.env` (git-ignored) and applied as the `kodehub-secrets` Secret.
  - `make check` now runs integration tests against ArangoDB **in Kind** and ends with
    `k8s-check` (image build, deploy, smoke: health, a storage round trip, UI served, API
    requires a token, scheduler ready). `make dev` keeps a host server against the Kind DB for a
    fast loop; `make up` runs everything in the cluster.
  - The MinIO images are not pullable here (and MinIO is dropped for good: D-054), so
    `kodehub-storage` serves S3 path-style objects itself (PUT/GET/HEAD/DELETE, ListObjectsV2 XML) with a bearer token instead of SigV4.
    `cloud` and `hybrid` use an upstream that is real S3 (SigV4 presigned requests via
    `rusty-s3`) or another `kodehub-storage` (bearer). Backups: per project (objects under
    `projects/<p>/`), first a full tar bundle, then incremental bundles with deletions;
    restore applies from the last full bundle and touches only that project.
  - `/health` is exempt from the Host check (kubelet probes by pod IP); in-cluster service names
    are allowed through `KODEHUB_ALLOWED_HOSTS`.
- **Consequence:** `docker-compose.yml` is obsolete but still in the tree (a tool safety check
  blocked its removal; delete it by hand). The ArangoDB database's own off-site backup is S9.

## D-045 S4: releases select versions and move through environments
- **Context:** Spec §16 (as amended in D-042): releases support versions at every level, select
  them by rule, are open in DEV and immutable once cut, move one environment at a time, can be
  cloned downward, and get patch releases for bugs found after DEV.
- **Decision:**
  - `supports` edges (version → release, `{node}`; unique per release and node) replace
    `included_in`. The release document still keeps a graph + trace snapshot so gates, runs and
    bisect are reproducible; `manifest_hash` identifies the content.
  - Selection rule (stored on the release): `stable` (default) | `newest` | `as_of` | `explicit`,
    with `filter` (`tags_any`, `tags_all`, `attributes` matched on the node, then the version,
    `levels`, `nodes`) and `pins`. Filtering code keeps its build closure
    (`include_dependencies`, default true). Edges of a selected version that differs from the
    working graph are re-inferred from its own code.
  - Release keys: `r<N>` (per project). Patch releases: `<source>.<n>` (`r456.1`).
  - States: `open` (in the lowest environment; reselect / swap / changesets naming it) → `cut`
    when it first enters a higher environment → `retired` when replaced. A clone into a higher
    environment is `staged` until it passes that environment's gate.
  - Environments come from the project's `environments` setting (default dev, test, qa,
    preprod, prod; preprod and prod `max_releases: 1`, prod needs a human). `in_environment`
    edges (release → environment, `validFrom`/`validTo`) replace `currently_running`,
    `previously_ran` and `deployed_to`. Sparse unique indexes on `current_release` and `slot`
    enforce hard rule 5 in the database; a full environment retires its longest-standing
    occupant on entry.
  - Gates by environment: test = build; qa = all tests, trace report, live use cases covered;
    preprod = smoke run; prod = smoke run + one-time human approval (only humans get one).
    Promotion is ordered; patch releases and rollback run the gate of the environment they enter.
  - Patch approvals are bound to the release being patched (the patch does not exist yet).
  - Rollback re-enters the most recently retired release through the gate and marks both sides
    so a second rollback walks further back instead of bouncing.
- **Consequence:** The v0.05 `deploy`/`rollback` store calls are gone; the environment agent owns
  gating. The UI derives the pipeline from the environments list.

## D-044 S3: SCD versions at every level, philosophy root, lifecycle
- **Context:** Spec §5.2 wants node → version edges with `validFrom`/`validTo` at every C4 level,
  candidates that never disturb the live version, plus requirement kinds, inheritance, a
  philosophy node, use cases and lifecycle states.
- **Decision:**
  - One edge collection, `has_version` (node → version), replaces `current_version` and
    `previous_version`. Fields: `seq` (per-node version number), `state` (candidate | stable |
    retired | discarded), `validFrom`, `validTo`, `changeset`. Invariant 1 is enforced by the
    database: `stable_of` is set only on the stable edge and carries a **sparse unique index**.
    Promotion closes the old edge and opens the new one with the same timestamp, in one
    transaction; `check_invariants` also verifies that intervals never overlap.
  - Code versions stay content-addressed in `versions`; context/container/component definitions
    (title, description, technology, tags, attributes, …) are hashed into immutable
    `c4_versions`. Every generic write of a C4 node syncs its version; a no-op write makes none.
  - Candidates: proposing a version for an existing symbol adds a candidate edge (no
    `validFrom`); withdraw/reject marks it `discarded`; merge promotes it. New symbols still wait
    for merge (D-023).
  - Changeset state names are kept (draft, planned, approved, building, reviewing, testing,
    ready, merged, rejected, escalated) and mapped onto spec §5.8 (open, submitted, …, promoted)
    rather than renamed through the engine, UI and recordings. The review gate honours the
    `blind_review` setting; `MergeChecks.review_required` records it.
  - `philosophy/philosophy` is the single philosophy node and the **root of the C4 graph**
    (`contains` → contexts); project-level requirements and `traces_to` point at it. It keeps its
    revision history. Missions are retired: `/api/missions` and agent context read the
    philosophy. The seed moved from `missions.yaml` to `philosophy.yaml`.
  - Requirements carry `kind` (default `technical`; any lower-case word, so the list can grow).
    `requirements_for(node)` walks `contains`/`member_of` up to the philosophy and merges own and
    inherited requirements (groups expanded), nearest first. Per-node counts report own and
    own-plus-children by kind; the map carries them and the lifecycle on every node.
  - Lifecycle is derived: code is planned (no stable version), in_build (candidate, or an explicit
    rework flag), ready_for_test (stable with tests), live (stable and its tests pass). Stable code
    without tests is in_build: spec §14.4 requires tests before "ready for test". Parents roll up
    (all planned → planned; any not yet built → in_build; else the least advanced state).
  - Use cases (`use_cases`, `relates_to` → requirements, `expected_by` → tests) start in draft;
    going live needs at least one expected-outcome test. Containerized agents cannot change the
    state.
- **Consequence:** Release manifests still use the v0.05 edges until S4. Re-seeding over a changed
  graph works (requirement `kind` is editable).

## D-043 S2: tenancy, identity and the auth layer
- **Context:** v0.05 had one server-wide "active project" and a per-launch UI secret. v0.1 needs
  users, orgs, sharing and per-call permissions (spec §6, §11, §13A).
- **Decision:**
  - Per-project collection sets are kept (they already make "every node belongs to one project"
    structural). The project is chosen **per request** (`x-kodehub-project` header or `?project=`,
    else the caller's default) and applied through a tokio task-local that the Arango handle reads
    before its shared project. `spawn_scoped` carries it into background tasks; WebSocket events
    are tagged with their project and delivered only to subscribers of that project.
  - Identity, settings, credentials and audit are global collections (`kodehub_*`). Ownership and
    permissions are edges: `kodehub_member_of`, `kodehub_access`, `kodehub_acts_for`. Org roles map
    to project permissions: admin → admin, member → write.
  - Passwords: argon2. Sessions (`khs_`), PATs (`khp_`) and internal agent tokens (`khi_`) are
    random 256-bit tokens stored only as BLAKE3 hashes. PATs are issued only to **agent users**
    (spec §13A.1: an external assistant never acts as the human); humans use sessions.
  - Human-only actions keep their v0.05 handler checks: the auth layer strips any client
    `x-kodehub-ui` header and sets it only for a human session. The UI secret file, meta tag and
    Tauri command are gone.
  - The first registered human is the system admin and inherits ownerless projects (the project a
    fresh database starts with). Registration is open by default (`open_registration`, app scope).
  - Credentials: ChaCha20-Poly1305 with `KODEHUB_SECRET_KEY` or `$KODEHUB_HOME/secret.key`. The
    `claude_code` backend may use only a subscription token of the owner of a user-owned project;
    the `api` backend only API keys. Format checks refuse an API key stored as a subscription
    token and vice versa.
  - Every non-GET API call is audited (method + path, actor, actor class, on-behalf-of, project,
    status). Request bodies are not recorded; detail values are scrubbed of secrets.
- **Consequence:** All HTTP tests authenticate: `req()` is an external agent with a PAT, `ui()` is
  a human session. The CLI/MCP read `KODEHUB_TOKEN` / `KODEHUB_PROJECT`. Fixed on the way: list
  filters no longer treat `?project=`/`?token=` as field filters.

## D-042 Releases select versions; patch releases; clone downward only
- **Context:** The author wants several releases per environment, fixes for bugs found after DEV
  without restarting from DEV, cloning, and releases that pick code by rule. Editing a release
  after it is cut would break hard rule 4.
- **Decision:**
  - There is no separate "live line" that changes land on. Every change is a new numbered version
    node. Version state on its node is candidate / **stable** / retired (renamed from "live" so it
    is not confused with environments or the node lifecycle "live"). Release membership is only the
    release's `supports` edges.
  - A release picks versions by a recorded selection rule: newest, stable, as of a timestamp (read
    from the SCD intervals), or explicit, with per-node pins. Open while in DEV, cut (immutable)
    when first promoted out of DEV.
  - Clone into the same or a lower environment only (DEV < TEST < QA < PRE-PROD < PROD).
  - A bug found after DEV: a normal changeset makes and tests the fix; the orchestrator makes a
    patch release (`r456` → `r456.1`, cloned at the same environment, with one `supports` edge
    swapped) and runs only that environment's gate. The original is retired and unchanged. This is
    also the PROD hotfix path.
  - `max_releases` per environment: unlimited for DEV/TEST/QA, 1 for PRE-PROD/PROD.
- **Consequence:** Hard rules 1, 4 and 5 reworded. Changesets name the open releases they join.
  Spec 5.2, 5.8, 14.4 and 16 updated.

## D-041 v0.1 spec adopted; review answers folded into it
- **Context:** The v0.1 layered spec replaces the v0.05 pilot rules in several places (multi-user
  auth, Kubernetes, stored credentials, per-node versions). A review raised conflicts and gaps;
  the author answered them on 2026-11-23.
- **Decision:** The v0.1 spec governs; `CLAUDE.md` was rewritten to match and docs 00–08 carry a
  "superseded where it conflicts" banner. Folded into the spec:
  - Versions at every C4 level use type 2 SCD edges (`validFrom`/`validTo`); artifacts are separate
    nodes keyed by `closure_hash` (spec 5.2).
  - Changesets group candidates and promote all-or-nothing (5.8). Blind review stays as a review
    agent behind the `blind_review` project setting, on by default (5.6).
  - Test container types are per-project graph nodes built as layers on one core image (5.4.1).
  - Git import = deterministic parse container + import agent that proposes the C4 mapping (13.1).
  - Releases are immutable sets of `supports` edges to versions; a release is in one environment
    at a time; no release branches (16).
  - Org projects fall through to app defaults, not contributing users; per-actor settings come
    from the acting user (11.2). Subscription tokens: user level on user-owned projects only.
  - Overlap = Jaccard, absorb ≥ 0.6, 3 negotiation rounds. Daily full run is outside the test
    budget. Speech: audio upload + local Whisper container. Auth: local accounts + sessions + PATs
    first, MCP OAuth last.
  - The architect agent only makes higher-level decisions; the test author agent reviews test
    quality.
  - No v0.05 data migration; the seed project is re-created.
- **Consequence:** `make check` will require a Kind cluster from rollout step 3. Docs 01–08 stay as
  background until the audit (`docs/09-v0.1-audit-and-plan.md`) rewrites what is still needed.

## D-040 Project renamed from "Lattice" to "Kodehub"
- **Context:** The project and its root folder were renamed.
- **Decision:** Every identifier, crate (`kodehub-*`), env var (`KODEHUB_*`), MCP server name,
  Docker resource and doc now says kodehub. The data dir is `.kode` (it was `.lattice`). The
  render domain strings changed, so `GENERATOR` went to `kodehub-render/4` with a new golden. The
  closure-hash domain tag is now `kodehub-closure-v1`.
- **Consequence:** Content and closure hashes from before the rename do not match new ones. The
  old ArangoDB volume was removed; reseed with `make seed`.

## D-039 Hardening from the final critical review (`docs/reviews/review-final.md`)
The UI was re-scored 7.5/10. M5 and M8 were "partially" accepted over trust-boundary gaps. Changes:
- **#8 Human-only actions need a per-launch UI secret, not an Origin header.** The server
  generates a random secret at start and writes it to `$KODEHUB_HOME/ui-token` (0600, and denied to
  sandboxed generated code). It reaches the UI as a `<meta>` tag injected into the served
  `index.html`, through a Vite dev plugin, or through a Tauri command. The UI sends it as
  `x-kodehub-ui` (or `?ui=` for the terminal WebSocket). Every human-only route requires it:
  attested reviews, plan approval, transitions, escalation resolve, prod approvals (now UUIDs),
  chat Apply, requirement create/edit/edge cases/examples, manual edit, rollback, settings and the
  terminal. MCP has no requirement-editing tools anymore; agents propose through the
  orchestrator chat and a human applies the proposal. Tests assert that a forged Origin without
  the secret gets 403.
  - **Residual risk, accepted for the pilot ("single user, local"):** a process running as the
    same OS user (for example a shell in the embedded terminal) can still read the token file or
    scrape the served page. The secret stops agents that work through MCP/HTTP. It does not stop
    a hostile local user, which is out of the pilot's threat model.
- **#9 No code or trace edits outside changesets.** The HTTP edge API refuses `calls`,
  `depends_on`, `member_of`, `tested_by`, `binds_to`, `verifies` and `satisfies` (use
  `propose_edge`). A symbol `visibility` patch refreshes closure hashes under the write lock. Seed
  import takes the write lock.
- **#7 Requirement-centric coverage.** Requirements carry `covered_revision`. Any merged
  changeset that lists a requirement whose `revision > covered_revision` must include a verifying
  test, whatever opened it (manual edits included). The merge then raises `covered_revision` to
  the revision it addressed. `at_risk = revision > covered_revision` is derived, so overlapping
  changesets can no longer leave it stuck amber. Seeded requirements arrive covered, and new ones
  start at 0. (M4's HTTP scenario now proves the manual-edit false green is blocked.)
- **#1, #2, #5 PyO3.** Every extension builds in its own target dir
  (`cargo-target/ext/<closure16>`), so the shared-path overwrite class is gone. Only deterministic
  compile errors are cached. Python artifacts that embed an extension key on both toolchains.
- **#6** Namespace re-exports are part of the library build cache key.
- **#3** `binds_to` targets must be runnable functions (clear render error). The shim uses the
  pinned/bound version. A Python symbol shadowing a bound name is refused.
- **#10** The `→ qa` gate also refuses requirements that are at risk or unverified in the release.
  `cut_release` takes the write lock (graph and trace snapshot are consistent).
- **#11** Rework rounds that *modify* an existing symbol outside the plan go back for
  re-approval. New helpers stay allowed but flagged.
- **#12** The coder's test ban applies after name resolution. `propose_version` refuses a kind
  mismatch with an existing symbol.
- **#13** A rolled-away-from release is skipped only until it is deployed again.
- **#14** The generator golden test now covers the PyO3 extension, the shim and namespaces
  (`kodehub-render/3`).
- **#15** The recording has a third cycle (save-as-example → tester writes the test → merge), so
  the e2e demo ends **green**.
- **New tests:** `m5_guardrails.rs` (test-rewrite refusal via name lookup, out-of-plan
  re-approval, `covered_revision`), forged-origin and edge-API refusals in M4, diff `reasons` in M7,
  M8 extension/cache-hit assertions.
- **UI:**
  - `overflow: clip` on the shell (no sideways scroll).
  - Toasts over the map's bottom-left, clear of the sidebar actions.
  - The requirement editor keeps the map visible and lights the edited requirement's path, with
    multi-line input/expected fields.
  - A "⇣ last result" paste button on string fields (step 8 is now hash → one click → run).
  - Longer timeline labels, and the toolbar above banners.
- **Not done:** an e2e for escalation and chat Apply (the recorded backend has no chat cycle).
  Laptop-size screenshots should be regenerated.

---

## D-038 Namespaces are applied to library builds
- **Decision:** `namespaces` + `exposes {public_name}` edges (the projection layer) are loaded for
  every library build, including release gates. In Rust they render as
  `pub mod <name> { pub use super::<symbol> as <public_name>; }`, and in Python as
  `kodehub_gen/<name>.py` with `from . import <symbol> as <public_name>`. The seed ships an
  `auth_sdk` namespace (`check_login`, `hash_new_password`, `sign_in`), tested in M2.
- **Consequence:** A public SDK surface can be renamed without touching code symbols. Run-now and
  test builds don't include namespaces because they aren't needed there.

---

## D-037 UI changes from the M6 review (UI scored 6.5/10)
- **Map legibility:** the layout is aspect-aware. Each container lays its components out across
  or down, whichever better fits the map pane, so the doc 08 map fills the pane with readable
  labels. Cytoscape's `min-zoomed-font-size` hides unreadable text.
- **Proposals:** *modified* symbols get a dashed violet border and a `Δ` prefix, and new symbols
  are dashed ghosts. "Untested" has its own dotted style and legend entry, distinct from "at
  risk". The planted duplicate fixture is hidden with the tests toggle.
- **Node panel:** a docked column, not an overlay, so it never hides the node you clicked. The
  map resizes and re-centres the selection.
- **Run now:** "Fill from a requirement example", remembered arguments per symbol, and a Copy
  button on results. Arguments are initialised once per symbol, so a late load can never clobber
  typed input. That StrictMode race is what made the e2e's first hash run send an empty password.
- **Time slider:** stops are labelled. The seed stop marks the *end* of the import. History mode
  shows structure with neutral colours plus "changed since then", and no ghosts.
- **Agents:** each agent shows a to-do list for the active changeset. Cards show confidence flags
  on their face (review verdict, blocking findings open or resolved, tests, decisions, out of
  plan). Escalated changesets have **Send back to coder** and **Accept & re-test** actions, and
  the human's call is recorded as a Decision. Chat proposals need **Apply** or **Discard**. The
  recorded backend shows a "demo replay" badge.
- **Toasts:** bottom-right, at most three, deduplicated, about 4.5 s.
- **e2e step 8** now proves the locked path honestly. It hashes a real password in the app,
  shows the unlocked user authenticates, then that locking the same user returns
  `invalid_credentials` from the cache.

## D-036 Hardening from the M5–M7 critical review (`docs/reviews/review-m6.md`)
All 22 findings were accepted. Implemented:
- **#1 Green means covered.** A changeset records the requirement revisions it `addresses` (set
  when the plan is attached). Merge clears `at_risk` only if the revision still matches and no
  other open changeset works on the requirement. Requirement-edit changesets must include a
  proposed test that `verifies` each requirement (`requirements_covered` merge check).
- **#2** The generic transition route only allows approved, building, reviewing, rejected and
  escalated. `merged` happens only inside `merge_changeset`. Human-driven flows use
  `/changesets/{k}/test` (which advances to `ready` when the tests pass and the review counts)
  and `POST /api/manual-edit`.
- **#3, #12** A process-wide write lock serialises merges, deploys and rollbacks. Merge re-reads
  the changeset inside the transaction (a concurrent reject wins) and writes history from that
  copy.
- **#4 Attested reviews.** Each review stores a server-set `source`: `engine_reviewer` or
  `human` (only from an allowed browser Origin) count, `api` (MCP/CLI) is advisory. Every blocking
  finding from *any* round must end resolved. `submit_review` is documented as advisory.
- **#5** The coder may not change test symbols, and such changes are refused and logged. The
  reviewer sees `MODIFIED TEST` old/new diffs and *every affected test*, not only the
  requirement's own.
- **#6** Releases snapshot their trace edges (satisfies, verifies, contains, includes, requirement
  revisions). The `→ qa` gate evaluates failing requirements and orphans on the release itself
  (`release_trace_report`).
- **#7** The prod smoke run re-executes every test (`force`). Human sign-off is a one-time,
  release-bound approval id issued only to the UI. `approved_by` strings are ignored and removed
  from the MCP schema.
- **#8** Rollback walks back. A release that was rolled away from is never chosen again.
- **#9** Escalated changesets can be resolved by a human. If a `ready` changeset finds its tests
  stale at merge time, the engine goes back to `testing`.
- **#10** Pinned versions on touched symbols' edges survive overlay and merge.
- **#11** A merge fails if a "new" symbol was created by another changeset in the meantime.
- **#13** Round-0 coder changes outside the approved plan send the changeset back to `planned` for
  re-approval, flagged `out_of_plan`.
- **#14** The e2e step 8 was fixed (see D-037).
- **#15** An exhausted recording fails loudly. Re-selecting the recorded backend resets it.
- **#16** The origin allowlist is exact: the Tauri origins, the Vite/e2e ports, the server's own
  origin and `KODEHUB_UI_ORIGINS`. Requests whose `Host` isn't loopback are refused (DNS
  rebinding), and the terminal WebSocket requires an allowed browser Origin.
- **#17** Release diffs also report renames, visibility changes and dependency changes, each
  with a `reasons` list.
- **#18** Agent prompts go to `claude -p` on stdin, never argv (verified live).
- **#19** The orchestrator's chat actions are proposals. A human must click Apply, attributed
  "human (proposed by orchestrator)".
- **#20** Still open: the API-backend live demo needs a Console key (D-030).
- **Found while fixing #14 — a cache-key bug of my own:** a renderer change did not bump
  `GENERATOR`, so artifacts built under the old renderer were reused. Among them was a binary
  produced when the shared `kodehub_run` path could be overwritten across processes. The
  version is now `kodehub-render/2`, and a golden test (`renderer_changes_bump_the_generator_version`)
  fails whenever rendered output changes without a version bump.
- **Live re-run** after these changes (real Claude Code agents, `DEV3_TOKEN`): plan, 5 tests from
  the requirement, the blind reviewer found the timing leak in *both* the Rust and Python paths,
  one rework, 2 Decisions recorded, 13/13 affected tests pass, merged. About 2 minutes.

---

## D-035 Near-duplicate detection without embeddings
- **Context:** Doc 02 suggests embedding version bodies and flagging similar pairs (milestone 5+).
- **Decision:** `GET /api/duplicates?near=0.6` adds near duplicates: symbol pairs of the same
  language and kind whose current signature + body have Jaccard similarity ≥ the threshold over
  token 3-grams (comments and strings stripped). It is deterministic, offline and free, and
  easy to swap for embeddings later behind the same endpoint. Exact duplicates (same content hash)
  are reported separately.
- **Consequence:** The orchestrator and the UI can show merge candidates. The merge guardrail
  (split when option branches share less than half their logic) is left to a later phase.

---

## D-034 M8: PyO3 binding through a generated extension (no maturin)
- **Decision:** A Python symbol with `binds_to` edges to Rust symbols gets a generated Rust crate
  (`python-ext` target): the bound Rust closure, plus a `#[pyfunction]` per bound function, in a
  `cdylib` named `kodehub_ext` (PyO3 0.30, `abi3-py311`, macOS `-undefined dynamic_lookup`). The
  wrapper takes and returns **JSON** (`serde`), so any run-now-compatible Rust type crosses the
  boundary without hand-written conversions. The generated Python package exposes each bound
  function under its Rust name via a shim that calls the extension. The runner builds it with
  cargo (fetch, then a sandboxed offline build, `PYO3_PYTHON` = the venv) and drops
  `kodehub_ext.so` into the package. `maturin` is unnecessary for an in-place extension.
- **Consequence:** `binds_to` is a build dependency, so a Python wrapper's closure hash includes
  the Rust code. A Rust signature change therefore makes the wrapper's tests stale (at risk), and
  impact analysis follows the binding (tested in `m8_pyo3_binding`).

## D-033 UI design choices
- **Deterministic architecture layout:** force-directed layout (fcose) wasted space inside nested
  compounds and made labels unreadable. The map uses a deterministic C4 layout
  (`mapModel.computeLayout`, unit-tested): components side by side with callers first, and inside
  each component one band per language with layered columns by dependency depth (tests and
  callers left, types right). Proposed (ghost) nodes get their own trailing column.
- **Semantic zoom:** depth follows zoom *relative to the fitted zoom*. At fit you see code, and
  zooming out collapses to components, then containers, then contexts. Double-click expands one
  compound. Programmatic fits never change the depth.
- **Tests:** test symbols are hidden on the map by default to keep it legible (one-click toggle).
  They are always listed in the node panel and the requirement editor. Ghost nodes are always
  shown.
- **Manual edits:** a text-view edit opens a changeset, proposes the version, moves it straight to
  `reviewing` and resumes the engine. It gets the same blind review and tests as agent work.
- **Look:** a dark "mission control" theme with tokens for the health colours (green, amber, red,
  grey) and violet for proposals.

## D-031 Symbol health counts the tests that reach the symbol
- **Context:** C4 health is "all tests beneath pass". Applied to symbols, that left types and
  helpers (`User`, `AuthResult`) amber "untested" even though every R1 test exercises them.
- **Decision:** A symbol's health set is `tested_by` tests beneath it **plus every test whose
  closure reaches it** (inbound calls, depends_on, member_of and binds_to). C4 nodes keep "tests
  beneath".

---

## D-030 Live acceptance runs (M4, M5)
- **Claude Code backend:** `m4_claude_mcp` (Claude Code lists requirements and runs coverage
  over MCP) and `m5_live_claude_code` (the full doc 08 demo with real orchestrator, tester,
  coder and blind reviewer agents) both pass using only a long-lived Claude Code token chosen by
  env var name, with `ANTHROPIC_API_KEY` unset. The 2026-11-05 run on `claude-opus-5-5`: the
  reviewer requested changes, the coder reworked once, every affected test passed, the merge
  happened and coverage went green, in about 2 minutes. Run with `make live-test`.
- **API backend:** no `KODEHUB_ANTHROPIC_API_KEY` was available on the build machine. The backend
  is covered by a mock Messages API test (headers, `anthropic-version: 2026-10-21`, tool loop,
  structured output, narrow tool set, refusal of `sk-ant-oat` tokens). The same live demo runs
  on it with `KODEHUB_LIVE_DEMO=1 KODEHUB_LIVE_BACKEND=api`.
- **Consequence:** the "demo passes on the API backend" criterion is implemented but not executed
  live. That needs a Console key.

## D-029 M7's backend was built before M6's UI
- **Context:** M6's acceptance ("perform the doc 08 demo entirely in the app") includes step 9,
  cut a release and promote it to `test`, which needs M7.
- **Decision:** I built the release / environment backend and its acceptance tests (`m7_releases`)
  before the UI, then built the UI on top of both. The order of milestones is unchanged in every
  other respect.

## D-028 Environment agents are deterministic gate checkers
- **Decision:** `EnvironmentAgent` checks these gates in code and records every check on the
  `deployed_to` edge:
  - `→ test`: the release builds for Rust and Python.
  - `→ qa`: every test in the release passes, no requirement fails and no release symbol is an
    orphan.
  - `→ prod`: the QA smoke run of the release tests passes and `approved_by: human` is given.
  Promotion must follow dev → test → qa → prod. A release enters dev when it is cut. Each
  simulated environment gets `$KODEHUB_HOME/envs/<env>/config.toml`, and run now in `test`, `qa`
  or `prod` executes the release's own code graph (stored in the immutable release document). Bisect
  binary-searches releases by cut time, running tests on each release graph (cached by closure
  hash).
- **Consequence:** Gates are reproducible and free. An LLM environment agent could summarise gate
  reports later.

## D-027 Hardening from the M0–M4 critical review (`docs/reviews/review-m4.md`)
The headless review agent (claude-opus-5-5, `DEV2_TOKEN`) raised 2 critical, 6 high and 12 medium
findings. Accepted and implemented:
- **Secrets never reach generated code (critical).** Every child process (builds, tests, run now,
  pip) starts with `env_clear()` plus an allowlist (`exec::ENV_ALLOWLIST`), tested. The server no
  longer holds tokens: `make dev` passes only `KODEHUB_ENV_FILE` (a path). `claude-as.sh` sources
  the file in its own process, and `claude-as.sh --list-names` feeds the selector with names
  only.
- **Sandboxing (critical).** Builds and tests now also run under `sandbox-exec`: no network, and
  no reads of `~/.ssh`, `~/.claude*`, `~/.aws`, `~/.config/anthropic`, `~/.netrc` or the env
  file's directory (tested). Dependencies are fetched first (`cargo fetch`, which runs no
  third-party code), then compiled `--offline` inside the sandbox.
- **Browser origins (critical).** Permissive CORS is replaced by an origin allowlist (localhost,
  127.0.0.1, Tauri). Middleware rejects any request, WebSocket upgrades included, whose `Origin`
  is not allowed. Requests without an Origin (CLI, MCP, agents) still work.
- **Keys and collections validated before reaching REST URLs (high).** Collections must be
  `[a-z0-9_]`, keys use ArangoDB's character set minus `/`, `%`, `?` and `#`, and `..` is
  refused. The generic edge API only accepts real, non-protected edge collections.
- **Test results can't be forged by test output (high).**
  - Rust: only result lines before the failure section count, every name at most once, and the
    totals must match libtest's summary.
  - Python: results come from pytest's JUnit XML.
- **Closures include every referenced symbol (high).** Seed import unions body-inferred
  references into the declared edges. Inference ignores `.method(` calls on foreign types.
- **Merge integrity (high).** Proposals record `base_version`. Merge fails if the symbol moved
  since, and explicit code edges between untouched symbols are applied. Reviews carry a
  fingerprint of the proposals they saw, so `review_ok` requires the last review's fingerprint to
  equal the current one (invariant 6).
- **Medium items:**
  - Visibility is part of the closure hash.
  - The cache path includes a renderer + toolchain tag (`rustc -V` / `python --version`).
  - Only deterministic compile failures are cached.
  - Each closure gets its own harness binary name (`lr_<closure16>`).
  - Crate specs are restricted to registry name/version/features, and pip specs to plain
    requirement specifiers.
  - A changeset-scoped MCP session forces its changeset.
  - `/` is percent-encoded in tool paths.
  - Pin conflicts no longer block every write.
  - ArangoDB binds to 127.0.0.1 only.
  - The test timeout is 300 s.
  - An invalid config file logs a warning.
  - The token-name pattern is no longer editable over the API.
  - Python run now converts dicts to class instances for class-annotated parameters.
  - Integration tests build the binaries first.
- **Not done (pilot):**
  - Exact pinning / lockfiles for third-party crates and packages. Caret requirements remain, so a
    new upstream release can change an artifact without changing its key.
  - Per-test isolated renders.
  - Transactional read-modify-write for changeset documents. The engine is the only writer per
    changeset and is serialised by its running-set guard.
  - Deleting edges removed from seed YAML.
  - Distinguishing duplicate methods across classes.


## D-025 Agents return structured JSON; the workflow engine applies it (M5)
- **Context:** Doc 04 says agents act through the graph API (MCP tools). Letting agents call write
  tools freely makes the changeset state machine hard to control and makes recorded mode replay
  tool side effects.
- **Decision:** Agents get **read** tools over MCP (get_symbol, traverse, coverage, impact, …) and
  finish with one JSON object (plan / proposals / findings). The workflow engine applies that
  result through the same graph API (`propose_version`, `submit_review`, …).
- **Consequence:** Every write is still a graph API call and traceable. The recorded backend
  replays only the final JSON. Blind review is easy to enforce because the engine builds every
  prompt.

## D-024 Merge orphan check runs inside the merge transaction
- **Context:** "No orphans introduced" depends on the graph *after* the merge.
- **Decision:** `merge_changeset` applies everything in one ArangoDB stream transaction, runs the
  orphans AQL inside it, and aborts if new orphans appear. `GET /changesets/{k}/checks` runs the
  same code with `dry_run` (always aborts).
- **Consequence:** There is one implementation of the orphan query (AQL) and no in-memory copy
  that could drift from it.

## D-023 Proposed versions are real version nodes; new symbols wait until merge
- **Context:** Invariant 1 says every symbol has exactly one `current_version`. A symbol proposed in
  a changeset has none yet.
- **Decision:** Proposed versions are inserted immediately (they are immutable and
  content-addressed, so this is harmless) and linked by `proposes`. *New* symbols live only in the
  changeset document until merge. The calls and depends_on edges of proposed code are inferred
  from the body (`kodehub_core::infer`), so edges can't drift from code.
- **Consequence:** An overlay graph (current graph + proposals) is built in memory for tests and
  ghost nodes. The invariant holds at all times.

## D-022 Node.js is a build-time tool only
- **Context:** The user asked "are you using Node? I thought Rust?".
- **Decision:** Server, CLI, store, renderer, runner and agents are Rust. The spec's desktop stack
  (Tauri v2 + React/TS + Vite, Cytoscape.js, xterm.js) needs Node to bundle the UI and to run
  Playwright. At runtime there is only the Tauri (Rust) shell plus static files.
- **Consequence:** `brew install node` was needed on the dev machine. A pure-Rust UI (Leptos) was
  considered and rejected: it leaves the spec and still needs the JS graph and terminal libraries.

## D-021 Headless-agent token selector (exception to "never forward credentials")
- **Context:** The developer keeps several long-lived Claude Code tokens in env vars
  (`DEV0_TOKEN` … `DEV9_TOKEN`), sourced from a file outside the repo. They want to choose which
  one starts new agent work.
- **Decision:** Kodehub stores and returns only the **name** of the variable
  (`agents.token_env`, validated against `agents.token_env_pattern`, default
  `^DEV[0-9]+_TOKEN$`). Agents start through `scripts/claude-as.sh <NAME> …`, the only code that
  dereferences the value. It exports `CLAUDE_CODE_OAUTH_TOKEN` for that one child process and
  `unset`s `ANTHROPIC_API_KEY`. The server lists only the names of matching variables that are
  set. `ANTHROPIC_API_KEY` is rejected as a token name. Set `KODEHUB_ENV_FILE` in a git-ignored
  `local.mk` so `make dev` sources the file in the shell before starting the server.
- **Consequence:** No token value is ever written to disk, logged or sent to the Messages API. The
  UI selector sits in the status bar.

## D-020 Claude Code CLI flags (verified against `claude` 2.1.318)
- **Decision:** The headless agent invocation is
  `claude -p <task> --output-format stream-json --verbose --mcp-config <json> --strict-mcp-config
  --tools "" --allowedTools mcp__kodehub__<tool>… --permission-mode dontAsk --setting-sources ""
  --no-session-persistence --append-system-prompt <role prompt> --model <model>`.
  `--tools ""` disables every built-in tool (no file system or shell). `--strict-mcp-config` and
  `--setting-sources ""` keep the user's own MCP servers, hooks and settings out of agent
  sessions.
- **Not used:** `--bare` forces `ANTHROPIC_API_KEY`/apiKeyHelper auth and never reads OAuth, which
  would break subscription use. The CLI has no `--max-turns` flag, so the engine enforces a
  wall-clock timeout instead.
- **Consequence:** The live M4 test (`m4_claude_mcp.rs`) proves Claude Code lists requirements and
  runs coverage over MCP on a subscription token.

## D-019 MCP server is hand-written, stdio, in `kodehub-cli`
- **Decision:** `kodehub mcp [--read-only] [--tools a,b] [--changeset k]` speaks JSON-RPC 2.0
  (newline-delimited) and forwards every tool call to the HTTP API. The tool catalog
  (`kodehub_core::tools`) is the single definition shared by MCP, the API agent backend and docs.
- **Consequence:** HTTP and MCP are identical by construction. No MCP SDK dependency.

## D-018 The CLI talks only to the HTTP API
- **Decision:** Every `kodehub` subcommand is an HTTP call. `kodehub seed <dir>` posts the local
  path and the server reads it (the pilot is local only).
- **Consequence:** "The graph API is the only way anything reads or writes the graph" holds for
  the CLI too. The server must be running for the CLI to work.

## D-017 Seed: `rand_core` with `getrandom` is declared explicitly
- **Context:** `argon2 0.5` doesn't enable `rand_core/getrandom`, so `OsRng` is configured out.
- **Decision:** `hash_password`'s `attributes.crates` adds
  `rand_core = { version = "0.6", features = ["getrandom"] }` and uses `rand_core::OsRng`.

## D-016 Impact includes tests that exercise the symbol
- **Context:** The M3 criterion is "impact(hash_password) returns the group and both requirements".
  Nothing in the R1 satisfier's call tree reaches `hash_password`, but every R1 test calls
  `UserStore::add_user`, which calls `hash_password`.
- **Decision:** Impact traverses inbound `calls`/`depends_on`/`contains`/`member_of`/`binds_to`,
  then collects `satisfies` targets of every ancestor, `verifies` targets of every ancestor that
  is a test, and every group that (transitively) includes those requirements.
- **Consequence:** Requirements are "at risk" whenever one of their tests depends on the change,
  which is the honest answer.

## D-015 Coverage and health vocabulary
- **Decision:** Requirement status is `pass` (every relevant test passes at its current closure
  hash), `fail` (any fails), `at_risk` (any result missing or stale, or the requirement was
  edited and not yet re-merged), or `uncovered` (no tests). Map health adds `orphan` (grey).
  `uncovered` shows amber in the UI. Group status folds members (`all_of` = worst,
  `any_of` = best) with the group's own satisfier tests.

## D-014 Test execution
- **Decision:** Tests of one language run as one batch: one rendered project, one `cargo test` /
  `pytest -rA` run, output parsed per test. If a batch fails to *build*, each test is retried
  alone so one broken closure doesn't fail unrelated tests. Results are stored per
  (test version, test closure hash). A cached **pass** is never re-run, and failures are always
  retried. The `pytest-json-report` plugin isn't used; parsing `-rA` output is enough.

## D-013 Python toolchain
- **Decision:** One shared venv at `$KODEHUB_HOME/pyenv`, created with `uv` (falling back to
  `python3 -m venv`), with `pytest` plus every `attributes.packages` entry installed on demand.
  The renderer emits a `kodehub_gen` package. Tests import it and inject its names. The run-now
  harness is `kodehub_run.py` beside the package.

## D-012 Run now execution details
- **Decision:** The harness prints its result on a line prefixed `\x1eKODEHUB_RESULT ` so the
  function's own stdout is preserved separately. Processes run in their own process group. On
  timeout (10 s) the whole group is `SIGKILL`ed. On macOS the process runs under
  `sandbox-exec "(version 1)(allow default)(deny network*)"`, so there is no network access
  (tested). `ANTHROPIC_API_KEY` is removed from every child environment.

## D-011 Rust build cache layout
- **Decision:** Each closure renders to a crate named `lg_<closure[..16]>` (deterministic, unique
  per closure) inside a temp dir under `$KODEHUB_HOME/render/`. Every build shares
  `CARGO_TARGET_DIR=$KODEHUB_HOME/cargo-target`, so third-party crates compile once. Builds are
  serialised by a lock, and the harness binary is copied to
  `$KODEHUB_HOME/cache/<closure>/<target>/kodehub_run` with an `artifact.json` marker.
  Rendered `lib.rs` and the manifest are kept next to the artifact for inspection. Failed builds
  are cached too: same closure gives the same failure.
- **Consequence:** A run-now cache hit is just an exec of a cached binary (well under 1 s).

## D-010 Rust structs and enums get serde derives automatically
- **Context:** Run now needs to deserialise arguments and serialise results.
- **Decision:** The renderer appends `serde::Serialize, serde::Deserialize` to every struct and
  enum, and every rendered crate depends on `serde` + `serde_json`. Opt out with
  `attributes.serde: false`. Other attributes are `derives`, `item_attrs` (raw attribute lines),
  `uses`, `crates`; for Python, `imports`, `packages`, `decorators`.

## D-009 Methods
- **Decision:** A method is a `function` symbol with a `member_of` edge to a `class` symbol. Its
  display name is `Class::method` (Rust) or `Class.method` (Python), and code uses the last
  segment. Rust methods render inside one `impl Class { … }` block after the struct (only the
  methods in the closure). Python methods are indented into the class body. Run now refuses
  methods and associated functions in the pilot.

## D-008 Signatures are name-free; names are composed at render time
- **Context:** Doc 08 plants "a duplicate of `verify_password` under another display name" that
  the duplicates query (same `content_hash`) must find. If the name were part of the hashed
  signature or body, the two could never share a hash.
- **Decision:** `signature` is stored without the item name (Rust `(password: &str) -> String`,
  Python `(username: str) -> dict`) and `body` without the enclosing braces/`def` line. The
  renderer writes `pub fn <display_name><signature> { <body> }`.
- **Consequence:** Identical logic under two names shares one version node (two
  `current_version` edges from one version, one per symbol). Renames change the rendered code,
  so display names feed the **closure** hash (D-007) but never the content hash.

## D-007 Closure hash = hash of the whole resolved closure
- **Context:** The spec defines closure_hash recursively (content hash + dependencies' closure
  hashes). Mutual recursion, which is legal in Rust and Python, makes that recursion
  ill-defined.
- **Decision:** `closure_hash(S) = BLAKE3("kodehub-closure-v1" ‖ "root:S" ‖ sorted lines
  "id:display_name:content_hash" for every member of S's transitive closure)`, with members
  resolved to current or pinned versions.
- **Consequence:** It changes when anything reachable changes (the property the spec needs). It
  is well-defined with cycles and cheap to recompute. A changed dependency changes exactly its
  dependents' hashes (tested in M1).

## D-006 Closure hashes are stored on symbol documents
- **Decision:** `symbols.closure_hash` is recomputed (in the same transaction) after every version
  write and every code-edge change, from the in-memory `CodeGraph`.
- **Consequence:** Coverage / health are pure AQL joins of `test_runs` on
  (test version, closure hash). Pilot scale makes full recomputation cheap. Incremental
  recomputation is a later optimisation.

## D-005 Enforcing invariants in the database
- **Decision:** Invariant 1 is a unique persistent index on `current_version._to`, and the
  versioning rule always removes the old edge before inserting the new one in one stream
  transaction. Invariant 5 is a unique index on `currently_running._from`. Invariants 2 and 4: the
  store refuses updates to `versions`, `releases`, `test_runs` and `runs`, and the generic edge
  API refuses `current_version`, `previous_version`, `included_in`, `deployed_to`,
  `currently_running`, `previously_ran` and `proposes`. `GET /api/invariants` reports violations.
- **Consequence:** "Attempting to create a second current_version edge fails" is enforced by
  ArangoDB itself, not only by application code.

## D-004 Requirement history
- **Decision:** Every edit snapshots the prior document into `requirement_history` (collection
  added to doc 02's list) and bumps `revision`, all in one transaction. An edit that changes
  nothing is a no-op (no revision bump), which keeps seed re-import idempotent.

## D-003 Seed format
- **Decision:** `examples/auth-poc/<collection>.yaml` (lists of documents with explicit `_key`),
  `symbols.yaml` (symbol + first version inline) and `edges.yaml` (map of edge collection →
  `[from, to, {data}]`). Edge keys are a deterministic hash of (collection, from, to), so
  re-import creates nothing new.

## D-002 ArangoDB access
- **Decision:** A thin `reqwest` wrapper (`kodehub-store::arango`) uses stream transactions
  (`/_api/transaction/begin`) for multi-step writes. Integration tests each create and drop a
  uniquely named database. The default dev database is `kodehub` on `127.0.0.1:8528`
  (password `kodehub`, docker compose).

## D-001 All pilot data lives inside the repo checkout
- **Context:** The user asked that all files be stored in `~/dev/kodehub`.
- **Decision:** `KODEHUB_HOME` (default `~/.kode` per spec) is set by the Makefile to
  `<repo>/.kode` (git-ignored). It holds config, cache, render dirs, the cargo target and the
  Python venv. Tests use `<repo>/.kode/test`.
