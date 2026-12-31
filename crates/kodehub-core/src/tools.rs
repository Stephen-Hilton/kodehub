//! The graph API tool catalog. One definition drives the MCP server, the API agent backend and
//! documentation, so HTTP and MCP stay identical (doc 04 "Graph API").

use serde::Serialize;
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, Serialize)]
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    /// HTTP method and path template; `{x}` placeholders are filled from (and removed from) args.
    pub method: &'static str,
    pub path: &'static str,
    /// Safe for read-only agents.
    pub read_only: bool,
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

pub fn catalog() -> Vec<ToolDef> {
    let s = |d: &str| json!({"type": "string", "description": d});
    vec![
        ToolDef { name: "get_node", description: "Fetch one node by id (collection/key), e.g. code/verify_credentials or requirements/r1-generic-failure.",
            input_schema: obj(json!({"id": s("collection/key")}), &["id"]), method: "GET", path: "/api/node?id={id}", read_only: true },
        ToolDef { name: "get_ontology", description: "The ontology as stored in the graph: every node type (singular type name, plural collection, scope) and edge type (allowed from → to pairs, cardinality) with each property's type, rule (req, fill, inh, opt, sys) and default; and the six hubs, each a plural hub joined to its singular member type by has_member, 1:M.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/ontology", read_only: true },
        ToolDef { name: "get_inherited", description: "The inherited (inh) properties of a node of the open project (a context, container, component, code or test node), each with its value and where the value comes from: the node itself, a parent through contains, the project, a hub, the owner or the cluster.",
            input_schema: obj(json!({"id": s("collection/key")}), &["id"]), method: "GET", path: "/api/inherited?id={id}", read_only: true },
        ToolDef { name: "set_inherited", description: "Set an inherited property (such as color or language) on a node of the open project explicitly, or clear it by leaving `value` out, which restores inheritance. Only the node itself is written.",
            input_schema: obj(json!({"id": s("collection/key"), "property": s("the inherited property, such as color"), "value": {"description": "the explicit value; leave out to clear it"}}), &["id", "property"]),
            method: "PUT", path: "/api/inherited", read_only: false },
        ToolDef { name: "get_account_inherited", description: "The inherited properties of a user, remote agent, org or project (time_zone, rate_limit, color), each with its value and where it comes from: the node, its hub chain, the owner or the cluster.",
            input_schema: obj(json!({"id": s("users/<name>, remote_agents/<name>, orgs/<key> or projects/<id>")}), &["id"]), method: "GET", path: "/api/global/inherited?id={id}", read_only: true },
        ToolDef { name: "set_account_inherited", description: "Set an inherited property of a user, remote agent, org or project explicitly (a user's time_zone, a remote agent's rate_limit, an org's or project's color), or clear it by leaving `value` out.",
            input_schema: obj(json!({"id": s("users/<name>, remote_agents/<name>, orgs/<key> or projects/<id>"), "property": s("the inherited property"), "value": {"description": "the explicit value; leave out to clear it"}}), &["id", "property"]),
            method: "PUT", path: "/api/global/inherited", read_only: false },
        ToolDef { name: "get_build_targets", description: "The platforms a container or component is built for (H-28), with where the value comes from (itself or its container).",
            input_schema: obj(json!({"node": s("containers/<key> or components/<key>")}), &["node"]), method: "GET", path: "/api/build-targets?node={node}", read_only: true },
        ToolDef { name: "set_build_targets", description: "Declare the platforms a compiled container or component is built for: a list of linux, macos, windows. A release is complete only when every declared target passes. Leave `build_targets` out to inherit from the container again.",
            input_schema: obj(json!({"node": s("containers/<key> or components/<key>"), "build_targets": {"type": "array", "items": {"type": "string"}, "description": "platforms; leave out to inherit"}}), &["node"]),
            method: "PUT", path: "/api/build-targets", read_only: false },
        ToolDef { name: "list_hubs", description: "The cluster and its hubs: the six top hubs (orgs, users, remote_agents, projects, work_queue, audit_logs) and their child hubs, each with its parent, its defaults for inherited properties and its maintained member count.",
            input_schema: obj(json!({"kind": s("optional: only hubs of this kind")}), &[]), method: "GET", path: "/api/hubs?kind={kind}", read_only: true },
        ToolDef { name: "create_hub", description: "Create a child hub under a hub of the same kind (system admin only), such as a `sales` hub of users with its own defaults.",
            input_schema: obj(json!({"parent": s("the parent hub's key, such as users or users.sales"), "name": s("the new hub's name"), "description": s("optional"),
                                     "defaults": {"type": "object", "description": "optional values for the members' inherited properties"}}), &["parent", "name"]),
            method: "POST", path: "/api/hubs", read_only: false },
        ToolDef { name: "update_hub", description: "Change a hub's name, description or defaults (system admin only). `defaults` replaces the whole set: a key left out is a default removed.",
            input_schema: obj(json!({"hub": s("the hub's key"), "name": s("optional"), "description": s("optional"),
                                     "defaults": {"type": "object", "description": "optional: the complete set of defaults"}}), &["hub"]),
            method: "PATCH", path: "/api/hubs/{hub}", read_only: false },
        ToolDef { name: "list_hub_members", description: "The members of a hub of orgs, users, remote agents or projects (system admin only). The work queue and the audit log are never listed this way: read them by their own queries.",
            input_schema: obj(json!({"hub": s("the hub's key")}), &["hub"]), method: "GET", path: "/api/hubs/{hub}/members", read_only: true },
        ToolDef { name: "move_hub_member", description: "Move a node into another hub of its kind (system admin only). A node belongs to exactly one hub.",
            input_schema: obj(json!({"hub": s("the hub's key"), "member": s("the node's id, such as users/bob")}), &["hub", "member"]),
            method: "PUT", path: "/api/hubs/{hub}/members", read_only: false },
        ToolDef { name: "set_cluster_defaults", description: "Set the installation-wide defaults for inherited properties (system admin only): the end of every inheritance chain. Replaces the whole set.",
            input_schema: obj(json!({"defaults": {"type": "object", "description": "property name to default value, such as {\"time_zone\": \"UTC\"}"}}), &["defaults"]),
            method: "PUT", path: "/api/cluster/defaults", read_only: false },
        ToolDef { name: "query_nodes", description: "List documents in a collection, optionally filtered by exact field values. Collections (docs/ontology.md): philosophy, requirements, requirement_versions, use_cases, contexts, containers, components, code, tests, code_versions, test_versions, releases, environments, deployments, test_logs, builds, agents.",
            input_schema: obj(json!({"collection": s("collection name"), "filter": {"type": "object", "description": "field → exact value"}, "limit": {"type": "integer"}}), &["collection"]),
            method: "POST", path: "/api/query", read_only: true },
        ToolDef { name: "traverse", description: "Traverse the graph from a node. direction: outbound|inbound|any. edges: edge collection names (e.g. calls, depends_on, contains, applies_to, verified_by, tested_with); empty = all.",
            input_schema: obj(json!({"start": s("node id"), "direction": s("outbound|inbound|any"), "edges": {"type": "array", "items": {"type": "string"}}, "depth": {"type": "integer"}}), &["start"]),
            method: "POST", path: "/api/traverse", read_only: true },
        ToolDef { name: "get_symbol", description: "Code or test node detail: its version in the current release (signature, body), version history, requirements it serves, dependencies, tests.",
            input_schema: obj(json!({"key": s("code or test key, e.g. verify_credentials")}), &["key"]), method: "GET", path: "/api/symbols/{key}", read_only: true },
        ToolDef { name: "list_requirements", description: "All accepted requirements with their full anatomy, tags and coverage status.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/requirements", read_only: true },
        // Requirements are human-owned: agents propose changes through the orchestrator chat,
        // which a human must Apply. There are no direct requirement-editing tools (final #8).
        ToolDef { name: "create_decision", description: "Record a decision (a requirement of kind decision: title, choice, rationale, alternatives[], made_by) applying to the given node ids.",
            input_schema: obj(json!({"title": s("title"), "choice": s("what was chosen"), "rationale": s("why"), "alternatives": {"type": "array"}, "made_by": s("human or agent id"), "justifies": {"type": "array", "items": {"type": "string"}, "description": "node ids the decision applies to"}}), &["title", "choice", "rationale"]),
            method: "POST", path: "/api/decisions", read_only: false },
        ToolDef { name: "list_proposals", description: "Work-item proposals (the code changes in flight) with state, plan, proposed versions and findings. open=true leaves out accepted and rejected ones.",
            input_schema: obj(json!({"open": {"type": "boolean"}}), &[]), method: "GET", path: "/api/proposals?open={open}", read_only: true },
        ToolDef { name: "open_proposal", description: "Open a work item carrying a code-change proposal for some intent; requirement keys optional. Returns the proposal; its key is the work item key.",
            input_schema: obj(json!({"title": s("title"), "intent": s("what should change and why"), "requirements": {"type": "array", "items": {"type": "string"}}}), &["title"]),
            method: "POST", path: "/api/proposals", read_only: false },
        ToolDef { name: "get_proposal", description: "One work item's proposal.",
            input_schema: obj(json!({"work_item": s("work item key")}), &["work_item"]), method: "GET", path: "/api/work-items/{work_item}/proposal", read_only: true },
        ToolDef { name: "propose_version", description: "Propose a new version of a code or test node (or a new node) in a work item's proposal. Nothing changes in the release until the proposal is accepted.",
            input_schema: obj(json!({"work_item": s("work item key"), "symbol": s("existing code/test key, or omit for a new node"), "display_name": s("for new nodes"), "kind": s("function|class|enum|trait|test"), "language": s("rust|python"), "signature": s("name-free signature"), "body": s("body without braces/def line"), "attributes": {"type": "object"}, "component": s("component key for new nodes"), "verifies": {"type": "array", "items": {"type": "string"}}}), &["work_item", "signature", "body"]),
            method: "POST", path: "/api/work-items/{work_item}/proposal/versions", read_only: false },
        ToolDef { name: "propose_edge", description: "Propose an edge (calls, depends_on, member_of, binds_to, tested_with, verified_by) in a work item's proposal (applied on acceptance).",
            input_schema: obj(json!({"work_item": s("work item key"), "collection": s("edge collection"), "from": s("node id"), "to": s("node id")}), &["work_item", "collection", "from", "to"]),
            method: "POST", path: "/api/work-items/{work_item}/proposal/edges", read_only: false },
        ToolDef { name: "submit_review", description: "Submit review findings for a proposal (findings[] of {severity: blocking|major|minor|info, location, finding}). From the session that claimed the proposal's `review` work item (a project whose own agents review) it is the blind review that counts for acceptance, and it finishes that work item: no blocking or major finding passes the change on to its tests, otherwise it goes back for rework. From anyone else the findings are advisory: besides that, only the hub's own blind reviewer or a human in the app satisfies the acceptance review check.",
            input_schema: obj(json!({"work_item": s("work item key"), "findings": {"type": "array"}, "summary": s("summary")}), &["work_item", "findings"]),
            method: "POST", path: "/api/work-items/{work_item}/proposal/reviews", read_only: false },
        ToolDef { name: "accept_proposal", description: "Accept a ready proposal into its release, all or nothing (checks: no orphans introduced, affected tests pass, review passed, no unresolved blocking findings).",
            input_schema: obj(json!({"work_item": s("work item key")}), &["work_item"]), method: "POST", path: "/api/work-items/{work_item}/proposal/accept", read_only: false },
        ToolDef { name: "reject_proposal", description: "Reject a proposal.",
            input_schema: obj(json!({"work_item": s("work item key"), "reason": s("why")}), &["work_item"]), method: "POST", path: "/api/work-items/{work_item}/proposal/reject", read_only: false },
        ToolDef { name: "coverage", description: "Coverage: every requirement (or one) with pass/fail/at_risk/uncovered and the tests behind it, plus coverage per tag.",
            input_schema: obj(json!({"requirement": s("optional requirement key")}), &[]), method: "GET", path: "/api/coverage?requirement={requirement}", read_only: true },
        ToolDef { name: "orphans", description: "Code no requirement reaches.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/orphans", read_only: true },
        ToolDef { name: "impact", description: "Everything at risk if a code node changes: dependants, C4 nodes, tests, requirements, tags.",
            input_schema: obj(json!({"symbol": s("code key")}), &["symbol"]), method: "GET", path: "/api/impact/{symbol}", read_only: true },
        ToolDef { name: "duplicates", description: "Code whose versions in the current release share a content hash (merge candidates).",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/duplicates", read_only: true },
        ToolDef { name: "run_tests", description: "Run tests. scope: {kind: all} | {kind: requirement, id} | {kind: symbol, id} | {kind: tests, id: [..]}.",
            input_schema: obj(json!({"scope": {"type": "object"}, "force": {"type": "boolean"}}), &[]), method: "POST", path: "/api/tests/run", read_only: false },
        ToolDef { name: "run_now", description: "Run a function with JSON args in an environment (default: the open release). Instant on cache hit.",
            input_schema: obj(json!({"symbol": s("code key"), "args": {"type": "object"}, "environment": s("environment name; default: the open release as it is now")}), &["symbol"]),
            method: "POST", path: "/api/run", read_only: false },
        ToolDef { name: "list_releases", description: "Releases, newest first by semantic-versioning order: label (major.minor.patch), open or frozen, root hash, what each is based on, where each runs.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/releases", read_only: true },
        ToolDef { name: "get_release", description: "One release by key or label: label, state, root hash, whether it is the candidate release, and whether all tests, use cases and declared build targets passed (complete).",
            input_schema: obj(json!({"release": s("release key or label")}), &["release"]), method: "GET", path: "/api/releases/{release}", read_only: true },
        ToolDef { name: "verify_release", description: "Recompute a release's root hash from everything in its tree and compare it with the stored one.",
            input_schema: obj(json!({"release": s("release key or label")}), &["release"]), method: "GET", path: "/api/releases/{release}/verify", read_only: true },
        ToolDef { name: "new_release", description: "Open the next release of the stream: the open release is frozen, the new one starts from its tree and is the current one, and unfinished work moves into it. There is one open release on the stream at a time; a fix for a frozen release is a hotfix. Label numbers left out are filled from the previous release (patch plus one) and saved; the label and root hash are computed.",
            input_schema: obj(json!({"name": s("optional human name"), "major": {"type": "integer"}, "minor": {"type": "integer"}, "patch": {"type": "integer"},
                                     "prerelease": s("optional, such as beta.1"), "build_metadata": s("optional, such as win"),
                                     "version": s("the whole label as text instead of the separate numbers: 1.2.3, 1.2.3-beta.1+win, or 1.2.3a (read as pre-release a)"), "based_on": s("release key or label")}), &[]), method: "POST", path: "/api/releases", read_only: false },
        ToolDef { name: "freeze_release", description: "Freeze a release: it never changes again. Freezing the open release of the stream opens the next one and moves unfinished work into it. A fix after that is a hotfix: a new release based on the frozen one.",
            input_schema: obj(json!({"release": s("release key or label"), "reason": s("why")}), &["release"]), method: "POST", path: "/api/releases/{release}/freeze", read_only: false },
        ToolDef { name: "deploy", description: "Deploy a release into an environment, or into a group of environments (gated: a promotion needs the release to run where the environment is promoted from). One that asks for sign-off waits for a person in the app. A group goes to its members in its own order; the answer lists them under `parts`.",
            input_schema: obj(json!({"release": s("release key or label"), "environment": s("environment or group name"), "reason": s("promote (default) or hotfix")}), &["release", "environment"]),
            method: "POST", path: "/api/deployments", read_only: false },
        ToolDef { name: "list_deployments", description: "Deployments (newest first), optionally of one environment, with state and logs.",
            input_schema: obj(json!({"environment": s("optional environment")}), &[]), method: "GET", path: "/api/deployments?environment={environment}", read_only: true },
        ToolDef { name: "list_environments", description: "The project's environments and groups of them: what each is promoted from and with which checks, a group's order and what must succeed in it, where its scripts run, which entry sets each script, and what runs in each now.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/environments", read_only: true },
        ToolDef { name: "propose_deploy_script", description: "Write a script for an environment, or for a group (shared by everything in it). It runs only after a person has read it in the app and put it to use. Steps: `before`, `deploy` (puts the release there), `after`. It starts in an empty folder holding the release's files, with sh or the program its `#!` line names, and with KODEHUB_ENVIRONMENT, KODEHUB_RELEASE, KODEHUB_PREVIOUS_RELEASE, KODEHUB_REASON (promote, hotfix or rollback), KODEHUB_DEPLOYMENT, and in a group KODEHUB_GROUP, KODEHUB_PART and KODEHUB_PARTS. In Kodehub's container the stored deploy key is KODEHUB_DEPLOY_CREDENTIAL; never write a credential in a script. A non-zero exit fails the deployment. A line `kodehub: name=value` is kept with it.",
            input_schema: obj(json!({"environment": s("environment or group name"), "step": {"type": "string", "enum": ["before", "deploy", "after"]}, "script": s("the script")}), &["environment", "step", "script"]),
            method: "POST", path: "/api/environments/{environment}/scripts", read_only: false },
        ToolDef { name: "report_deployment", description: "Keep values you measured with a deployment, such as a share of traffic or an error rate. Kodehub records them and does not act on them.",
            input_schema: obj(json!({"deployment": s("deployment key"), "values": {"type": "object"}}), &["deployment", "values"]),
            method: "POST", path: "/api/deployments/{deployment}/report", read_only: false },
        ToolDef { name: "get_document", description: "The document of a node (a context, container, component or code node), of a release, or of the project (node `project`): its sanitised HTML, who wrote it, whether it is stale (the version it was written against and the node's current version) and the titles of its children. With a frozen release, the revision that release pinned.",
            input_schema: obj(json!({"node": s("collection/key, or `project`"), "release": s("optional release key or label")}), &["node"]), method: "GET", path: "/api/documents?node={node}&release={release}", read_only: true },
        ToolDef { name: "write_document", description: "Write a revision of a node's document in Markdown (raw HTML is removed). Needs the `write_documents` permission: the documentation agent has it, the coding agent does not. A person's revision is never replaced: a revision written over it is kept as a proposal.",
            input_schema: obj(json!({"node": s("collection/key, or `project`"), "body": s("Markdown; a line `::children` marks where the children appear"),
                                     "written_against": s("optional: the node version the text was written from"), "reason": s("optional: why, from the work item's change log")}), &["node", "body"]),
            method: "PUT", path: "/api/documents", read_only: false },
        ToolDef { name: "upload_document_image", description: "Keep an image for the project's documents in object storage (PNG, JPEG, GIF or WebP, at most 1 MiB). The answer carries the reference to put in a document: ![alt](object:<name>). An image in a document is such a reference, or a web address.",
            input_schema: obj(json!({"data": s("the image bytes, base64")}), &["data"]), method: "POST", path: "/api/documents/images", read_only: false },
        ToolDef { name: "decide_git_change", description: "Decide a change found in the Git repository (a work item of kind git_change, labelled with the release it was made against): apply it as it came, adapt it to the code as it is now, or reject it. Kodehub's code is not changed by the decision: apply and adapt queue a coding work item (kind apply_git_change) for the nodes, carrying the files and the tests that must pass, and it goes through the usual gates. Reject records why.",
            input_schema: obj(json!({"work_item": s("the git_change work item"), "decision": {"type": "string", "enum": ["apply", "adapt", "reject"]}, "reason": s("why (required for adapt and reject)"),
                                     "files": {"type": "array", "items": {"type": "object"}, "description": "for adapt: [{path, content}], what each differing file should read now"}}), &["work_item", "decision"]),
            method: "POST", path: "/api/sync/changes/{work_item}/decision", read_only: false },
        ToolDef { name: "rollback", description: "Roll an environment back to the release it previously ran.",
            input_schema: obj(json!({"environment": s("environment")}), &["environment"]), method: "POST", path: "/api/environments/{environment}/rollback", read_only: false },
        ToolDef { name: "list_projects", description: "The projects you may work in: id, name, owner, your permission and what each holds. Give an id as `project` to any other tool.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/projects", read_only: true },
        ToolDef { name: "read_repository", description: "Read a Git repository, or a folder on the person's machine, for a new project. Give `url` (https; the hub clones it) or `path` (a folder; only when connected through `kodehub connect`, and the way to bring in a private repository: clone it first). Every file comes in as it is; nothing of it is run. Returns an id and a proposed layout of containers and components, and what was left out. Nothing is made yet: show the person the layout, then call create_project_from_repository.",
            input_schema: obj(json!({"url": s("such as https://github.com/owner/name"), "ref": s("a branch or tag; default: the repository's own"), "path": s("a folder on this machine, as an absolute path")}), &[]),
            method: "POST", path: "/api/projects/from-repository/read", read_only: false },
        ToolDef { name: "create_project_from_repository", description: "Make a new project, owned by the person you act for, from what read_repository read. All or nothing. Returns the project's id: give it as `project` to later calls.",
            input_schema: obj(json!({"id": s("the id read_repository gave"), "name": s("the project's name"), "description": s("default: the first paragraph of the README"), "org": s("the org that owns it; default: the person"),
                                     "containers": {"type": "array", "items": {"type": "object"}, "description": "the layout, changed: [{name, description, context, components: [{name, description, files: [path]}]}], with every file of the proposal in exactly one component; default: as proposed"}}), &["id", "name"]),
            method: "POST", path: "/api/projects/from-repository", read_only: false },
        ToolDef { name: "write_source", description: "Write an imported project's files, as a release has them, to a folder on the person's machine: the repository that came in, with every accepted change in its place. It builds, tests and runs there with its own tools. Files the release does not have are left alone.",
            input_schema: obj(json!({"path": s("the folder, as an absolute path; a new or empty one"), "release": s("release key or label; default: the current release"), "overwrite": {"type": "boolean", "description": "write into a folder that holds files; ask the person first"}}), &["path"]),
            method: "GET", path: "/api/releases/{release}/source?check=true", read_only: true },
        // ---- the workflow tools (build spec C-2): the same eight, with the same signatures, on
        // the gateway's MCP service and on the CLI's local MCP endpoint (C-29)
        ToolDef { name: "intro", description: "Read this first. How work is done in Kodehub: code is a graph of nodes, not files; you take work from a queue, declare what you will change, lock it, check it out as files, and submit. Returns the text and the order to call the tools in.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/workflow/intro", read_only: true },
        ToolDef { name: "next_work", description: "The highest-priority work item that can be claimed now (nothing is claimed by looking). Each item names its target node and its acceptance tests.",
            input_schema: obj(json!({"agent_type": s("optional: only items for this agent type, such as coding")}), &[]), method: "GET", path: "/api/workflow/next?agent_type={agent_type}", read_only: true },
        ToolDef { name: "claim", description: "Claim a work item with a lease, or with heartbeat=true renew the lease of one you hold. Only an agent started through the Kodehub CLI may claim; the CLI then sends the heartbeat for it. Leave out work_item to claim the next one.",
            input_schema: obj(json!({"work_item": s("work item key; default: the next claimable one"), "agent_type": s("optional: only items for this agent type"), "heartbeat": {"type": "boolean", "description": "renew the lease of a work item you already hold"}}), &[]),
            method: "POST", path: "/api/workflow/claim", read_only: false },
        ToolDef { name: "declare_intent", description: "Say which nodes you will change for a work item, before changing them. Returns the overlap with what other agents declared or locked: who, which nodes, and what was decided (proceed, sequenced, absorbed or negotiate).",
            input_schema: obj(json!({"work_item": s("work item key"), "nodes": {"type": "array", "items": {"type": "string"}, "description": "node ids (collection/key)"}, "description": s("what you will change and why")}), &["work_item", "nodes"]),
            method: "POST", path: "/api/workflow/intent", read_only: false },
        ToolDef { name: "lock", description: "Lock the nodes you will change, or with extend=true renew locks you hold. A lock is a lease on the node: others see who holds it, and it ends when your heartbeat stops. Locking a component covers the code and tests inside it. Only an agent started through the Kodehub CLI may lock.",
            input_schema: obj(json!({"nodes": {"type": "array", "items": {"type": "string"}, "description": "node ids (collection/key)"}, "work_item": s("the work item the locks are for"), "extend": {"type": "boolean", "description": "renew locks you already hold"}}), &["nodes"]),
            method: "POST", path: "/api/workflow/locks", read_only: false },
        ToolDef { name: "checkout", description: "The nodes you have locked as ordinary source files, one file per code or test node. Send `have` (node id to the hash of the file you already hold) and only the files that differ come back.",
            input_schema: obj(json!({"nodes": {"type": "array", "items": {"type": "string"}, "description": "default: every node you have locked"}, "have": {"type": "object", "description": "node id to file hash of what you already hold"}, "root": s("optional: the Merkle root of `have`; when it matches, nothing is compared further")}), &[]),
            method: "POST", path: "/api/workflow/checkout", read_only: false },
        ToolDef { name: "submit_change", description: "Submit changed files for a work item you claimed: all at once, or one file at a time with done=false until the last. Each file names its node (or, for a new file, the component it belongs to). Code needs unit tests in the same submission. An unchanged file changes nothing. If a file cannot be matched to a node, nothing is accepted and `questions` says what to answer.",
            input_schema: obj(json!({"work_item": s("work item key"), "files": {"type": "array", "description": "changed files; through the CLI, leave out to submit what changed in the working directory",
                "items": {"type": "object", "properties": {"path": s("file path"), "content": s("the whole file"), "node": s("node id of an existing node"), "component": s("for a new node: the component it belongs to"), "tests_for": {"type": "array", "items": {"type": "string"}, "description": "for a new test: the code node ids it exercises"}, "verifies": {"type": "array", "items": {"type": "string"}, "description": "for a new test: the requirement keys it verifies"}}, "required": ["path", "content"]}},
                "done": {"type": "boolean", "description": "false while more files follow; default true"}}), &["work_item"]),
            method: "POST", path: "/api/workflow/submit", read_only: false },
        ToolDef { name: "report_test_results", description: "Report the results of tests you ran for a work item (one entry per test: passed or failed, with output). They are kept with the work item as an agent's report; formal test runs still decide acceptance (the hub's own, or the results the project's own worker reports where the hub does not test the project).",
            input_schema: obj(json!({"work_item": s("work item key"), "results": {"type": "array", "items": {"type": "object", "properties": {"test": s("test node id or name"), "status": s("passed|failed"), "output": s("optional output")}, "required": ["test", "status"]}}, "platform": s("optional: where they ran, such as linux or macos")}), &["work_item", "results"]),
            method: "POST", path: "/api/workflow/test-results", read_only: false },
        ToolDef { name: "list_locks", description: "Who holds a lock on which node, and until when.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/workflow/locks", read_only: true },
        // ---- early negotiation over a locked node (build spec A3.4: H-11 to H-13)
        ToolDef { name: "open_negotiation", description: "A node you need is locked by another agent: ask what it is doing and settle who changes the node. Opens a negotiation record between you and the holder. Returns who holds the node and for which work, the outcome the hub recommends, and the five outcomes to choose from. Only an agent started through the Kodehub CLI may negotiate.",
            input_schema: obj(json!({"node": s("the locked node id (collection/key)"), "work_item": s("your work item; default: the one you have claimed"), "outcome": s("optional: the outcome you would like (a_absorbs_b, b_absorbs_a, independent_then_merge, a_then_b, b_then_a; A is the holder, B is you)"), "message": s("optional: what you need the node for")}), &["node"]),
            method: "POST", path: "/api/workflow/negotiations", read_only: false },
        ToolDef { name: "negotiations", description: "The negotiations of the project (open and settled), the five outcomes and what each means.",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/workflow/negotiations", read_only: true },
        ToolDef { name: "get_negotiation", description: "One negotiation: the two sides, what each asked for, the recommended outcome, the messages, and the result once it is settled.",
            input_schema: obj(json!({"negotiation": s("negotiation key")}), &["negotiation"]), method: "GET", path: "/api/workflow/negotiations/{negotiation}", read_only: true },
        ToolDef { name: "respond_negotiation", description: "Answer a negotiation you are a side of: accept the outcome the hub recommends (accept=true), or name one of the five outcomes. It is settled when both sides name the same outcome. After two rounds without agreement the higher-priority work item goes first and the other makes its change on top of the finished work.",
            input_schema: obj(json!({"negotiation": s("negotiation key"), "accept": {"type": "boolean", "description": "accept the recommended outcome"}, "outcome": s("or one of: a_absorbs_b, b_absorbs_a, independent_then_merge, a_then_b, b_then_a")}), &["negotiation"]),
            method: "POST", path: "/api/workflow/negotiations/{negotiation}/respond", read_only: false },
        ToolDef { name: "flag_node", description: "Mark a node as suspicious or needing follow-up. This queues a work item about the node.",
            input_schema: obj(json!({"node": s("node id (collection/key)"), "reason": s("what is wrong or what is needed"), "kind": s("optional: follow_up (default), security or next_level_tests")}), &["node", "reason"]),
            method: "POST", path: "/api/workflow/flags", read_only: false },
        ToolDef { name: "queue_work", description: "Add a work item to the queue. It must name its target node and its acceptance tests (ids of tests, requirements or use cases); the hub refuses an item without them.",
            input_schema: obj(json!({"agent_type": s("coding|test_author|review|planning|documentation|…"), "kind": s("free label, such as implement"), "target": s("node id the work is about"), "acceptance_tests": {"type": "array", "items": {"type": "string"}, "description": "ids of the tests, requirements or use cases that decide the work is done"}, "priority": {"type": "integer"}, "task": {"type": "object"}}), &["agent_type", "target"]),
            method: "POST", path: "/api/work-items", read_only: false },
        ToolDef { name: "list_agent_profiles", description: "The public agent profiles this hub serves: name, version and title of each (every version).",
            input_schema: obj(json!({}), &[]), method: "GET", path: "/api/agent-profiles", read_only: true },
        ToolDef { name: "get_agent_profile", description: "One public agent profile (instructions for a kind of agent, such as a security agent) with its version and its signature. Without a version, the newest.",
            input_schema: obj(json!({"name": s("profile name"), "version": s("optional exact version")}), &["name"]), method: "GET", path: "/api/agent-profiles/{name}?version={version}", read_only: true },
    ]
}

/// The eight workflow tools every agent uses (build spec C-2), in the order they are called.
pub const WORKFLOW_TOOLS: &[&str] = &[
    "intro",
    "next_work",
    "claim",
    "declare_intent",
    "lock",
    "checkout",
    "submit_change",
    "report_test_results",
];

/// What a workflow tool returns (its result schema). The gateway's MCP service and the CLI's
/// local MCP endpoint publish it as the tool's `outputSchema` (C-29).
pub fn result_schema(name: &str) -> Option<Value> {
    let s = |d: &str| json!({"type": "string", "description": d});
    let item = json!({"type": ["object", "null"], "description": "the work item: _key, title, target, acceptance_tests, priority, state, owner, lease_expires"});
    let lock = json!({"type": "object", "properties": {"node": s("node id"), "holder": s("the agent session holding it"), "agent": s("who that session is"), "work_item": s("what it is for"), "lease_expires": s("when it ends unless renewed")}, "required": ["node", "holder", "agent", "lease_expires"]});
    Some(match name {
        "intro" => obj(
            json!({"text": s("how work is done here"), "tools": {"type": "array", "items": {"type": "string"}, "description": "the workflow tools in calling order"}, "commands": {"type": "array", "items": {"type": "string"}, "description": "CLI commands for files"}}),
            &["text", "tools", "commands"],
        ),
        "next_work" => obj(json!({"work_item": item}), &["work_item"]),
        "claim" => obj(
            json!({"work_item": item, "lease_expires": s("when the claim ends unless renewed"), "heartbeat_secs": {"type": "integer", "description": "how often the CLI renews it"}}),
            &["work_item"],
        ),
        "declare_intent" => obj(
            json!({"decision": s("proceed|sequenced|absorbed|negotiate"), "overlaps": {"type": "array", "items": {"type": "object", "properties": {"node": s("node id"), "work_item": s("the other work item"), "holder": s("who holds or declared it")}, "required": ["node"]}}}),
            &["decision", "overlaps"],
        ),
        "lock" => obj(
            json!({"locks": {"type": "array", "items": lock}}),
            &["locks"],
        ),
        "checkout" => obj(
            json!({"files": {"type": "array", "items": {"type": "object", "properties": {"node": s("node id"), "path": s("where the file belongs"), "hash": s("hash of the file"), "version": s("the node version it shows"), "content": s("the whole file")}, "required": ["node", "path", "hash", "content"]}},
                                 "unchanged": {"type": "array", "items": {"type": "string"}, "description": "nodes whose file you already hold"}, "root": s("Merkle root of the files as the hub has them"), "match": {"type": "boolean", "description": "true when the root you sent equals the hub's"}}),
            &["files", "unchanged", "root", "match"],
        ),
        "submit_change" => obj(
            json!({"accepted": {"type": "boolean"}, "changed": {"type": "array", "items": {"type": "string"}, "description": "nodes with a new proposed version"}, "unchanged": {"type": "array", "items": {"type": "string"}}, "questions": {"type": "array", "items": {"type": "object", "properties": {"file": s("the file"), "question": s("what to answer")}, "required": ["file", "question"]}}, "flagged": {"type": "array", "items": {"type": "string"}, "description": "nodes flagged for the next level of testing"}, "state": s("the proposal's state")}),
            &["accepted", "changed", "unchanged", "questions", "flagged"],
        ),
        "report_test_results" => obj(
            json!({"recorded": {"type": "integer"}, "passed": {"type": "integer"}, "failed": {"type": "integer"}}),
            &["recorded", "passed", "failed"],
        ),
        _ => return None,
    })
}

/// Turn a tool call into (method, path, body) by filling path placeholders from args.
pub fn to_request(def: &ToolDef, args: &Value) -> (String, String, Option<Value>) {
    let mut rest: Map<String, Value> = args.as_object().cloned().unwrap_or_default();
    let mut path = def.path.to_string();
    while let Some(start) = path.find('{') {
        let end = path[start..]
            .find('}')
            .map(|e| start + e)
            .unwrap_or(path.len() - 1);
        let name = path[start + 1..end].to_string();
        let val = rest.remove(&name).map(|v| match v {
            Value::String(s) => s,
            Value::Null => String::new(),
            other => other.to_string(),
        });
        let enc = val.map(|v| encode(&v)).unwrap_or_default();
        path.replace_range(start..=end, &enc);
    }
    // drop empty query params
    if let Some((base, q)) = path.split_once('?') {
        let kept: Vec<&str> = q.split('&').filter(|kv| !kv.ends_with('=')).collect();
        path = if kept.is_empty() {
            base.to_string()
        } else {
            format!("{base}?{}", kept.join("&"))
        };
    }
    let body = if def.method == "GET" {
        None
    } else {
        Some(Value::Object(rest))
    };
    (def.method.to_string(), path, body)
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests_fill_paths() {
        let c = catalog();
        let get = |n| c.iter().find(|t| t.name == n).unwrap();
        assert_eq!(
            to_request(get("coverage"), &json!({})),
            ("GET".into(), "/api/coverage".into(), None)
        );
        assert_eq!(
            to_request(get("coverage"), &json!({"requirement": "r1"})).1,
            "/api/coverage?requirement=r1"
        );
        let (m, p, b) = to_request(
            get("propose_version"),
            &json!({"work_item": "wi-1", "body": "x", "signature": "()"}),
        );
        assert_eq!(
            (m.as_str(), p.as_str()),
            ("POST", "/api/work-items/wi-1/proposal/versions")
        );
        assert_eq!(
            to_request(get("list_proposals"), &json!({"open": true})).1,
            "/api/proposals?open=true"
        );
        assert_eq!(b.unwrap(), json!({"body": "x", "signature": "()"}));
        let names: std::collections::BTreeSet<_> = c.iter().map(|t| t.name).collect();
        assert_eq!(names.len(), c.len(), "tool names unique");
    }
}
