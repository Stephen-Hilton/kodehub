# Kodehub build spec: offerings, ontology, releases and UI

Status: draft for the build, 2026-12-10. This is the single document to build from.

## How to use this document (instructions for Claude Code)

1. Read `CLAUDE.md`, then `docs/Kodehub v0.1 Requirements Layered Spec for Claude Code.md` (the v0.1 spec), `docs/ontology.md` and `docs/decisions.md`. This document extends the v0.1 spec. Where it conflicts with the v0.1 spec, **this document wins**. Where it is silent, keep existing behaviour. The existing graph rendering in the UI stays.
2. **Audit and plan first.** Before changing anything, write an audit of the current code against this document and a step plan with acceptance criteria in `docs/`, following the pattern of `docs/09-v0.1-audit-and-plan.md`. Keep the system running at every step. `make check` must pass before the next step starts.
3. Record every choice you make in `docs/decisions.md` (context, decision, consequence). Do not stop to ask unless a choice is irreversible.
4. Build in this order:
   1. **Part B, releases and versions.** Rename `project_versions` to `releases`, add semantic-versioning labels, root hash and platform build targets, and remove the leftover "changeset" wording from agent prompts, UI strings and engine names. Add a check that fails the build if old terms (validity intervals, release membership by `supports` edges, "changeset") reappear.
   2. **Part A, section A10, the ontology.** Make the stored ontology and write-time enforcement real, including the two kinds of defaults and the hub nodes (A10.4). Reconcile with `docs/ontology.md` and update that file to match.
   3. **Part C, UI changes,** in the order given there.
   4. **Part A, section A11, documentation, with Part C, C6.** The `docs` and `doc_versions` nodes, the `documents` and `summarizes` edges, the documentation agent, and the project page, release documents and node documents in the UI.
   5. **Part A, the Local and Hosted split and the customer-side CLI,** last, because it is the biggest change. The hub is one piece of software that runs the same in every offering (A1), so the work is mostly making where it runs a setting. Start with packaging and naming (A7), then the CLI with a configurable hub address (A4, C-22), the local worker (A5, O-4), backup and restore (H-30), then the GitHub sync rule (A4.2) and the repository layout (A4.3). The hosted service layer (A5, A6) comes after. Do not build the sync before Part B is done.
5. Section numbers written inside Part A text without a prefix (for example "section 4.2" or "3.6") mean the Part A section with that number (A4.2, A3.6). Requirement ids (H-, C-, O-, F-, P-, N-) are unique across this document.
6. Anything marked "proposed" or "open" is a suggestion or a question, not a requirement. Choose the simplest option and record it.

## Contents

- **Part A.** The offerings spec: Local and Hosted, where each piece runs, positioning, the hub, customer-side CLI, hosted core and modules, packaging and naming, changes from v0.1, business notes, ontology, documentation, open questions.
- **Part B.** The releases and versions prompt.
- **Part C.** The UI feedback guide, including documentation in the UI (C6).

---

# Part A. The offerings spec: Local and Hosted

## Overview

Spec draft v0.4, 2026-12-10. Builds on the v0.1 layered spec. This version replaces the earlier three-tier model. Two offerings replace the three tiers: **Local** and **Hosted**. Hosted is built from modules the customer chooses.

Kodehub is a coordination hub for AI agents that write software. It is a live shared graph where agents lock what they work on, negotiate conflicts while the work is happening, and stream their changes, instead of committing and merging the way people do. It is one piece of software. The only questions are where its parts run and who pays for them.

## A1. The two offerings

The cluster has two parts.

- The **persistent** part: the graph database (ArangoDB), the work queue, locks and negotiation, releases, the API and MCP service, access control, backups, and the orchestration agent. It stays up all the time. This is the **core**.
- The **ephemeral** part: the build, test and coding agents and their containers. They come up, do a piece of work, report, and go away.

The hub and the CLI are the same software in every offering. The CLI needs only the address of a hub, and it neither knows nor cares whether that hub is on the same laptop or on Kodehub's servers. A local agent only ever asks "give me the next thing to do", does it, and submits the result.

| Offering | What it is                                                                                                                                                                  | Cost                                                                 |
|----------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------|----------------------------------------------------------------------|
| Local    | Everything runs on the customer's own machine or cluster. The customer owns it and provides the models.                                                                    | Free up to a license limit (A9)                                      |
| Hosted   | Kodehub always runs the core. The customer chooses which other parts Kodehub also runs, from a short list of modules (A6), up to everything.                               | A core fee, plus the cost of each module's compute and tokens, plus a markup. Optional budget cap. |

The old tier one is Local. The old tier two and tier three are the two ends of Hosted: the core only, and the core plus every module. They are not the only two options. Hosted is a range, not a pair. A customer can host the core only, host everything, or host the core plus some of the other pieces without taking all of them (A6).

### A1.1 Where each piece runs

| Piece                                                                  | Local                                   | Hosted, core only                                                  | Hosted, with modules                    | Hosted, everything                   |
|------------------------------------------------------------------------|-----------------------------------------|--------------------------------------------------------------------|-----------------------------------------|--------------------------------------|
| Core: graph, queue, locks, negotiation, releases, access control, API and MCP | Customer's machine or cluster           | Kodehub, central and private to the customer                       | Kodehub                                 | Kodehub                              |
| Orchestration agent (tends the cluster)                                | Customer's, optional                    | Kodehub                                                            | Kodehub                                 | Kodehub                              |
| Coding, test author, design, documentation, review and security agents | Customer's                              | Customer's, on their own machines and models                       | Kodehub's for the roles chosen          | Kodehub's                            |
| Test containers and test agents                                        | Customer's local cluster                | Customer's ephemeral cluster                                       | Kodehub's if the Testing module is on   | Kodehub's                            |
| Compile, deploy and release management                                 | Customer's                              | Customer's                                                         | Kodehub's if the Build and release module is on | Kodehub's                    |
| Models and tokens                                                      | Customer's own                          | Customer's own, any provider or an internal model                  | Customer chooses the model, Kodehub's agents use it, cost passed through | Same                |
| Backup                                                                 | Customer's job (H-30)                   | Kodehub's job (H-27)                                               | Kodehub's job                           | Kodehub's job                        |
| GitHub sync                                                            | Optional, by the CLI (A4.2)             | Optional, by the CLI                                               | Optional, by the CLI                    | Optional, by the CLI                 |
| What Kodehub can see                                                   | Nothing                                 | The finished code and the graph. Never prompts or model traffic.   | Also what its own agents handle         | Everything                           |

### A1.2 Who it is for

- **Local** is for individuals who want the hub on their own hardware, free. Nothing stops a company from running the same software on its own shared cluster for many people and agents (decided). That is self-hosting, it is Local, and Kodehub does not prevent it. Agents need far less hardware than people do: a person needs about one computer, while one laptop can host perhaps five agents and a server perhaps twenty.
- **Hosted, core only** is for teams and companies with rules about what may leave the business or which language models may be used. A large bank that requires all model use to come from an internal model it built or tuned is the model case. They push finished code to a central private repository, the way they would push to a private repository on GitHub, but continuously. All the work that produces the code happens inside the company, on their own ephemeral cluster, with their own agents and models. Kodehub is responsible for coordination and data persistence.
- **Hosted, with modules** is for customers who want to hand over only some of the work: for example testing local and compile and release central, or the other way round. The customer picks. Kodehub does not build a custom deployment for each customer (A6).
- **Hosted, everything** is for companies, and for people who may not know how to create software at all, that want automation as a service. They do not want to own any build agents. They log in, define contexts, containers, requirements and use cases, hit build, and say where the result should be deployed.

## A2. Positioning

- GitHub is a human paradigm: discrete commits, pushes and pull requests exist because people coordinate slowly and in separate places. Kodehub treats AI development as a stream. Agents lock what they work on, see who else is working on it, and settle conflicts while the work is happening.
- Quality of the code is the customer's problem, as it is on GitHub. Kodehub provides coordination, history and control, not a guarantee of what agents write.
- Most developers and companies will want to keep their own agent framework and their own models. Local and Hosted with only the core let them. The Hosted modules are for those who would rather not run agents.
- The hub itself runs no generative LLM, in any offering. Fast routing and scoring decisions use a decision model, a small LLM or plain rules behind one interface. This is a product rule, written down so it does not erode as features are added. It is also what makes Hosted possible for regulated customers: the hub works with agents on any model, because it never needs a model of its own.
- Agents that do use a language model, including the orchestration agent and every agent in a Hosted module, are clients of the hub like any other. They run where the model credentials are.

## A3. The hub (the core, used in every offering)

Everything in this section is the hub itself. It is the same in Local and Hosted. Only where it runs changes (A1.1).

### A3.1 Data model

- **H-1** Code is stored in a graph. A stable identity node (for example "authentication") has many immutable version nodes. Requirements, locks and history attach to the identity node.
- **H-2** Version nodes link to their child versions, so each version names the exact child versions it was built from. A release is a pointer to one top version and never needs to look back at earlier releases. Part B of this document describes this model in detail.
- **H-3** Source files can be stored whole in object storage, with only the location and a content hash held in the graph. Large files do not go into the graph database. Parsing files into function-level nodes is optional.
- **H-4** Anything the user can do is recorded in history, so any bad run can be undone by moving back to an earlier point in the stream.

### A3.2 Work queue

- **H-5** Each project has a priority-ordered work queue. An agent asks for the next item and claims it with a lease.
- **H-6** Every item must name a target node and its acceptance tests. The hub checks this deterministically. A decision model may score priority.
- **H-7** Other tools, such as a test agent or a security agent, can mark nodes as suspicious or needing follow-up, which adds an item to the queue.

### A3.3 Locks and leases

- **H-8** An agent locks the files or nodes it will change. Other agents can see who holds a lock.
- **H-9** Before work starts, the agent sends a hash of its files, such as a Merkle tree, and the hub says whether they match the latest version. The agent downloads only what differs.
- **H-10** Locks are leases. The CLI renews them on a heartbeat, every 30 seconds by default, and a lease expires after three missed heartbeats, about 90 seconds (decided). The heartbeat is owned by the Kodehub CLI, a background process on the machine hosting the agent. It sends the heartbeat for as long as it sees the agent's process alive, so the agent never has to remember to send it. A long-running agent stays valid as long as it keeps checking in. An agent that goes silent loses its locks.

### A3.4 Early negotiation

- **H-11** When agent B needs something agent A has locked, B sees A's identity and can ask what A is doing. This is handled through a negotiation record in the hub.
- **H-12** The outcomes are: A absorbs B's changes, B absorbs A's changes, both change independently and merge afterwards, A goes first then B, or B goes first then A.
- **H-13** A decision model picks among these in real time, given the file and both agents' declared changes. Negotiation is bounded to two rounds. If it does not settle, the default applies: sequence by queue priority, so the higher-priority agent goes first and the other makes its change on top of the finished work (decided).

### A3.5 Submitting work

- **H-14** There are no commits. An agent can submit all its changes at once, or one file at a time while it works.
- **H-15** Each coding agent also writes and submits unit tests with its changes, then flags the changed nodes as needing the next level of testing.
- **H-16** Consistency comes from releases. A release is a full snapshot that can always be built and run, and the project keeps markers so anyone can return to the last full build. Best practice for new users is to cut a release often, possibly daily, since agents work in hours rather than weeks.

### A3.6 Versions and releases

Two words, two meanings. A *version* belongs to any node in the graph: every object can have many versions. A *release* belongs to a project: it is the full snapshot of the project, labelled with a major.minor.patch number. A release being built, before all its tests pass, is a *candidate release*.

- **H-17** Every release has a label that follows semantic versioning (major.minor.patch, with optional pre-release suffixes such as 1.2.3-beta, and build metadata such as 1.2.3+win). Ordering uses the semantic versioning rules: numeric segments compare as numbers, so 1.2.10 comes after 1.2.9, and other segments compare alphabetically, so 1.2.3a comes before 1.2.3b. Build metadata names an artifact (for example a platform) and is ignored when ordering. The label is for people and for the sync rule in 4.2, which needs major, minor and patch levels. The repository may already do something different; reconcile with the code once it is checked.
- **H-29** Every release carries a root hash, kept as its own field and not part of the label. It is a Merkle-style hash computed from everything inside the release, so anyone can check that what they received is exactly what was released. This is for software supply chain protection. The repo already keys test runs by a closure hash, so some of this may exist; reconcile with the code.
- **H-18** There is one stream and no branches for now. The earlier proposal for named lines, such as main and release-2, is dropped. If an old release ever needs a security fix while the stream moves on, a second head can be added later, and the immutable version design keeps that cheap.
- **H-28** Platforms are build targets of one release, not separate releases or separate numbers. Release 2.1.0 is one snapshot, and its build step can produce one artifact per target, such as macOS, Linux and Windows. A component that runs on an interpreter or VM (Python, Java) needs no target. A component that is compiled per platform (a Rust library, say) declares its targets in the ontology, and the build produces one binary per target. Platform-specific code lives in its own nodes inside the same release. Each target is built and tested, so a release is complete only when every declared target passes.

### A3.7 Rollback, flag and retest

- **H-19** To undo a bad agent's work, the hub walks the graph downstream from the affected nodes and collects everything that may depend on them.
- **H-20** The default is to flag those dependent changes and retest them, keeping the good work. Reverting them as well is a setting the user can choose. (Decided.)

### A3.8 Access control and guardrails

- **H-21** Role-based access control applies to agents exactly as it does to humans. Humans mostly define and monitor, and can code if they want to.
- **H-22** Agents are untrusted code on machines Kodehub does not control. Every claim, lock and submission is validated, and a bad agent must not be able to hold locks or damage the graph.
- **H-23** Deterministic guardrails, none needing an LLM (decided): per-agent write quotas and rate limits, and a circuit breaker that suspends an agent whose changes keep failing tests and rolls back its recent changes using H-19 and H-20.

### A3.9 Decision model interface

- **H-24** One pluggable interface returns bounded decisions: a choice, a score or a yes or no. Backends can be a decision model such as Jev, a small LLM, or rules.
- **H-25** Uses: scoring queue priority, recommending which nodes to lock, choosing a negotiation outcome, and scoring anomalies.
- **H-26** Stephen reports that models of this kind respond in about 200 milliseconds at a small fraction of the cost of a small LLM. That has not been checked here and should be measured before the hot path depends on it.

### A3.10 Durability

- **H-27** When Kodehub hosts the core, code saved to it must not be lost. The hosted service runs on a major cloud with backups of the graph database and the object store. This comes after the first working release.
- **H-30** Backup and restore (all offerings). A backup is a dump of the whole database and the object store to a location the customer names: a local folder or an S3-compatible object store. A restore loads a dump into an empty hub. It is for disaster recovery. It is not a sync, and it is not for several people to work from. It is separate from the GitHub sync (A4.2) and uses the `schedules` node with kind `backup`. In Local the customer arranges and runs it. In Hosted, Kodehub backs up the hosted core (H-27), and customers may still export a dump.

## A4. The customer-side CLI

A small local CLI installs next to the customer's agent instead of a full application. It does the deterministic work so no LLM has to.

- **C-1** Runs a background heartbeat while the agent's process is alive, by watching its process id. It can also take activity signals from agent hooks, such as the tool-call hooks in Claude Code, without adding anything to the conversation.
- **C-2** Hosts a small MCP server, or exposes the same actions as commands. The tool surface is small: an intro that teaches the paradigm, get next work, claim and heartbeat, declare intent and check overlap, lock and extend, check out, submit change, report test results.
- **C-3** Checks out locked nodes as ordinary source files, and on submit works out which nodes changed.
- **C-4** Bidirectional GitHub sync is in scope from day one, replacing the earlier plan to defer reverse sync. The CLI pushes to and pulls from Git remotes, such as GitHub. Because this runs from the customer's machine, GitHub cannot switch it off from the server side. Customers who do not yet trust Kodehub can keep mirroring to GitHub until they stop needing to.
- **C-22** The CLI is the same in every offering. Its configuration holds the hub address, the credentials and the project. Moving between Local and Hosted changes that setting and nothing about how agents work. The CLI talks to the hub only through its API and MCP service.
- **C-23** The CLI keeps its name and a narrow job: wrapping an agent, the heartbeat, file checkout and path mapping, and a small local MCP endpoint for the agent (A4.5). The local worker, which runs and manages the customer's own ephemeral cluster, is a separate piece of the same install. It builds and tests on the customer's side, in Local and in Hosted, and is optional where Kodehub runs those parts for the customer (A6).
- **C-5** Fetches public agent profiles, such as a security agent's instructions, from the MCP server, so profiles update without a new CLI release. Profiles are versioned and signed, and customers can pin a version, because an automatically downloaded prompt is an attack target.

### A4.1 Mapping files to nodes

The hard part of the round trip is knowing which node a file belongs to after the agent renames, splits or adds files. The CLI keeps three signals and treats the first as authoritative.

1.  A manifest kept by the CLI that maps each path to a node id.
2.  A hidden tag stored with the operating system, such as extended attributes on Linux and macOS or alternate data streams on Windows. It is a hint only, since many editors drop it when they save by writing a temporary file and renaming it.
3.  The file's identity on disk, such as the inode, plus a content-similarity match that pairs a vanished file with a near-identical new one.

- **C-6** The CLI offers new-file and move-file commands, and the intro tool tells agents to use them.
- **C-7** At submit time the CLI scans for files it does not recognise, matches them using the signals above, and asks the agent about anything it cannot match before accepting the submission.
- **C-8** A round trip with no edits must produce exactly the same graph. This is a required test.

### A4.2 When to sync to GitHub

Kodehub is a constant stream of changes, and GitHub wants commits. The user decides how often to sync, using one granularity setting per project. It follows the layered settings rules of the v0.1 spec, so a user, an organization or a project can set it. One sync produces one Git commit.

- **C-9** Granularity levels, from coarse to fine: major release, minor release, every release including patch (the default), context complete, container complete, and a timer.
- **C-10** Nothing syncs until the thing being synced is complete. A release syncs only when the whole release is built and all tests and use cases pass. A context or container syncs only when that context or container passes all its tests and use cases, so an unfinished area such as authentication waits while a finished data storage context goes ahead.
- **C-11** Code and component changes sync only on the timer. The user picks the interval in 15-minute steps, and 15 minutes is the minimum. This limit is there so GitHub is not flooded. Each timer run commits what changed since the last run, with a small overlap buffer so nothing is missed.
- **C-12** Timer commits are not named releases or features and say little about the work, so the UI warns that they are not recommended. Syncing on every change is not offered.
- **C-13** Proposed: a release sync tags the commit with its release number.

### A4.3 Repository layout for GitHub sync

The sync writes an opinionated layout. The layout is fixed, not configurable, so a path always maps back to one node.

```
README.md                      the project document
docs/                          release documents, one file per release label
src/
  <context>/
    README.md                  that context's document
    <container>/
      README.md                that container's document
      <component>/
        README.md              that component's document
        <code files>
tests/                         tests, mirroring the src layout
```

- **C-14** The project is the repository. The project document is the root `README.md`. Release documents go under `docs/`.
- **C-15** The names context, container and component are used as they are, in the UI, the documents and the folders. This is a deliberate, opinionated choice: Kodehub follows the C4 model and does not offer other names. Contexts, containers and components are nested folders under `src/`. Each has a `README.md` that is its document. Code nodes do not get their own README. The folder tree follows the `contains` hierarchy. Tests live under `tests/` in the same shape.
- **C-16** GitHub cannot expand accordions. Where the Kodehub UI shows a child directive, the exported README shows a plain link to the child's README in the repository. The top README says "explore the code" and links to the contexts. Nothing is expanded in place.
- **C-17** A node used in many places in the graph is written once, at one canonical path. Other places use the language's own import or reference. No symlinks, because they do not travel well to Windows and GitHub shows them as plain text. No silent copies, because an edit to a copy could not be mapped back to a single node. If a real copy is ever needed, it is marked generated and read-only, and the sync rejects edits to it. The same applies when code is deployed to a file system.
- **C-18** The manifest from path to node id (section A4.1) covers this layout, so renames and moves still map back to the right node.

### A4.4 Pulling changes from GitHub

Two systems are kept in step, so the names below are always explicit: **Kodehub** (the hub and its graph), **GitHub** (the remote Git repository) and **the Kodehub CLI** (the tool on the customer's machine). Kodehub is the source of truth.

- **C-19** The Kodehub CLI does the syncing in both directions. It pushes releases from Kodehub to GitHub (A4.2), and it checks GitHub for new commits and carries them to Kodehub. GitHub never writes into Kodehub directly, and Kodehub's servers never reach into GitHub on their own.
- **C-20** A change found on GitHub is sent to Kodehub as a **work item**, labeled with the exact Kodehub release it was based on. Kodehub does not overwrite its own code with it. Kodehub's agents compare it with what the code looks like now, and the usual negotiation (A3.4) decides whether to apply it, adapt it or reject it. The tests and use cases must pass before it is accepted.
- **C-21** Repeat imports are matched by repository path and content hash. A file whose path and hash are unchanged since the last sync is skipped and creates no new version. Only changed files become part of a work item.

Example. At 9, the Kodehub CLI pushes release 1.2.0 from Kodehub to GitHub. At 10, a developer edits the login code directly in GitHub. At 11, a Kodehub agent edits the same login code inside Kodehub, and Kodehub moves on to release 1.2.1. At noon, the Kodehub CLI checks GitHub and sees the developer's commit. It sends the change to Kodehub, labeled as made against release 1.2.0. Kodehub creates a work item, and its agents decide whether to apply, adapt or reject the change, with tests required. If 200 files come in on a later check and 198 have the same path and hash as before, only the 2 that changed are part of a work item. (Decided.)

### A4.5 How agents and people connect

- **C-24** The CLI starts and wraps the agent, so it holds the agent's process id and sends the heartbeat (H-10). An agent started by the CLI talks only to the CLI's small local MCP endpoint, never to the gateway directly. The CLI forwards every call to the gateway under that agent's identity. The same wrapper works on a laptop, on another server or inside a cluster container, so agents can run inside the cluster as containers from the base image or outside it. The heartbeat is always needed, so the CLI is always there.
- **C-25** On startup the CLI checks whether it is inside the same Kubernetes cluster as the gateway. If so, it uses the cluster's internal address, and its traffic never leaves the cluster. If not, it reads its configuration for the gateway's URL. Being inside the cluster does not make a caller trusted. The gateway authenticates every CLI, using the cluster's own service identity when inside and a token when outside.
- **C-26** A person may also connect Claude Code directly, with no CLI, by adding Kodehub's MCP tools pointing at the gateway and starting Claude Code the usual way. This is for additive work such as exploring what is in the graph, thinking through next steps, and writing use cases, requirements and tests to the cluster. No heartbeat is needed because the person is defining work, not asking for it. It does not take locks or claim work itself (C-28). The session authenticates as the person, under the roles and permissions of H-21. A person may instead start Claude Code through the CLI, and then it is plugged in like any other agent, with a heartbeat and the full workflow.
- **C-27** Humans are not expected to do the automated work. That is the CLI's job. A direct session is the shortcut for people who want to review, steer or define.
- **C-28** (decided) A direct session is the planner, and CLI-wrapped sub-agents do the work. When the session starts to pick up work like an automated agent, the MCP tells the session to create sub-agents, and those are started through the CLI, so the heartbeat is on the sub-agents and not on the main session. This is enforced by the gateway, not left to the session following the instruction: the gateway refuses lock and claim calls from any session that is not wrapped by the CLI, and the refusal tells the session to start a CLI-wrapped sub-agent. Reading, planning and defining use cases, requirements and tests stay open to the direct session.
- **C-29** (decided) The CLI's MCP server and the gateway's MCP server have identical tool signatures: the same tool names, parameters and results. From the agent's side there is no difference between them. The only difference is behind the scenes, where each routes the call. The CLI adds the agent's identity and heartbeat and forwards to the gateway. The gateway enforces the rules, including the refusal in C-28, which is a behaviour and not a different signature. A shared contract test runs the same suite against both servers, and a build check fails if either one's tool list drifts from the other.

## A5. Hosted: the core Kodehub always runs

When a customer is hosted, Kodehub runs the persistent part of the cluster, the core, and takes responsibility for coordination and data persistence. That is the baseline, and it has its own price. Whatever else the customer hands over (A6), the core is always Kodehub's.

- **O-1** The core is hosted by Kodehub and private to the customer. There is one per customer or organization. It holds the graph, work queue, locks, releases, access control and history, so several people and agents share one view (A3). Kodehub backs it up (H-27).
- **O-2** **The orchestration agent** is the one agent Kodehub always runs for a hosted customer. It looks after the cluster: its health, upgrades and restarts, scaling the ephemeral side up and down to fit the budget (F-5), and checking backups. It has no visibility into the coding agents' work (decided). It sees operational metadata only: container health, resource use, queue depth, lock and lease counts, and error rates. It never sees code, diffs, prompts, documents or the contents of test output. It acts only through a short fixed list of cluster actions, such as scaling, restarting and adjusting caps, and every action is logged. This is enforced by access control (H-21, H-22), not by promise, and it gives a regulated customer a clear answer to what Kodehub's agent can see. It starts as deterministic rules (decided). A decision model (A3.9, such as Jev) may be worth investigating later for some judgments, and is left out until it becomes required.
- **O-12** (decided) The orchestration agent's actions are: scale the number of ephemeral containers by type, adjust agent concurrency caps within the budget, restart unhealthy containers, pause or resume claiming new work, trigger backups, and raise alerts. Nothing else. Most of these are driven by settings, not judgment. A person changes a setting or a node property in the web app (for example, pause all work), which updates the graph, and the orchestration agent sees the change and acts on it. Every action is logged.
- **O-3** Coordination itself, meaning queue assignment, lock arbitration, negotiation across machines, write quotas, the circuit breaker (H-23) and rollback with flag and retest (H-19, H-20), is deterministic and runs inside the core, the same as in Local. It uses decision models (A3.9) and no generative LLM. It is in the core because several people and agents share one queue and one set of locks, and a separate coordinator on each machine would fight over them.
- **O-4** With only the core hosted, the customer brings their own agents, their own models and their own ephemeral cluster. The Kodehub CLI and local worker (A4, C-22, C-23) manage that ephemeral cluster in the customer's own environment. Kodehub never receives prompts or model traffic, and the hub accepts work from any agent whatever model produced it. Finished work, built artifacts (stored by `closure_hash`) and test results stream up to the core through the API.
- **O-5** **The gateway** (decided). Every cluster has one container called `gateway`, and it has the same name in every configuration. It is the single entry point into the cluster for the API and the MCP service, and it does authentication and authorization. In Local it routes to the services in the same cluster: coordination, the database, storage and backups. When a hosted customer runs their own ephemeral cluster, the gateway in that cluster is configured to forward to the hosted core instead, and it is what coordinates between the ephemeral work going on locally and the orchestration and data management going on centrally. It accepts the same calls and returns the same results either way, so from outside it is hard to tell a local setup from a central one. It is a proxy, not a second orchestrator or coordinator. When forwarding, it wraps calls with transactional safety and may buffer changes, but nothing is committed until the hosted core confirms it. The hosted core is the single owner of locks, claims, the work queue and the graph, so two hubs never argue over the same lock. Authentication stays inside the gateway.
- **O-10** (decided; to be built after version one) When the connection to the hosted core is lost. Locks and claims cannot be granted by the gateway, so local agents keep working only on what they already hold until their leases run out. To soften that, the orchestrator also hands an agent a small reservoir of work when it asks for work. All of the numbers are settings.
  - **Timeout.** After 30 to 60 seconds without the hosted core (agents run on LLM calls, so sub-second timing is not needed), the gateway switches to the reservoir. An outage of 10 to 20 seconds is invisible.
  - **Reservoir size and window.** About three to five items, planned for an outage window of about 15 minutes. When the reservoir is used up with the connection still down, no new work starts, because it could conflict with work being done elsewhere.
  - **Choosing the items.** Every queue item carries its dependencies and a priority, and items go in dependency order. Development goes one use case at a time, so priority follows the use cases and the C4 code nodes each one needs. Reservoir items come from the bottom of the priority list: items with no dependency on anything and nothing depending on them, which belong to later use cases and so are least likely to collide with work in flight. Items are added only when the work ahead of them would keep the queue busy longer than the window, that is, (items ahead of them x average completion time) / (agents active) is greater than the window. If the queue is too short, the reservoir shrinks or is skipped.
  - **During the outage.** Changes are buffered in the gateway.
  - **On reconnect.** The buffered changes are replayed to the hosted core, which verifies them. Anything that now conflicts becomes a normal work item and goes through negotiation (A3.4).
  The orchestrator owns the logic for choosing reservoir items.
- **O-11** Known limit: if the customer's own network goes down, their model calls fail as well, so work stops at once, and nothing in Kodehub can prevent that. O-10 helps only when the link to the hosted core fails while the customer's models are still reachable.
- **O-6** Where tests and builds run depends on the modules chosen. By default they run on the customer's side in ephemeral containers on a Kubernetes cluster managed by the Kodehub software, and Kodehub's hosted service never runs the customer's code. If the customer turns on the Testing module or the Build and release module (A6), Kodehub runs them. Compiling and testing take a lot of compute, so running them locally is often cheaper and faster, which is why the choice is the customer's. A customer may also report results from their own CI. Test containers stay deterministic and make no LLM calls (hard rule 7 in `CLAUDE.md`).
- **O-7** Tests run on the target's own operating system (decided). Each declared build target (H-28) is tested in a container on a cluster that matches that target's operating system, so a release can be called tested on Linux, Windows or whatever the application targets. Every test result records its `platform`, and a target counts as passed only with a passing result from that platform. Limits to state plainly: a local cluster such as Kind runs Linux containers. Windows targets need a Windows worker node in the cluster. macOS cannot run in containers, so macOS results come from a Mac the customer runs, or from their CI, and are reported to the hub. A release is complete only when every declared target has a passing result (H-28).
- **O-8** Results and artifacts uploaded by a worker the customer runs are claims from a machine Kodehub does not control (H-22). The hub records the authenticated worker identity, the platform and the `closure_hash` with each one, and the project's policy can require results from a designated worker or CI before a release can be promoted.
- **O-9** Several people can work in one hosted project. Roles and permissions apply to people and to agents alike (H-21), and every action is audited.

## A6. Hosted modules

Beyond the core, the customer chooses which parts of the work Kodehub also runs. The list is short and fixed. Modules are also pre-bundled into a few standard packages, so that Kodehub does not end up with as many unique cluster configurations as it has customers. That is a real danger and a real cost, because each configuration has to be supported and tested.

| Module              | What moves to Kodehub                                                                                                                              | What stays with the customer                          |
|---------------------|----------------------------------------------------------------------------------------------------------------------------------------------------|-------------------------------------------------------|
| Core (always)       | The persistent cluster and the orchestration agent (A5)                                                                                            | Their own agents, models and ephemeral cluster        |
| Testing             | The test agents and the ephemeral test containers                                                                                                  | Coding and build                                      |
| Build and release   | Compile, deploy and release management, with or without agents, so the customer may compile locally and have release management central            | Coding and testing, if not chosen                     |
| Agents              | Any of Kodehub's agent roles the customer picks: planning, architect, coding, test author, design, documentation, code review, security sweeps    | The roles not chosen                                  |
| Everything          | All of the above. The hands-off service.                                                                                                           | Defining what to build, and the result                |

Between the two ends there are many options: the core plus Testing, the core plus Build and release, the core plus Testing and Build and release, any of these plus some agent roles, and so on. To keep the number of real configurations small, these are sold as a few standard bundles. Proposed bundles, to be refined with pricing (A12):

| Bundle                      | Includes                                                           |
|-----------------------------|--------------------------------------------------------------------|
| Core                        | The core and the orchestration agent                               |
| Core and testing            | Core, plus the Testing module (including security testing)         |
| Core, testing and build     | Core, plus Testing, plus Build and release                         |
| Everything                  | Core, plus every module and agent role                             |

- **F-1** The module list above is the whole menu. A new module or bundle needs a decision recorded in `docs/decisions.md`. Within the Agents module the customer picks roles, not custom agents. A customer who needs something outside the bundles is the exception, not the rule.
- **F-2** A module moves work, not rules. Kodehub's agents are first-party clients of the hub and use the same tools as a customer's agent: they get work from the queue, lock, negotiate and submit through the same API. They have no private access to the hub's data, and they follow the same ontology rules.
- **F-3** The customer chooses the model for each role they hand over, and any compute level they want. Tokens and compute are passed through to the customer.
- **F-4** Pricing has three parts: an entry price for the core, the cost of each module's compute and tokens, and a markup on that cost, such as 20% (an example, not decided). The markup must be set high enough to cover all of Kodehub's costs, including compute, tokens, network, storage and the human work of keeping the environment running. The entry price is the baseline for the whole Hosted family. It has to cover the core, and the orchestration agent is probably the largest part of that cost, with data storage and a fair amount of network on top. Keep the entry price as low as possible, so it does not scare off customers, while it stays revenue positive. If customers still come at a higher margin, better. Modules are the upsell. Moving testing, security testing or compile and release to Kodehub saves the customer human work and compute, and Kodehub's own human work stays mostly the upkeep of the environment, which scales well.
- **F-5** Budget cap. The customer may give a budget, such as 50,000 dollars of development a month, and Kodehub scales the work to meet it, using the budget handling of v0.1 section 12.2: when the cap is reached, the project stops claiming new work and running agents finish. If the customer wants to go faster, they buy more budget, and the ephemeral side scales up by raising the number of ephemeral containers allowed at one time, probably on a public cloud. Kodehub does not promise to keep capacity running that is not being paid for.
- **F-6** Hosted with every module needs no software knowledge. The interface is the whole product, and the CLI is optional, for customers who want to sync to GitHub or work with files themselves. Deployment to the customer's own target is an extra service (F-7).
- **F-7** (decided) Delivery. By default Kodehub hands everything back to the customer: the built artifacts and the release, to download. Deploying to a target the customer names, such as a particular server, is an additional paid service. It is set by the customer, and Kodehub does it only when the customer provides credentials for that target. Those credentials follow the credential rules in `CLAUDE.md`: stored encrypted, never logged, never written to the graph in plain text, and handed to a container only for the duration of its work.
- **F-8** Everything else about the factory agents' behaviour, including kickoff, testing cadence, escalation to architect agents and use cases, stays as in the v0.1 layered spec.
- **F-9** Future, not now: a marketplace inside Kodehub where trusted third parties, such as a cybersecurity firm, build their own agents with their own expertise and sell them to hosted customers. It would work especially well where the third party already has a relationship with the enterprise. It needs an agent packaging, review and revenue-sharing design, and the public agent profiles (C-5) are a starting point.

## A7. Packaging and naming

Anyone reading a Kubernetes manifest should see at once what a container is for. The same containers run in different places in different offerings (A1.1), so the prefix says what the code is for, not where it runs.

- **P-1** Every container image and workload name starts with `core-` or `hosted-`. Each workload also carries a label such as `kodehub/layer: "core"`, so tools can select by layer. `core-` is what every offering needs. `hosted-` is anything Kodehub runs only as part of the hosted service, including its own agents. Hosted is a range of shades, not one place or a binary, so one `hosted-` prefix covers all of it, and which modules a customer has chosen is a setting, not a prefix. (The earlier `t1-`, `t2-` and `t3-` prefixes are retired with the tier names. Chosen when the tiers were renamed; change it if you prefer other names.)
- **P-2** Code lives in the lowest layer that needs it. The hub, the local worker and the CLI are `core-`, because every offering uses them. Code that exists only to run Kodehub as a hosted service, such as module switching, metering, budgets, billing and Kodehub's own agents, is `hosted-`. The orchestration agent's cluster-care actions start inside `core-orchestrator` (O-12), with their narrower access. Where it is natural, all of a layer's own code sits in one container. Do not split or merge containers only to make this tidy.
- **P-3** Manifests are separated by layer: one directory or overlay per layer, so deploying Local means applying only the `core-` files, and hosting adds the `hosted-` files on top, selected by the customer's modules.
- **P-4** A layer talks to the layer below only through its public API and MCP tools, never by reaching into its database or storage. A simple build check fails if `core-` code depends on `hosted-` code.
- **P-5** The customer-side CLI and the local worker are `core-` and ship with Local. They are the same in every offering. The CLI keeps its name (C-23).
- **P-6** When Kodehub runs the hub for a customer, it is the same `core-` containers run by Kodehub. The `hosted-` containers hold the service layer on top.

| Example name        | Layer   | Holds                                                                                                                  |
|---------------------|---------|------------------------------------------------------------------------------------------------------------------------|
| `core-hub`          | core    | API, MCP, work queue, locks, negotiation, releases, access control                                                     |
| `core-storage`      | core    | Object storage by hash, and backup and restore (H-30)                                                                  |
| `core-worker`       | core    | Runs builds and tests in ephemeral containers on the customer's side or Kodehub's, and reports to the hub             |
| `core-gateway`      | core    | The single entry point: API, MCP routing, authentication and authorization. Routes to the in-cluster services, or forwards to the hosted core (O-5) |
| `core-web`          | core    | The admin web application: static files, with its own release rhythm, which can be served from a cheap edge when hosted |
| `hosted-ops`        | hosted  | Module switching, metering, budgets and billing                                                                        |
| `hosted-agent`      | hosted  | The one small base image that runs as planning, architect, coding, test author, design, documentation, review or security agents |

**The persistent core (decided).** Five containers to start: `core-gateway`, the orchestrator (`core-orchestrator`, which holds the deterministic coordination of O-3 and, in the first build, the rules-based cluster-care actions of O-12 that make up the orchestration agent of O-2, kept to its narrower access), ArangoDB (the graph database, a stock image the prefix does not apply to), storage, and `core-web`. Storage is an S3-compatible object store. It holds built artifacts, large source files and backups, while the graph holds only the hash and location. The customer chooses in the web app's settings whether it is a local object store, such as SeaweedFS, or their own S3 bucket.

**The ephemeral containers** map to agent roles: a coding container, a test container, a deploy container, and others as needed. They are all started from the one small base image with a role, are easy to add later, and are not listed up front. The local worker (`core-worker`) starts and manages them.

These names are examples. The real container list is chosen during the build and recorded in the repository.

## A8. What changes from the v0.1 spec

Where this section conflicts with v0.1, this spec wins.

- The orchestrator is no longer the brain that owns the agents. It keeps the name orchestrator, but now only coordinates: the core is a hub that agents plug into, in every offering. The orchestration agent looks after the cluster only and cannot see the coding agents' work. Agents that use a language model run on whichever side holds the model credentials (A1.1).
- Agents being ephemeral and stateless applies to the agents Kodehub runs. A customer's agent can run for hours, so heartbeats, lease renewal and lock expiry provide the crash safety instead.
- Git: v0.1 said import once, export one way, and defer reverse sync. That is replaced. Bidirectional GitHub sync is a decided requirement and in scope from day one, run from the CLI (C-4). It is a sync with GitHub, not a backup. Backup is a separate database dump (H-30).
- Branches stay out. There is one stream, and releases are fixed marks on it (Part B).
- The MCP service was a thin wrapper over the API. It now also carries the intro tool and the public agent profiles.
- The product is offered as Local or Hosted with modules (A1), not as the v0.1 factory alone.

## A9. Business notes

- This is a disruption of an existing idea and depends on network effects. Growth will start slowly, then could speed up once it becomes a standard. GitHub could add locks and agent coordination itself, so the moat is speed to adoption.
- **Licensing (note for when the legal terms are written).** Running Local is free up to a limit, such as a number of projects or a number of nodes, including self-hosting by companies. Beyond the limit a paid license applies. The cost should not be onerous, but enterprises should not run it free forever. Enterprises are unlikely to break such terms because the liability is not worth the savings. The limit and the price are open.
- Local costs Kodehub almost nothing to serve, because customers run it on their own hardware and the hub has no LLM. A free hosted offering for public projects, in the manner of GitHub's free tier, is not part of this model and could cost hundreds of thousands of dollars at scale (open, A12).
- Hosted with only the core costs Kodehub storage, network, backups and the orchestration agent, which is probably the biggest part. It does not cost model tokens or build compute, which stay on the customer's side. The entry price has to cover all of that and still be low enough not to scare off most customers.
- Each module a customer adds passes its compute and tokens through with a markup (F-4). The markup must cover all of Kodehub's costs. Modules are the main upsell, since they save the customer human work as well as compute.
- Budget caps (F-5) make it safe to sell speed: more budget means more concurrent ephemeral containers, and nothing runs unpaid.
- Stub for later: each project's hub can stand alone on the customer's own hardware (Local), with a thin metadata layer on Kodehub's side for discovery. Whether that layer is a plain registry or something like a blockchain is open. A chain would only suit a slow-changing directory, not live lock traffic.
- Milestone: once a barely working release exists, put Kodehub into Kodehub, with requirements for later work such as AWS durability attached to future releases.

## A10. Ontology

Kodehub stores everything in one labeled property graph in ArangoDB: nodes and edges both carry properties. AI agents are the main readers, so the ontology has to be clean, complete and enforced. This section lists every node and edge with its properties and defaults so you can correct anything you disagree with. It restates the repo's `docs/ontology.md`, which is the starting point, and adds the properties and defaults. Differences are listed at the end of the section.

### A10.1 Rules

- **N-1** The ontology is itself stored in the graph, as node types, edge types and their properties, so agents can read it through the API and MCP. The same definition drives validation.
- **N-2** Enforcement is at the write boundary. The API and ArangoDB schema validation reject unknown node types, unknown properties, wrong types, and edges whose endpoints are not an allowed pair. Nothing is stored that the ontology does not describe.
- **N-3** Every property has one rule: `req` must be given, `fill` is filled in and saved at creation by a deterministic rule if left out, `inh` is inherited, `opt` may be left out and is then not stored, `sys` is set by Kodehub and cannot be written by clients. Optional properties are never stored as nulls just to have them.
- **N-4** A `fill` default is computed once and saved, so the value always exists and does not change afterwards. Example: a new release with no patch number gets the previous release's patch plus one, and that number is saved.
- **N-5** An `inh` property is not saved unless someone sets it explicitly. Its value is found by following the graph upward at read time, and the nearest explicit value wins. The order is: the node itself; then its parent through `contains` (for contexts, containers, components and code); then the project; then the hubs it belongs to, nearest hub first and then that hub's parent hubs (A10.4); then the owning organization; then the cluster. If a container is blue and a component says nothing, the component is blue. Change the container to red and every child that never set its own color turns red, with no write to the children. Setting a value on the child overrides it, and clearing it restores inheritance. A value is inherited, never copied.
- **N-6** Wherever the graph structure can express something, use an edge, not a property. A property holds a reference only where it makes a default or an index simpler.
- **N-7** Versions are immutable. A node's presentation properties (name, color, state) live on the unversioned node, and its content lives in its versions.
- **N-8** Every project-scoped document has `_key` (starting with the project id and a dot), `project`, `created_at` and `created_by`. These are not repeated in the tables below.

### A10.2 Nodes and edges

Rules: `req` required, `fill` saved default, `inh` inherited, `opt` optional, `sys` set by Kodehub.

#### Global nodes (cluster-wide)

`cluster` — The singleton root of the graph (`meta/cluster`). One per Kodehub installation.

| Property   | Type     | Rule  | Default or source                                  |
|------------|----------|-------|----------------------------------------------------|
| `name`     | text     | `req` |                                                    |
| `defaults` | document | `opt` | Installation-wide defaults for `inh` properties.   |

`hubs` — A plural node. It groups many singular nodes of one kind and holds their shared defaults (A10.4).

| Property      | Type                                                          | Rule  | Default or source                                                   |
|---------------|---------------------------------------------------------------|-------|---------------------------------------------------------------------|
| `kind`        | enum orgs\|users\|remote_agents\|projects\|work_queue\|audit_logs | `req` | The kind of singular node it holds. Fixed at creation.              |
| `name`        | text                                                          | `req` | The top hub of a kind is named after the kind. Others are free text, such as sales. |
| `description` | text                                                          | `opt` |                                                                     |
| `defaults`    | document                                                      | `opt` | Values for the members' `inh` properties. Validated against the member kind's ontology; no other keys are allowed. |
| `member_count`| integer                                                       | `sys` | Computed. Not an edge count to scan.                                |

`projects` — A project.

| Property          | Type          | Rule                           | Default or source                            |
|-------------------|---------------|--------------------------------|----------------------------------------------|
| `name`            | text          | `req`  |                                              |
| `description`     | text          | `opt`  |                                              |
| `owner`           | ref org\|user | `req`  | Whose credentials and settings layers apply. |
| `default_release` | ref release   | `fill` | The newest open release.                     |
| `color`           | color         | `inh`  | Its hub chain, then the owner, then the cluster. |

`orgs` — An organization.

| Property | Type  | Rule                           | Default or source  |
|----------|-------|--------------------------------|--------------------|
| `name`   | text  | `req`  |                    |
| `slug`   | text  | `fill` | Derived from name. |
| `color`  | color | `inh`  | Its hub chain, then the cluster. |

`users` — A human user.

| Property       | Type                  | Rule                           | Default or source  |
|----------------|-----------------------|--------------------------------|--------------------|
| `name`         | text                  | `req`  | Unique login name. |
| `display_name` | text                  | `fill` | Copied from name.  |
| `email`        | text                  | `opt`  |                    |
| `status`       | enum active\|disabled | `fill` | active             |
| `time_zone`    | text                  | `inh`  | Its hub chain, then the cluster. |

`remote_agents` — An external AI client that signs in like a user. Never changes code, builds or deploys.

| Property       | Type                  | Rule                           | Default or source                       |
|----------------|-----------------------|--------------------------------|-----------------------------------------|
| `name`         | text                  | `req`  |                                         |
| `profile`      | ref                   | `opt`  | Signed, versioned public agent profile. |
| `status`       | enum active\|disabled | `fill` | active                                  |
| `last_seen_at` | time                  | `sys`  |                                         |
| `rate_limit`   | integer               | `inh`  | Its hub chain, then the cluster. Requests per minute. |

`secrets` — A credential. Holds ciphertext only.

| Property     | Type                                           | Rule                          | Default or source          |
|--------------|------------------------------------------------|-------------------------------|----------------------------|
| `label`      | text                                           | `req` |                            |
| `kind`       | enum llm_key\|cloud_key\|git_token\|deploy_key | `req` |                            |
| `ciphertext` | bytes                                          | `sys` | Never returned by the API. |
| `expires_at` | time                                           | `opt` |                            |

`work_items` — One unit of queued work. Global so every orchestrator replica can claim across projects.

| Property           | Type                                                                                     | Rule                           | Default or source                                            |
|--------------------|------------------------------------------------------------------------------------------|--------------------------------|--------------------------------------------------------------|
| `project`          | ref project                                                                              | `req`  |                                                              |
| `title`            | text                                                                                     | `req`  |                                                              |
| `state`            | enum queued\|claimed\|negotiating\|in_progress\|in_review\|accepted\|rejected\|withdrawn | `fill` | queued                                                       |
| `priority`         | number                                                                                   | `fill` | Score from the decision model; static rules if none.         |
| `intent`           | list of node refs                                                                        | `fill` | Empty until declared; also written as intends_changes edges. |
| `claimed_by`       | ref agent                                                                                | `sys`  | Set by the claim-and-lease protocol.                         |
| `lease_expires_at` | time                                                                                     | `sys`  | Extended by heartbeat, default 30 s.                         |
| `plan`             | text                                                                                     | `opt`  |                                                              |
| `change_log`       | text                                                                                     | `opt`  |                                                              |
| `review_findings`  | list                                                                                     | `opt`  |                                                              |
| `test_results`     | list                                                                                     | `opt`  |                                                              |

`audit_log` — One audited action. Append-only.

| Property       | Type        | Rule                          | Default or source                               |
|----------------|-------------|-------------------------------|-------------------------------------------------|
| `actor`        | ref         | `sys` |                                                 |
| `on_behalf_of` | ref         | `sys` | Set when a remote agent acts for a user or org. |
| `project`      | ref project | `sys` |                                                 |
| `action`       | text        | `sys` |                                                 |
| `target`       | ref         | `sys` |                                                 |
| `at`           | time        | `sys` |                                                 |

#### Intent and conversation (project-scoped)

`philosophy` — The project's philosophy document, one per project.

| Property  | Type | Rule                          | Default or source |
|-----------|------|-------------------------------|-------------------|
| `text`    | text | `req` |                   |
| `history` | list | `sys` | Earlier texts.    |

`requirements` — A requirement. Content lives in its versions.

| Property | Type                                            | Rule                           | Default or source |
|----------|-------------------------------------------------|--------------------------------|-------------------|
| `title`  | text                                            | `req`  |                   |
| `kind`   | enum business\|technical\|decision\|performance | `fill` | technical         |
| `tags`   | list of text                                    | `opt`  | Display grouping. |
| `state`  | enum proposed\|accepted\|retired                | `fill` | proposed          |

`requirement_versions` — One immutable revision of a requirement.

| Property       | Type                                | Rule                           | Default or source           |
|----------------|-------------------------------------|--------------------------------|-----------------------------|
| `text`         | text                                | `req`  |                             |
| `rationale`    | text                                | `opt`  | Used when kind is decision. |
| `alternatives` | text                                | `opt`  | Used when kind is decision. |
| `state`        | enum candidate\|accepted\|discarded | `fill` | candidate                   |
| `work_item`    | ref                                 | `sys`  |                             |

`use_cases` — A user-testable scenario.

| Property | Type                      | Rule                           | Default or source |
|----------|---------------------------|--------------------------------|-------------------|
| `title`  | text                      | `req`  |                   |
| `steps`  | text                      | `req`  |                   |
| `state`  | enum draft\|live\|retired | `fill` | draft             |

`agents` — An internal agent type for this project.

| Property          | Type | Rule                          | Default or source                                     |
|-------------------|------|-------------------------------|-------------------------------------------------------|
| `name`            | text | `req` | For example coding agent.                             |
| `start_prompt`    | text | `req` | The start-up prompt.                                  |
| `allowed_actions` | list | `req` | What the agent may do.                                |
| `model`           | text | `inh` | Project, then organization, then user model settings. |

`agent_chats` — A conversation thread between agents, or between a human and agents.

| Property | Type                | Rule                           | Default or source |
|----------|---------------------|--------------------------------|-------------------|
| `topic`  | text                | `opt`  |                   |
| `state`  | enum open\|resolved | `fill` | open              |

`agent_chat_msgs` — One message in a thread. Immutable.

| Property | Type | Rule                          | Default or source |
|----------|------|-------------------------------|-------------------|
| `text`   | text | `req` |                   |
| `at`     | time | `sys` |                   |

#### C4 and code nodes (unversioned anchors)

`contexts` — A C4 context. Presentation and lifecycle only; content lives in versions.

| Property      | Type                 | Rule                           | Default or source     |
|---------------|----------------------|--------------------------------|-----------------------|
| `name`        | text                 | `req`  |                       |
| `description` | text                 | `opt`  |                       |
| `color`       | color                | `inh`  | Project, then global. |
| `state`       | enum active\|retired | `fill` | active                |

`containers` — A C4 container.

| Property      | Type                 | Rule                           | Default or source |
|---------------|----------------------|--------------------------------|-------------------|
| `name`        | text                 | `req`  |                   |
| `description` | text                 | `opt`  |                   |
| `color`       | color                | `inh`  | Parent context.   |
| `state`       | enum active\|retired | `fill` | active            |

`components` — A C4 component.

| Property        | Type                       | Rule                           | Default or source                                             |
|-----------------|----------------------------|--------------------------------|---------------------------------------------------------------|
| `name`          | text                       | `req`  |                                                               |
| `description`   | text                       | `opt`  |                                                               |
| `color`         | color                      | `inh`  | Parent container.                                             |
| `language`      | enum                       | `inh`  | Parent container's default language.                          |
| `build_targets` | list of deploy target refs | `inh`  | Parent container's targets. Empty for interpreted components. |
| `state`         | enum active\|retired       | `fill` | active                                                        |

`code` — A function, class, trait or enum.

| Property      | Type                              | Rule                           | Default or source  |
|---------------|-----------------------------------|--------------------------------|--------------------|
| `name`        | text                              | `req`  |                    |
| `kind`        | enum function\|class\|trait\|enum | `req`  |                    |
| `language`    | enum                              | `inh`  | Parent component.  |
| `public_name` | text                              | `opt`  | Render projection. |
| `namespace`   | text                              | `opt`  |                    |
| `state`       | enum active\|retired              | `fill` | active             |

`tests` — An unversioned test.

| Property | Type                                               | Rule                           | Default or source |
|----------|----------------------------------------------------|--------------------------------|-------------------|
| `name`   | text                                               | `req`  |                   |
| `level`  | enum unit\|component\|container\|context\|use_case | `req`  |                   |
| `state`  | enum active\|retired                               | `fill` | active            |

#### Documentation (project-scoped)

`docs` — A document: user documentation for a node, a release or the whole project. Content lives in its versions.

| Property | Type                      | Rule   | Default or source                                                 |
|----------|---------------------------|--------|-------------------------------------------------------------------|
| `kind`   | enum readme\|node_doc\|release_doc | `req`  | readme for the project, release_doc for a release, node_doc otherwise. |
| `title`  | text                      | `fill` | Copied from the thing it documents.                               |
| `state`  | enum active\|retired      | `fill` | active                                                            |

`doc_versions` — One immutable revision of a document.

| Property          | Type        | Rule  | Default or source                                                      |
|-------------------|-------------|-------|------------------------------------------------------------------------|
| `body`            | markdown    | `req` | Brief by default.                                                      |
| `written_against` | ref version | `sys` | The exact version of the documented node it was written from.          |
| `written_by`      | ref agent   | `sys` | The documentation agent, a coding agent, or a human.                   |
| `content_hash`    | hash        | `sys` | Key.                                                                   |

A document is stale when the documented node's current version is not the one it was written against. Staleness is computed, not stored.

#### Versions and releases

`releases` — A release of a project: a manifest of exact node versions. Replaces the repo's project_versions.

| Property         | Type              | Rule                           | Default or source                                                               |
|------------------|-------------------|--------------------------------|---------------------------------------------------------------------------------|
| `name`           | text              | `opt`  | A human name.                                                                   |
| `major`          | integer           | `fill` | Previous release's major.                                                       |
| `minor`          | integer           | `fill` | Previous release's minor.                                                       |
| `patch`          | integer           | `fill` | Previous release's patch plus one.                                              |
| `prerelease`     | text              | `opt`  | Such as beta.1. Orders before the plain number.                                 |
| `build_metadata` | text              | `opt`  | Such as win. Ignored when ordering.                                             |
| `label`          | text              | `sys`  | Computed: major.minor.patch, plus prerelease and build metadata.                |
| `root_hash`      | hash              | `sys`  | Merkle-style hash of everything in the release.                                 |
| `state`          | enum open\|frozen | `fill` | open. An open release whose tests have not all passed is the candidate release. |
| `frozen_at`      | time              | `sys`  | Set on the first deployment beyond the lowest environment.                      |

`context_versions · container_versions · component_versions` — An immutable C4 version: its definition plus the exact child versions it holds.

| Property       | Type     | Rule                          | Default or source                           |
|----------------|----------|-------------------------------|---------------------------------------------|
| `definition`   | document | `req` |                                             |
| `content_hash` | hash     | `sys` | Hash of the definition.                     |
| `tree_hash`    | hash     | `sys` | Also covers the sorted ids of the children. |
| `work_item`    | ref      | `sys` |                                             |

`code_versions` — An immutable code version.

| Property       | Type     | Rule                          | Default or source               |
|----------------|----------|-------------------------------|---------------------------------|
| `signature`    | text     | `req` |                                 |
| `body`         | text     | `req` |                                 |
| `attributes`   | document | `opt` |                                 |
| `content_hash` | hash     | `sys` | Key. Hash of canonical content. |
| `work_item`    | ref      | `sys` |                                 |

`test_versions` — An immutable test version.

| Property       | Type | Rule                          | Default or source |
|----------------|------|-------------------------------|-------------------|
| `body`         | text | `req` |                   |
| `content_hash` | hash | `sys` | Key.              |
| `work_item`    | ref  | `sys` |                   |

#### Build, test and deploy

`builds` — A build artifact, keyed by closure hash. Bytes live in object storage.

| Property       | Type    | Rule                          | Default or source                                                        |
|----------------|---------|-------------------------------|--------------------------------------------------------------------------|
| `closure_hash` | hash    | `sys` | Key.                                                                     |
| `platform`     | text    | `opt` | Set when the component has build targets, such as macos, linux, windows. |
| `object_ref`   | text    | `sys` |                                                                          |
| `size_bytes`   | integer | `sys` |                                                                          |

`test_logs` — One test execution or ad-hoc run, and its result.

| Property      | Type                       | Rule                          | Default or source |
|---------------|----------------------------|-------------------------------|-------------------|
| `kind`        | enum test\|run             | `req` |                   |
| `platform`    | text                       | `opt` | The operating system the test ran on. Required when the component has build targets. |
| `status`      | enum passed\|failed\|error | `sys` |                   |
| `output`      | text                       | `sys` |                   |
| `duration_ms` | integer                    | `sys` |                   |
| `ran_at`      | time                       | `sys` |                   |

`container_images` — An image used to test, build or deploy.

| Property  | Type                     | Rule                          | Default or source      |
|-----------|--------------------------|-------------------------------|------------------------|
| `name`    | text                     | `req` | For example test_rust. |
| `image`   | text                     | `req` |                        |
| `purpose` | enum test\|build\|deploy | `req` |                        |

`schedules` — A recurring job: test cadence, backup, Git export.

| Property        | Type                                 | Rule                           | Default or source                       |
|-----------------|--------------------------------------|--------------------------------|-----------------------------------------|
| `kind`          | enum test\|backup\|git_export\|sweep | `req`  |                                         |
| `every_minutes` | integer                              | `req`  | Git export: multiple of 15, minimum 15. |
| `enabled`       | boolean                              | `fill` | true                                    |

`environments` — A stage of the promotion ladder.

| Property            | Type    | Rule                           | Default or source                 |
|---------------------|---------|--------------------------------|-----------------------------------|
| `name`              | text    | `req`  | dev, test, qa, pre-prod, prod.    |
| `rank`              | integer | `req`  | Order in the ladder.              |
| `requires_approval` | boolean | `fill` | false, except the step into prod. |

`deploy_targets` — A logical place code runs.

| Property   | Type | Rule                          | Default or source                                |
|------------|------|-------------------------------|--------------------------------------------------|
| `name`     | text | `req` | For example aws.                                 |
| `platform` | text | `opt` | Operating system, when the target is a platform. |

`deployers` — The setup for one deploy target in one environment.

| Property   | Type | Rule                          | Default or source |
|------------|------|-------------------------------|-------------------|
| `endpoint` | text | `req` |                   |
| `image`    | ref  | `req` |                   |
| `secret`   | ref  | `opt` |                   |

`deployments` — One deployment of a release into an environment. Retryable.

| Property      | Type                                                        | Rule                           | Default or source |
|---------------|-------------------------------------------------------------|--------------------------------|-------------------|
| `state`       | enum pending\|awaiting_approval\|running\|succeeded\|failed | `fill` | pending           |
| `attempts`    | integer                                                     | `fill` | 0                 |
| `approved_by` | ref                                                         | `opt`  |                   |
| `approved_at` | time                                                        | `opt`  |                   |

`deploy_logs` — One step or attempt of a deployment. Immutable.

| Property | Type | Rule                          | Default or source |
|----------|------|-------------------------------|-------------------|
| `step`   | text | `sys` |                   |
| `status` | text | `sys` |                   |
| `output` | text | `sys` |                   |
| `at`     | time | `sys` |                   |

#### Edges

Edges are labeled and carry properties. Every edge also has `project`, `created_at` and `created_by`.

**Hubs**

| Edge         | From → to                                                              | Card. | Properties | Meaning                                                                                      |
|--------------|------------------------------------------------------------------------|-------|------------|----------------------------------------------------------------------------------------------|
| `has_hub`    | cluster → hubs; hubs → hubs of the same kind                           | 1:M   | —          | The top hub of each kind hangs from the cluster. A hub may have child hubs of the same kind, for organization. |
| `has_member` | hubs → orgs \| users \| remote_agents \| projects \| work_items \| audit_log | 1:M   | —          | The singular node belongs to this hub. A singular node belongs to exactly one hub of its kind. |

**Identity and access**

| Edge         | From → to                                                         | Card. | Properties                         | Meaning                                              |
|--------------|-------------------------------------------------------------------|-------|------------------------------------|------------------------------------------------------|
| `works_with` | users → orgs                                                      | M:M   | role: member \| admin              | The user belongs to the org.                         |
| `acts_for`   | remote_agents → users \| orgs                                     | M:M   | —                                  | The remote agent works on behalf of the user or org. |
| `has_access` | users \| orgs → projects                                          | M:M   | permission: read \| write \| admin | Access, separate from ownership.                     |
| `secures`    | secrets → orgs \| users \| projects \| remote_agents \| deployers | 1:M   | —                                  | The secret is that holder's credential.              |

**Project structure**

| Edge          | From → to                                                                                                                                         | Card. | Properties                                           | Meaning                                                                                 |
|---------------|---------------------------------------------------------------------------------------------------------------------------------------------------|-------|------------------------------------------------------|-----------------------------------------------------------------------------------------|
| `owns`        | projects → philosophy \| requirements \| use_cases \| agents \| agent_chats \| container_images \| schedules \| environments \| deploy_targets    | 1:M   | —                                                    | Top-level membership.                                                                   |
| `contains`    | projects → contexts → containers → components → code; contexts \| containers \| components → tests                                                | 1:M   | —                                                    | The unversioned C4 hierarchy. This is the parent path that inherited properties follow. |
| `contains`    | releases → context_versions → container_versions → component_versions → code_versions; context \| container \| component versions → test_versions | 1:M   | —                                                    | The version tree. Written once when a version is created.                               |
| `has_version` | contexts \| containers \| components \| code \| tests \| requirements → their version collections                                                 | 1:M   | state: candidate \| accepted \| discarded; work_item | A node's versions.                                                                      |
| `has_release` | projects → releases                                                                                                                               | 1:M   | —                                                    | A project's releases.                                                                   |
| `based_on`    | releases → releases                                                                                                                               | M:1   | —                                                    | A release started from another: the next one, or a hotfix of a frozen one.              |

**Code relationships (unversioned nodes)**

| Edge          | From → to                                            | Card. | Properties                | Meaning                                        |
|---------------|------------------------------------------------------|-------|---------------------------|------------------------------------------------|
| `calls`       | code → code                                          | M:M   | pinned_version (optional) |                                                |
| `depends_on`  | code → code                                          | M:M   | pinned_version (optional) | Types, traits and other non-call dependencies. |
| `member_of`   | code → code                                          | M:1   | —                         | A method belongs to its class.                 |
| `binds_to`    | code → code                                          | M:1   | —                         | A wrapper binds a symbol in another language.  |
| `tested_with` | code \| components \| containers \| contexts → tests | M:M   | —                         | The node is exercised by the test.             |

**Intent**

| Edge          | From → to                                                               | Card. | Properties | Meaning                                                                      |
|---------------|-------------------------------------------------------------------------|-------|------------|------------------------------------------------------------------------------|
| `applies_to`  | requirements → projects \| contexts \| containers \| components \| code | M:M   | —          | The requirement is attached at that level and inherited by everything below. |
| `verified_by` | requirements \| use_cases → tests                                       | M:M   | —          | The test proves the requirement or use case.                                 |
| `relates_to`  | use_cases → requirements                                                | M:M   | —          | Requirements a use case exercises.                                           |

**Documentation**

| Edge         | From → to                                                                                                    | Card. | Properties | Meaning                                                                            |
|--------------|--------------------------------------------------------------------------------------------------------------|-------|------------|------------------------------------------------------------------------------------|
| `documents`  | docs → projects \| releases \| contexts \| containers \| components \| code                                 | M:1   | —          | The document describes that node. A node has at most one active document.          |
| `summarizes` | docs → docs                                                                                                  | M:M   | —          | A parent document is built from its children's documents, not from rereading code. |
| `has_version`| docs → doc_versions                                                                                          | 1:M   | state      | A document's revisions.                                                            |

**Agents, conversation and work**

| Edge              | From → to                                                                     | Card. | Properties | Meaning                                                           |
|-------------------|-------------------------------------------------------------------------------|-------|------------|-------------------------------------------------------------------|
| `has_message`     | agent_chats → agent_chat_msgs                                                 | 1:M   | —          |                                                                   |
| `authored`        | agents \| users \| remote_agents → agent_chat_msgs                            | 1:M   | —          |                                                                   |
| `refers_to`       | agent_chat_msgs → any project node \| work_items                              | M:M   | —          | A context pointer the author chose.                               |
| `has_work_item`   | releases → work_items                                                         | 1:M   | —          | The open release the work's accepted changes go into.             |
| `intends_changes` | work_items → contexts \| containers \| components \| code \| tests            | M:M   | —          | Declared intent. Overlap and negotiation are computed from these. |
| `targets`         | schedules → projects \| contexts \| containers \| components \| code \| tests | M:1   | —          | What the schedule acts on.                                        |

**Build, test and deploy**

| Edge             | From → to                                                                           | Card. | Properties | Meaning                                                            |
|------------------|-------------------------------------------------------------------------------------|-------|------------|--------------------------------------------------------------------|
| `build_of`       | builds → code_versions \| component_versions \| container_versions \| test_versions | M:M   | —          | The versions a build was made from.                                |
| `built_for`      | builds → deploy_targets                                                             | M:1   | —          | The target the build is for.                                       |
| `logs_to`        | test_versions \| builds → test_logs; deployments → deploy_logs                      | 1:M   | —          | Where results are written.                                         |
| `deployed_to`    | context \| container \| component \| code versions → deploy_targets                 | M:1   | —          | Versions that name their target. Others use the project's default. |
| `has_deployment` | releases \| environments → deployments                                              | 1:M   | —          | Which release, and which environment.                              |
| `uses`           | deployments → deployers                                                             | M:M   | —          |                                                                    |
| `has_deployer`   | environments \| deploy_targets → deployers                                          | 1:M   | —          | A deployer is exactly one environment and target pair.             |
| `runs`           | deployers → container_images                                                        | M:1   | —          | The image that performs the deploy.                                |

### A10.4 Hubs: plural and singular nodes

The ontology follows one pattern throughout: a plural node (a hub) with many singular nodes under it. Orgs holds many org nodes, users holds many user nodes, and so on. This keeps key nodes, above all the cluster, from being drowned in edges when there are hundreds of users: singular nodes connect to their hub, not to the cluster.

- **N-14** The hubs are `orgs`, `users`, `remote_agents`, `projects`, `work_queue` and `audit_logs`. Each is a document in the `hubs` collection with a `kind`. The singular nodes stay in their own collections (`orgs`, `users`, `remote_agents`, `projects`, `work_items`, `audit_log`) and connect to a hub through `has_member`. The singular node is the thing itself; the hub is the group.
- **N-15** The top hub of each kind hangs from the cluster (`has_hub`). Every singular node belongs to exactly one hub of its kind. If none is named when it is created, it joins the top hub.
- **N-16** A hub can have child hubs of the same kind, only for organization. Example: the top `users` hub has child hubs named sales, marketing and support. Each is still of kind `users`, with a different name, and each holds its own user nodes. A child hub inherits from its parent hub.
- **N-17** A hub carries `defaults`: values for the `inh` properties of its member kind. A missing property on a singular node is looked up in its hub, then the parent hubs, then the cluster (N-5). So a sales user without a time zone gets the sales hub's, and if that has none, the top users hub's, and if that has none, the cluster's. Inherited, not copied: change the hub and every member that never set its own value changes with it.
- **N-18** Only properties with the `inh` rule can appear in a hub's `defaults`, and the values are checked against the member kind's ontology. A hub has properties that a singular node does not (`defaults`, `member_count`, `kind`).
- **N-19** The `work_queue` and `audit_logs` hubs hold very many members. They follow the same pattern, but membership is never walked by traversal: reads of work items and audit entries are indexed queries on their collections, and the UI never expands those hubs in full. `member_count` is a maintained counter.
- **N-20** The other singular nodes (contexts, requirements, agents and so on) belong to a project and hang from the project node, as before. The project node is the hub of its own contents.

- **N-22** (owner's clarification, 2026-12-10) The pattern is `nouns` --1:M--> `noun`, and the ontology must show it explicitly. One `users` hub node contains many `user` nodes; one `projects` hub node contains many `project` nodes; likewise `orgs` → `org`, `remote_agents` → `remote_agent`, `work_queue` → `work_item`, `audit_logs` → `audit_log`. The plural name is the hub (a node in `hubs`); the singular name is the type of each member node. The plural headings in the A10.2 tables (`projects`, `users`, and so on) are the ArangoDB collection names that store the singular nodes, not the names of the node types. The stored ontology, `docs/ontology.md`, the API and MCP ontology output and the UI must present each of these as two things joined by `has_member`: the plural hub node and the singular member type, with the 1:M cardinality stated. *Build agent's reading, to be corrected if wrong:* every node type in the stored ontology carries both a singular type label (`user`, `project`, `requirement`, `context`) and its plural collection name, and the singular label is what people and agents see as the node's type. Hub nodes exist only for the six kinds in N-14; for project-scoped types the project node is the hub (N-20), so the same pattern reads `project` --1:M--> `requirement`, `context`, and so on. The owner's drawing, `docs/img/ontology-drawing-2026-11.png`, shows the pattern and the singular type names (`org`, `user`, `project`, `requirement`, `context`, `code_version`, and so on). It is slightly out of date: where it differs from this document, this document wins (`project_version` is now `release` with `has_release`, the `projects` hub and the `docs` nodes are not drawn, and its `work_items` box is the singular `work_item`).

### A10.3 Where this differs from the repo

- **N-9** The repo's `project_versions` is renamed `releases`, with `has_release` in place of `has_version` for projects. This matches the wording decided in 3.6: a version belongs to a node, a release belongs to a project.
- **N-10** New on releases: the `major`, `minor` and `patch` fields with `prerelease` and `build_metadata`, the computed `label`, and `root_hash`.
- **N-11** New: the inheritance rule (N-5) and the properties that use it, such as `color`, `language` and `build_targets`; `platform` on builds; `build_targets` on components for H-28.
- **N-12** The repo calls an unfrozen release "open". This spec calls an open release whose tests have not all passed a candidate release. They are treated as the same state.
- **N-13** Property lists and defaults on every node, and the ontology stored in the graph, are new here. The repo lists collections and edges, with properties only in places.
- **N-21** The repo (D-056) made the collection itself the hub and dropped the hub nodes from the drawing. This spec restores them as real nodes in a `hubs` collection, as in the Nov 25 drawing, so that defaults can live on them and nested groups are possible. Reconcile with D-056 and record the decision.

## A11. Documentation

Each project gets user documentation that is part of the graph, in the same way GitHub shows a README on a repository's front page.

- **DOC-1** Documentation is its own node type, `docs`, with an edge (`documents`) to whatever it describes: a project, a release, a context, a container, a component or a code node. A document is not stored on an edge, because an edge cannot carry its own edges, a document needs its own history, and a document is content with an author and permissions.
- **DOC-2** The **project document** is the project's README and its front page in the UI. It holds the intention, the structure and the high-level architecture, the things that rarely change while work goes on underneath. It is drawn mostly from the philosophy document.
- **DOC-3** A **release document** is created when a release is built. It is a summary of what was done and an aggregation of the documents of everything the release contains, down to the configured depth. It is frozen with its release, so every release keeps its own documentation, and all of them can be browsed.
- **DOC-4** **Node documents** are brief: what the node does. A node's document records the exact version it was written against (`written_against`), so a new version of the node makes the document stale.
- **DOC-5** A **documentation agent** is one of the default agents. It uses a lightweight, cheap model, and it reads one node at a time, writes or updates that node's document, and moves on. It runs after a work item's tests pass, and picks up only stale nodes. Node documents are always written by this separate agent, never by the coding agent. It reads the code cold, so unclear code shows up as unclear documentation, and the coding agent spends no expensive tokens on prose. The coding agent still records its change log on the work item, and the documentation agent uses it as the reason for the change. The cost is a short delay before a document is current. (Decided.)
- **DOC-6** Roll-up works upward from the child documents through `summarizes` edges, so a container's document is built from its components' documents, and a release document from its contexts, without rereading code.
- **DOC-7** Documentation depth is a layered setting (user, organization, project). Not every function needs a document. The default is components (decided): every context, container and component gets a document, and code nodes do not. The user can go deeper or stay higher.
- **DOC-8** Documentation is a role in the Hosted Agents module (A6), run by Kodehub. In Local, and in Hosted where the customer runs their own agents, the customer's own agents, on their own models, write documents through the API under the same ontology rules, and can use Kodehub's public documentation agent profile (C-5). The project document and release documents are shown in every offering.
- **DOC-9** The UI shows the project document as the project front page, release documents per release, and node documents in an overlay (Part C, C6). The project document must render fast: it is read by key from its current revision, not found by walking the graph, and its rendered form is cached.
- **DOC-10** Document bodies are Markdown, extended only as described in A11.1. They are exported with the GitHub sync as a README in each folder (A4.3).

### A11.1 Format and loading

- **DOC-11** Documents are stored as Markdown. It is cheap for agents to write, easy for humans to edit, and it syncs to GitHub as a README without conversion. Tables are plain Markdown tables. Diagrams are fenced blocks (for example Mermaid) that the UI draws. Images are references to files in object storage. Raw HTML is not allowed, or only a small fixed list of safe tags, with iframes, scripts, styles and event handlers always stripped.
- **DOC-12** One small extension: a **child directive** that names a child document. The UI draws it as an accordion, and loads and renders the child document only when the user opens it. Nothing below the opened level is fetched. The user can also open a child as its own page.
- **DOC-13** A parent document references its children and never copies them. A change deep in the tree therefore never makes the project document stale, and no one has to keep a large parent document up to date.
- **DOC-14** The list of children comes from the graph's child edges (`contains`), not from text typed into the parent, so adding a context needs no edit to the project document. A parent's own Markdown holds only its own description and a place where its children appear.
- **DOC-15** An open release and the live project page follow the latest revision of each child. A frozen release document pins the exact revision of each child, so it cannot drift.
- **DOC-16** The "explore the code" entry on the project page lists the contexts, then their containers, then components, each opened on demand. This works at any size because only the opened level is read.

## A12. Open questions

1.  Release model. Not a decision: the repo's existing releases (doc 06, `project_versions`) are renamed and extended to match H-17, H-28 and H-29 (labels, root hash, build targets, candidate releases). Claude Code does it in Part B and logs each choice in `docs/decisions.md`.
2.  Pricing: the core fee, the markup (20% is an example), and the free limit for Local (A9).
3.  The Local license limit: how many projects or nodes are free, and the price beyond.
4.  Federation, discovery, and whether any free hosted offering for public projects exists (A9).
5.  The agent marketplace (F-9), later.

---

# Part B. Releases and versions prompt

Apply this change to the Kodehub data model and code. Read `docs/ontology.md` and this document's sections A3.6, A4.2 and A10 first. Audit the current code, keep the system running at each step, and record every decision you make in `docs/decisions.md`.

## B1. Words

- A **version** belongs to a node: any node in the graph can have many immutable versions (`code_versions`, `component_versions`, and so on).
- A **release** belongs to a project: it is the full, immutable snapshot of the project's tree. The repo's `project_versions` collection is renamed `releases`, and `has_version` from a project becomes `has_release`. Update code, docs and the UI wording to match.
- A release that is still being built, before all its tests pass, is a **candidate release**. This is the same state the repo calls "open".

## B2. What the repo already does (keep it)

- Identity nodes are stable and unversioned. Their content lives in immutable version nodes.
- Every C4 version lists all of its child versions through `contains` edges written once at creation.
- Changing code writes the new code version, then one new version per ancestor level, then moves the open release's `contains` edge, in one ArangoDB transaction with a compare-and-set.
- Reading a release is one walk down from its root. Cost does not depend on how many releases exist.
- A hotfix is a new release `based_on` a frozen one.

## B3. One stream, no branches

- There are no named lines such as main or release-2, and no pointers to them. There is one stream of work and releases are fixed marks on it. Do not add branch or line collections.
- If an old release ever needs a security fix while the stream moves on, a second head may be added later. The immutable design keeps that cheap. Do not build it now.
- Merging streams is out of scope.

## B4. Changes to make

5. **Rename** `project_versions` to `releases` and the related edges, indexes, queries, API routes, docs and UI text. Provide a migration for existing data.
6. **Release label.** Add `major`, `minor`, `patch` (integers), optional `prerelease` and `build_metadata` (text), and a computed `label`. Follow semantic versioning: numeric segments compare as numbers (1.2.10 after 1.2.9), other segments compare alphabetically, a pre-release orders before the plain number, and build metadata such as `+win` is ignored when ordering. Major, minor and patch are required for now.
7. **Defaults.** If a new release has no patch number, fill it with the previous release's patch plus one and save it. Do the same for major and minor from the previous release. Saved defaults are computed once and never change.
8. **Root hash.** Add `root_hash` to every release, as its own field and not part of the label: a Merkle-style hash over everything in the release, so anyone can verify what they received. Reuse the existing `tree_hash` and `closure_hash` where they fit, and record how you did it.
9. **Candidate and frozen.** Keep `open` and `frozen` as stored states. A release is a candidate release while open and not all of its tests have passed. Reconcile the version states (candidate, live, retired, discarded) in the spec with this model and record the decision.
10. **Platforms are build targets.** A release is one snapshot with one number. Build targets such as macOS, Linux and Windows produce one artifact each. A compiled component declares its targets (`build_targets`, inherited from its container if not set); interpreted components need none. A release is complete only when every declared target builds and passes its tests. Add `platform` to `builds`.
11. **Concurrency.** Writing a new ancestor chain and moving the open release's edge stay one atomic ArangoDB transaction with a compare-and-set.
12. **Git sync hook.** A later task will sync to GitHub when a release is complete. Make sure a release exposes what that needs: its label, its state, and whether all tests and use cases passed. Do not build the sync here.

## B5. Acceptance checks

- No `project_versions` collection remains; `releases` and `has_release` are used everywhere.
- Labels sort correctly: 1.2.9 < 1.2.10, 1.2.3a < 1.2.3b, 1.2.3-beta.1 < 1.2.3, and `1.2.3+win` equals `1.2.3` for ordering.
- Creating a release without a patch number saves the previous patch plus one.
- Every release has a `root_hash`, and changing one code node changes the root hash of the next release and no earlier one.
- Reading release N costs the same regardless of how many releases exist.
- Changing one code node writes one new version per ancestor level plus the edges to their children, and nothing else.
- Requirements, locks and intents still attach to identity nodes and survive across versions.

---

# Part C. UI feedback guide

This part turns a review of a new Kodehub build into changes Claude Code can make. It layers on the existing code. The existing graph rendering stays. Item names are the labels the product owner read aloud, so confirm each against the real UI during the audit.

## Ground rules

- Audit first: for each item, find the code that owns it, say whether it matches the feedback, then change it in small steps.
- Where a label was not understood, the fix is an explanation (a help icon), not deletion, unless the feedback says remove.
- Where this part conflicts with the v0.1 spec, this part wins. Conflicts are listed at the end.
- Prefer fewer clicks, information inside the graph, and overlays over forms, side panels and extra tabs.

## C1. Settings tab fixes

- **C1.1 Password manager prompt.** Opening Settings triggers the browser's password manager, probably from a credential field or another box that looks like a password. Find the field and stop it: use `autocomplete="off"` or `"new-password"` on secret fields, avoid `type=password` unless it is a real secret, and give inputs distinct names. Done when Chrome and Safari show no prompt on opening Settings.
- **C1.2 Remove "How engaged do you want to be?"** This is the selector with context, container, plan, plans and none. Delete it from the UI and stop reading it. New rule: anything a human has not defined on the design graph is fair game for agents once planning or coding starts.
- **C1.3 Agent backend.** The options are Claude Code, API and Recorded. Claude Code and API are clear. Recorded is not. Explain it in its help text (the README describes it as a demo replay that needs no credentials, so verify that), or hide it behind a demo or dev mode.
- **C1.4 Rework label.** Change the label to "Rework cycles before escalating to an architect agent".
- **C1.5 Help icons everywhere.** Add a very small question-mark icon to every setting, opening a short explanation: what it does, what the default is, what turning it on or off changes, and when to change it. Example: "Require a blind code review before promotion" must explain what a blind review is, how it works and what it costs, because seven words are not enough to decide.
- **C1.6 Agent concurrency caps and Test cadence.** Both are raw JSON strings today. Replace each with a dynamic list of rows the user can add and remove. Agent caps: an agent type (choose from the defined agent types, including custom ones) plus a number. Test cadence: a level (code, component, container, context, project) plus an interval with a unit. Validate input, and keep the stored shape compatible with what exists.
- **C1.7 "New project starts the kickoff chain."** This reads as: creating a project starts processing at once, which is considered dangerous. Make the default off. Creating a project must not start agents; the user starts the build explicitly. Add help text saying exactly what the kickoff chain does. If the setting already behaves this way, only the help text changes.

## C2. Two graphs: Design and Configuration

The Settings tab, the Releases tab and the Use Cases tab are folded into two graphs. The Design graph is what we are building. The Configuration graph is how we are building it.

- **C2.1 Rename Settings to Configuration**, shown as a labeled property graph rather than a long page of labels and values. The project is a node. Attached to it are agent type nodes, test schedule nodes, a backup node, and further nodes the user can add. Worker or test container nodes attach to a schedule, one node per allowed container if the cap is small, or one node standing for several.
- **C2.2 Move agent concurrency caps into the agent type nodes.** Today the caps sit apart from the Agent types section, with no reason for that. A cap is a property of the agent definition.
- **C2.3 Fold Releases into the Configuration graph.** *(Replaced by D-187: releases are on the Releases tab only.)* One project has many releases, and today the tab shows a single entry, "R1 current". Show releases as nodes attached to the project, using the model in Part B, and remove the separate tab.
- **C2.4 Fold Use Cases into the Design graph** as a node type, and remove the separate tab. Requirements also live on Design graph nodes (see C3).
- **C2.5 Editing.** Each node in either graph is edited in an overlay next to the node, not a side panel. Keep the existing graph rendering and the time slider.
- **C2.6 Rename the Map.** "Map" is the wrong name. Suggestions were project architecture, or project design and code, since the graph goes all the way down to the code. Use "Design" unless something better fits, keep the label in one constant so it is easy to change, and record the choice.

## C3. Design graph (the former Map)

The goal: create nodes and edges freely and intuitively, with as few clicks as possible, from a high-level design to something the build engine can start on.

- **C3.1 Context menu on nodes.** Right-click, control-click or two-finger click on a node opens a menu of what can be done to it: add a child (context gets a container, container gets a component, component gets code), add a test, add a requirement (business or technical), add a use case, and create an edge to another node. Clicking the requirement pill (business and technical counts) should also offer add requirement, so the pill and the menu do the same job.
- **C3.2 Requirements popup.** Today it opens on the left, which is not wanted, and it dumps the whole philosophy document in light gray italics under the node's requirements. Stop printing the philosophy text. Show a link labeled something like "Philosophy (used as tiebreaker)" that opens it separately. Open the requirements as an overlay next to the node, in line with the spec's rule against side panels (8.3).
- **C3.3 The "path of" pill.** A pill reading "path of: data survives the loss of a machine" was confusing, and may have been seen only because the graph is sparse. Do not redesign it. Add a tooltip saying what the pill means, and check that closing and reopening it behaves consistently.
- **C3.5 Who builds what.** The user builds the high-level design directly in the graph: contexts and containers, and anything else they choose to define. The planner and other agents build out everything below that. This matches C1.2: anything a human has not defined is fair game for agents. Check whether the graph builder already works this way, and keep it.
- **C3.4 Keep as is.** Find, auto layout by context and container, the time slider, the bottom status bar (environment, working state, Claude Code agent login), the buttons and the terminal.

## C4. Suggested order within Part C

13. Quick fixes: password manager prompt, remove the engagement selector, rework label, kickoff default off, philosophy text out of the requirements popup.
14. Help icons and the explanation text for every setting.
15. Replace the JSON fields with add-and-remove row editors.
16. Context menu and fast node and edge creation on the Design graph.
17. Merge Settings, Releases and Use Cases into the two graphs, then rename tabs.

## C5. Conflicts with the v0.1 spec and open questions

- **Kickoff chain.** Spec 14.2 starts the chain automatically when a project is created. This part makes it off by default and started by the user.
- **Human engagement.** Spec 4.5 and 11.2 mention a project setting for how engaged the human wants to be. This part removes it. The spec's rule that new contexts wait for human approval is not mentioned in the feedback, so keep it unless told otherwise.
- **Tabs.** Spec 8.4 lists separate screens for use cases and releases. This part folds them into the two graphs.
- **Names.** Confirm the new names for the Map and for Settings (Configuration), and record the choice in the repository.
- **Recorded backend.** Confirm what it does before deciding between a help text and hiding it.

## C6. Documentation in the UI

This is the UI side of section A11.

- **C6.1 Project page.** The first thing a user sees for a project is its project document (the README), rendered as a page. It is the front page, not a tab buried in settings. From it the user can reach the Design graph and the Configuration graph.
- **C6.2 Release documents.** The project page lists all releases, newest first, with their labels. Opening one shows its frozen release document. An open (candidate) release shows its document as it stands, marked as not final.
- **C6.3 Node documents.** Any node in the Design graph opens its document in an overlay next to the node, like requirements (C3.2). A stale document is marked as stale, with the version it was written against and the current version. A node with no document shows a plain empty state.
- **C6.4 Speed.** The project page must render fast, because it is the web's front door. Read the document directly by key from its current revision, without walking the graph. Cache rendered markdown and invalidate it when a new revision is written. Target: the project page is usable in under one second on a normal connection, and the markdown is rendered before any graph data has loaded. Check this with a test and record the measurement.
- **C6.5 Editing.** Humans can edit the project document and any node document in place (markdown with preview). A human edit writes a new revision with the human as author, and the documentation agent never overwrites it with a worse one: it proposes a new revision on top.
- **C6.8 Documentation button on nodes.** Every node that can have a document (context, container, component, and the project and release nodes) shows a small documentation button on the node itself. Clicking it opens the node's document in a popup next to the node, the same overlay as C6.3. The button is quiet when the document is current, shows a stale marker when it is stale, and is greyed when no document exists yet. Reading a node's documentation must take one click from the graph.
- **C6.9 Graph first.** The UI stays graph-centric: everything about a node, including its documentation, requirements, tests and edit controls, is reached by interacting with the node itself. No side windows, no extra tabs, and no panels that duplicate what the node's popups show. A new UI element needs a reason why it cannot live on a node.
- **C6.7 Child sections.** Child directives (DOC-12) render as accordions. Opening one fetches and renders only that child document, then shows it in place. A control also opens it as its own page. The initial page load fetches the project document only.
- **C6.6 Safety.** Rendering markdown must not run scripts: sanitize the output, and allow no iframes, scripts, styles or event handlers (DOC-11).

