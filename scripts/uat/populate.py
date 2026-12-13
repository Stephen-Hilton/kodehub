#!/usr/bin/env python3
"""Write what Kodehub is into the KodeHub project, through the hub's API only.

After `kodehub import . --mapping` has brought the code in, this adds what people decide:

- the philosophy (docs/00-vision.md and the hard rules of CLAUDE.md);
- every requirement of the build spec under its own id (H-, C-, O-, F-, P-, N-, DOC-), the
  sections of the v0.1 spec, the hard rules and the credential rules, each attached with
  `applies_to` to the context, container or component it is about;
- use cases;
- every decision of docs/decisions.md as a requirement of kind `decision`;
- later work (O-10, H-27 and the rows of the deferred table) as queued work items;
- the project document (README.md), a document for every context, container and
  component, and the release document of the open release.

It is safe to run again: what exists is left as it is.

    KODEHUB_URL=http://127.0.0.1:17878 KODEHUB_SESSION_FILE=.kode/uat/session \
        scripts/uat/populate.py <project id>

The session token is read from a file and never printed.
"""
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
URL = os.environ.get("KODEHUB_URL", "http://127.0.0.1:17878").rstrip("/")
TOKEN = open(os.environ["KODEHUB_SESSION_FILE"]).read().strip()
PROJECT = sys.argv[1]
BUILD_SPEC = "docs/Kodehub Build Spec - Tiers, Ontology, Releases and UI.md"
V01_SPEC = "docs/Kodehub v0.1 Requirements Layered Spec for Claude Code.md"


def call(method, path, body=None, ok=(200, 201)):
    """One API call as the signed-in person. Returns (status, json or text)."""
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(URL + path, data=data, method=method, headers={
        "Authorization": "Bearer " + TOKEN, "x-kodehub-project": PROJECT,
        "content-type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=600) as r:
            status, text = r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        status, text = e.code, e.read().decode()
    try:
        value = json.loads(text) if text else None
    except ValueError:
        value = text
    if ok is not None and status not in ok:
        raise SystemExit(f"{method} {path} -> {status}: {str(value)[:400]}")
    return status, value


def read(rel):
    return open(os.path.join(ROOT, rel), encoding="utf-8").read()


def slug(name):
    return re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")


# ---------------------------------------------------------------- the graph as imported

def nodes_by_name():
    out = {}
    for coll in ("contexts", "containers", "components"):
        _, rows = call("GET", f"/api/nodes/{coll}")
        for r in rows:
            out[(coll, r.get("name") or r.get("display_name"))] = r
    return out


NODES = nodes_by_name()
PROJECT_NODE = f"projects/{PROJECT}"


def node(name):
    """The id of a context, container or component by name (`project` is the project)."""
    if name == "project":
        return PROJECT_NODE
    for coll in ("components", "containers", "contexts"):
        if (coll, name) in NODES:
            return NODES[(coll, name)]["_id"]
    raise SystemExit(f"no context, container or component named {name}")


# ---------------------------------------------------------------- where each id applies

# the build spec, by id; a prefix's default comes last
APPLIES = {
    "H-1": ["core-model", "store-tree"], "H-2": ["store-tree"],
    "H-3": ["store-objects", "core-storage"], "H-4": ["store-audit", "store-rollback"],
    "H-5": ["store-queue"], "H-6": ["store-workflow"], "H-7": ["store-rollback", "store-workflow"],
    "H-8": ["store-workflow"], "H-9": ["core-nodefile", "cli-files"], "H-10": ["store-workflow", "cli-agent"],
    "H-11": ["store-negotiation"], "H-12": ["store-negotiation"], "H-13": ["store-negotiation", "store-decisions"],
    "H-14": ["store-workflow"], "H-15": ["store-workflow", "store-proposals"], "H-16": ["store-releases"],
    "H-17": ["core-semver", "store-releases"], "H-29": ["store-releases", "store-tree"],
    "H-18": ["store-releases"], "H-28": ["store-releases", "core-worker"],
    "H-19": ["store-rollback"], "H-20": ["store-rollback"],
    "H-21": ["core-gateway", "server-auth"], "H-22": ["core-gateway", "store-guardrails"],
    "H-23": ["store-guardrails"], "H-24": ["core-decision", "store-decisions"],
    "H-25": ["store-decisions"], "H-26": ["core-decision"],
    "H-27": ["Hosted service"], "H-30": ["store-hubdump", "storage-dump", "cli-backup"],
    "C-1": ["cli-agent"], "C-2": ["cli-mcp"], "C-3": ["cli-files"], "C-4": ["cli-sync"],
    "C-22": ["cli-config"], "C-23": ["kodehub-cli"], "C-5": ["cli-profile", "core-profiles"],
    "C-6": ["cli-files"], "C-7": ["cli-files"], "C-8": ["cli-files", "store-workflow"],
    "C-24": ["cli-agent"], "C-25": ["cli-config"], "C-26": ["api-oauth"], "C-27": ["kodehub-cli"],
    "C-28": ["kodehub-cli"], "C-29": ["cli-mcp", "core-tools"],
    "O-1": ["Core hub"], "O-2": ["server-ops", "api-ops"], "O-12": ["server-ops", "store-ops"],
    "O-3": ["Core hub"], "O-4": ["core-worker"], "O-5": ["core-gateway"],
    "O-10": ["Customer side"], "O-11": ["Customer side"],
    "O-6": ["core-worker", "store-workers"], "O-7": ["core-worker", "store-workers"],
    "O-8": ["store-workers", "api-worker"], "O-9": ["store-identity"],
    "F-2": ["hosted-agent", "store-agent-tasks"], "F-3": ["hosted-agent", "hosted-ops"],
    "F-6": ["core-web"], "F-7": ["store-delivery"], "F-9": ["Hosted service"],
    "P-1": ["deploy"], "P-2": ["checks"], "P-3": ["deploy"], "P-4": ["checks"],
    "P-5": ["deploy"], "P-6": ["deploy"],
    "N-5": ["store-hubs", "core-ontology"], "N-9": ["store-releases"], "N-10": ["store-releases"],
    "N-12": ["store-releases"], "N-21": ["store-hubs"],
    "DOC-2": ["store-docs", "web-screens"], "DOC-3": ["store-docs", "store-releases"],
    "DOC-5": ["store-docs"], "DOC-8": ["store-docs", "hosted-agent"],
    "DOC-9": ["web-screens", "web-components"], "DOC-10": ["core-markdown", "cli-sync"],
    "DOC-11": ["core-markdown"], "DOC-12": ["core-markdown", "web-components"],
    "DOC-16": ["web-screens"],
}
for i in range(9, 22):
    APPLIES.setdefault(f"C-{i}", ["cli-sync", "core-gitsync", "store-gitsync"])
for i in range(14, 23):
    APPLIES.setdefault(f"N-{i}", ["store-hubs"])
DEFAULT = {"H": ["core-orchestrator"], "C": ["kodehub-cli"], "O": ["Core hub"],
           "F": ["hosted-ops"], "P": ["deploy"], "N": ["core-ontology"], "DOC": ["store-docs"]}

# the v0.1 spec, by section number (the longest prefix wins)
V01_APPLIES = {
    "2": ["project"], "3": ["Core hub"], "3.2": ["core-orchestrator"], "3.3": ["core-scheduler"],
    "3.4": ["core-storage"], "3.5": ["core-gateway"], "4": ["core-orchestrator"],
    "4.1": ["agents-roles", "store-agents"], "4.2": ["agents-backend"], "4.4": ["store-queue"],
    "4.5": ["store-governance"], "5": ["core-worker"], "5.1": ["store-c4"], "5.2": ["store-tree"],
    "5.8": ["store-proposals"], "6": ["store-identity", "store-projects"],
    "6.1": ["api-project-init"], "7": ["api-requirements", "store-c4"], "8": ["core-web"],
    "10": ["store-intents"], "11": ["store-settings"], "11.1": ["store-identity"],
    "11.4": ["server-ops"], "11.5": ["store-schedules"], "12": ["store-credentials"],
    "12.2": ["store-metering"], "13": ["cli-import", "store-import"], "13.2": ["cli-sync"],
    "13.3": ["store-credentials"], "13A": ["server-auth", "store-identity"],
    "13A.2": ["api-oauth", "store-oauth"], "13A.4": ["store-audit"],
    "14": ["agents-engine", "api-project-init"], "14.4": ["store-c4"], "15": ["store-c4"],
}
# not built yet, or decided for later (the deferred table of docs/11)
LATER = {"H-26", "H-27", "O-10", "O-11", "F-4", "F-9"}


def targets(names):
    out = []
    for n in names:
        try:
            out.append(node(n))
        except SystemExit:
            print(f"  (no node named {n}; left out)")
    return out or [PROJECT_NODE]


def requirement(key, title, statement, kind, tags, applies, intent=""):
    body = {"_key": key, "title": title, "statement": statement.strip(), "kind": kind,
            "tags": tags, "applies_to": applies}
    if intent:
        body["intent"] = intent
    status, v = call("POST", "/api/requirements", body, ok=(200, 201, 409))
    return status != 409


def build_spec_requirements():
    made = 0
    section = ""
    for line in read(BUILD_SPEC).splitlines():
        if line.startswith("#"):
            section = line.strip("# ").strip()
        m = re.match(r"- \*\*((H|C|O|F|P|N|DOC)-\d+)\*\* (.*)", line)
        if not m:
            continue
        rid, prefix, text = m.group(1), m.group(2), m.group(3).strip()
        first = re.split(r"(?<=[.:])\s", re.sub(r"\*\*|`", "", text), maxsplit=1)[0].rstrip(".:")
        title = f"{rid} {first[:90]}"
        tags = ["build-spec", prefix, section.split(" ")[0]]
        if rid in LATER:
            tags += ["later", "after-0.1"]
        made += requirement(rid.lower(), title, text, "technical", tags,
                            targets(APPLIES.get(rid, DEFAULT[prefix])),
                            intent=f"Build spec, section {section}.")
    return made


def v01_requirements():
    made = 0
    sections = []  # (number, title, lines)
    for line in read(V01_SPEC).splitlines():
        m = re.match(r"#{2,4} (\d+A?(?:\.\d+)*)\.? (.*)", line)
        if m:
            sections.append([m.group(1), m.group(2).strip(), []])
        elif sections:
            sections[-1][2].append(line)
    for number, title, lines in sections:
        text = "\n".join(lines).strip()
        top = number.split(".")[0]
        if top in ("1", "9") or not text:
            continue  # how to read the document, and the rollout instructions
        applies = ["core-orchestrator"]
        probe = number
        while probe:
            if probe in V01_APPLIES:
                applies = V01_APPLIES[probe]
                break
            probe = probe.rpartition(".")[0]
        kind = "business" if top in ("2",) else "technical"
        made += requirement(f"v01-{number.replace('.', '-').lower()}", f"v0.1 §{number} {title}",
                            text, kind, ["v0.1-spec", f"§{top}"], targets(applies),
                            intent=f"v0.1 spec, section {number}.")
    return made


def hard_rules():
    made = 0
    text = read("CLAUDE.md")
    rules = text.split("## Hard rules")[1].split("\n## ")[0]
    for m in re.finditer(r"^(\d+)\. (.*?)(?=^\d+\. |\Z)", rules, re.S | re.M):
        body = " ".join(m.group(2).split())
        first = re.split(r"(?<=\.)\s", re.sub(r"\*\*|`", "", body), maxsplit=1)[0].rstrip(".")
        made += requirement(f"hr-{m.group(1)}", f"HR-{m.group(1)} {first[:90]}", body, "technical",
                            ["hard-rule", "invariant"], [PROJECT_NODE],
                            intent="CLAUDE.md, hard rules: enforced in code, tested in code.")
    creds = text.split("## Credentials (hard rules)")[1].split("\n## ")[0]
    for i, m in enumerate(re.finditer(r"^- (.*?)(?=^- |\Z)", creds, re.S | re.M), 1):
        body = " ".join(m.group(1).split())
        first = re.split(r"(?<=\.)\s", re.sub(r"\*\*|`", "", body), maxsplit=1)[0].rstrip(".")
        made += requirement(f"cr-{i}", f"CR-{i} {first[:90]}", body, "technical",
                            ["hard-rule", "credentials"], targets(["store-credentials"]) + [PROJECT_NODE],
                            intent="CLAUDE.md, credentials (hard rules).")
    return made


def decisions():
    made = 0
    blocks = re.split(r"^## (D-\d+) ", read("docs/decisions.md"), flags=re.M)
    seen = {}
    for i in range(1, len(blocks) - 1, 2):
        did, rest = blocks[i], blocks[i + 1]
        title, _, body = rest.partition("\n")
        # two decisions of the file carry the number D-065 (the tier model and the UI review
        # of Dec 1): each is a decision of its own, so the later one in the file is kept
        # under the key d-065-2 and not dropped as a repeat of the first
        seen[did] = seen.get(did, 0) + 1
        key = did.lower() + ("-%d" % seen[did] if seen[did] > 1 else "")
        part = {}
        for name in ("Context", "Decision", "Consequence"):
            m = re.search(rf"\*\*{name}:?\*\*:?(.*?)(?=^- \*\*(?:Context|Decision|Consequence)|\Z)", body, re.S | re.M)
            part[name] = " ".join(m.group(1).split()) if m else ""
        choice = part["Decision"] or " ".join(body.split())[:4000] or title
        rationale = part["Context"]
        if part["Consequence"]:
            rationale += ("\n\n" if rationale else "") + "Consequence: " + part["Consequence"]
        status, _ = call("POST", "/api/decisions", {
            "_key": key, "title": f"{did} {title.strip()}"[:200], "choice": choice,
            "rationale": rationale, "made_by": "the build (docs/decisions.md)",
            "tags": ["decision", "docs/decisions.md"], "justifies": [PROJECT_NODE]},
            ok=(200, 201, 409))
        made += status != 409
    return made


USE_CASES = [
    ("Start an agent with the CLI and have it finish a work item",
     "1. Configure the CLI: `kodehub config set --hub <url> --project <id> --token-stdin`.\n"
     "2. Start the agent through the CLI: `kodehub agent start -- <agent command>`.\n"
     "3. The agent reads `intro`, asks for the next work, claims it and locks the node.\n"
     "4. Its heartbeat shows in Configuration > Agents while it works.\n"
     "5. It checks the node out, changes the file, and submits.\n"
     "6. The work item is done and the node has a new version in the open release.",
     ["kodehub-cli", "core-gateway"], ["c-1", "c-2", "c-24", "h-5", "h-8", "h-10", "h-14"]),
    ("Bring an existing repository in",
     "1. In the repository, run `kodehub import . --dry-run` and read the summary.\n"
     "2. Run `kodehub import .` (or with `--mapping FILE` to place the code yourself).\n"
     "3. Open the Design graph: contexts, containers, components, and code inside them.\n"
     "4. Rust and Python are functions and types; other files are whole modules.\n"
     "5. No code is an orphan, and every test hangs from what it tests.",
     ["cli-import", "store-import"], ["v01-13-1", "c-19", "c-21"]),
    ("Check out and submit with no edits changes nothing",
     "1. Claim a work item and lock a node.\n2. `kodehub checkout`.\n"
     "3. `kodehub submit --work-item <key>` without editing a file.\n"
     "4. The hub reports nothing changed; the release's root hash is the same.",
     ["cli-files", "store-workflow"], ["c-8", "c-3", "h-9"]),
    ("Cut and freeze a release",
     "1. Open Releases on the project page.\n2. The open release shows its label and root hash.\n"
     "3. Deploy it beyond the lowest environment: it freezes and a new open release follows.\n"
     "4. A fix to the frozen release is a hotfix based on it.",
     ["store-releases", "api-deploy"], ["h-16", "h-17", "h-29", "hr-4", "hr-5"]),
    ("Back up the whole hub and restore it into an empty one",
     "1. `kodehub backup --to <folder> --user <admin>`.\n"
     "2. Start an empty hub.\n3. `kodehub restore --from <folder> --user <admin>`.\n"
     "4. Every project, account and object is there; a hub that is not empty refuses.",
     ["cli-backup", "store-hubdump", "core-storage"], ["h-30"]),
    ("Sync a finished release to GitHub and pull a change back",
     "1. Set the remote and the granularity in Configuration > Git sync.\n"
     "2. `kodehub sync push`: one commit, tagged with the release label.\n"
     "3. Change a file on GitHub; `kodehub sync pull` sends it as a work item.\n"
     "4. Decide the change (apply, adapt or reject) in the Work tab.",
     ["cli-sync", "store-gitsync"], ["c-4", "c-9", "c-10", "c-19", "c-20"]),
    ("Two agents want the same node",
     "1. Agent A locks a node.\n2. Agent B asks for it and sees who holds it.\n"
     "3. B opens a negotiation; the decision model or the agents choose an outcome.\n"
     "4. The outcome is recorded and both carry on.",
     ["store-negotiation"], ["h-11", "h-12", "h-13"]),
    ("Undo a bad agent's work",
     "1. In Configuration > Agents, pick the agent and roll its work back.\n"
     "2. The hub lists what depends on it, flags those nodes and queues retests.\n"
     "3. The timeline shows the rollback as a stop.",
     ["store-rollback"], ["h-19", "h-20", "h-4"]),
    ("Read the project page and explore the code",
     "1. Open the project: the project document is the front page.\n"
     "2. Open 'Explore the code': contexts, then containers, then components.\n"
     "3. Open a node's document and its requirements from the Design graph.",
     ["core-web", "store-docs"], ["doc-2", "doc-9", "doc-16"]),
    ("Hand a module to Kodehub (Hosted)",
     "1. In Configuration, choose which parts Kodehub runs: Testing, Build and release, Agents.\n"
     "2. Give a budget cap.\n3. Usage per module shows what was spent; nothing runs unpaid.",
     ["hosted-ops", "hosted-agent"], ["f-1", "f-2", "f-5", "o-2"]),
]


def use_cases():
    made = 0
    _, existing = call("GET", "/api/use-cases")
    names = {u.get("name") for u in existing}
    for name, steps, nodes, reqs in USE_CASES:
        if name in names:
            continue
        call("POST", "/api/use-cases", {
            "name": name, "description": steps, "nodes": targets(nodes),
            "requirements": [f"requirements/{PROJECT}.{r}" for r in reqs]})
        made += 1
    return made


# later work, queued at low priority: (target, title, what to do, acceptance requirement)
LATER_WORK = [
    ("Customer side", "O-10: the outage reservoir",
     "Build O-10 (decided; after version one): when the connection to a hosted core is lost, "
     "locks held are kept, work goes on locally, and submissions wait in a reservoir on the "
     "customer's side until the core answers again. See build spec A5 and D-073, D-128.", "o-10"),
    ("Hosted service", "H-27: durability of the hosted core",
     "Build H-27 (after the first working release): when Kodehub hosts the core, code saved "
     "to it must not be lost. Managed database with replicas across zones, object storage "
     "with versioning, and a tested restore. Build spec A3.10; A9 names AWS durability.", "h-27"),
    ("core-worker", "Build and test Kodehub's own code from the graph",
     "The renderer writes every item of a language into one lib.rs, without the `use` lines, "
     "module tree, attributes and Cargo manifests a workspace needs, so the imported Kodehub "
     "cannot be compiled from its nodes. Render a container as the crate it was imported "
     "from (modules, imports, attributes, manifest kept as nodes), so its tests run from the "
     "graph. Until then test results are reported from outside (O-8).", "h-16"),
    ("cli-sync", "DOC-10: export document images with the Git push",
     "An image in a document is kept in object storage; the Git push does not export it, so "
     "a pushed README shows no picture (D-137). Export images beside the documents.", "doc-10"),
    ("cli-files", "A checked-out file carries its item's doc comment and visibility",
     "Found in the UAT: the file an agent checks out holds an item's signature and body, not "
     "its doc comment, attributes or visibility, so an agent cannot read or change them "
     "through the CLI. Carry them in the file and take them back on submit.", "c-3"),
    ("store-hubs", "N-16: remove a hub",
     "There is no API to remove a hub (D-135). Add it: refused while the hub has members.", "n-16"),
    ("cli-mcp", "C-2: decide the tool list of a wrapped agent",
     "For the owner (D-150): cut a wrapped agent's `tools/list` to the workflow tools, with "
     "the drift check comparing signatures per tool, or keep one list.", "c-2"),
    ("hosted-ops", "F-4: prices",
     "Pricing is open (A12 question 2). Metering by module is built; prices are not (D-128).", "f-4"),
]


def later_work():
    made = 0
    _, existing = call("GET", "/api/work-items?limit=500")
    titles = {(w.get("task") or {}).get("title") for w in existing}
    for target, title, text, req in LATER_WORK:
        if title in titles:
            continue
        call("POST", "/api/work-items", {
            "agent_type": "coding", "kind": "later", "target": node(target), "priority": 10,
            "task": {"title": title, "instructions": text, "release": "after 0.1"},
            "acceptance_tests": [f"requirements/{PROJECT}.{req}"]})
        made += 1
    return made


# ---------------------------------------------------------------- documents

def write_document(node_id, body):
    """A node's document, written once (a second run leaves it as it is)."""
    status, v = call("GET", "/api/documents?node=" + urllib.parse.quote(node_id, safe=""), ok=None)
    if status == 200 and isinstance(v, dict) and (v.get("body") or (v.get("document") or {}).get("body")):
        return False
    call("PUT", "/api/documents", {"node": node_id, "body": body, "reason": "UAT: Kodehub in Kodehub"})
    return True


def with_pictures(markdown):
    """The README's figures are SVG files in the repository; a document's pictures are PNG,
    JPEG, GIF or WebP objects in the hub's object store (DOC-11). A figure rendered to
    .kode/uat/img/<name>.png (app/uat/svg-to-png.mjs) is uploaded and referenced; one that
    was not rendered is named in words, so the page shows no broken picture."""
    import base64

    def one(m):
        alt, path = m.group(1), m.group(2)
        png = os.path.join(ROOT, ".kode", "uat", "img", os.path.basename(path).rsplit(".", 1)[0] + ".png")
        if not os.path.exists(png):
            return f"*(Figure: {alt}; `{path}` in the repository.)*"
        data = base64.b64encode(open(png, "rb").read()).decode()
        _, v = call("POST", "/api/documents/images", {"data": data})
        ref = v.get("reference") or v.get("ref") or ("object:" + v["name"])
        return f"![{alt}]({ref})"

    return re.sub(r"!\[([^\]]*)\]\(([^)\s]+\.svg)\)", one, markdown)


def documents():
    made = 0
    _, m = call("GET", "/api/map")
    kids = {}
    by_id = {n["id"]: n for n in m["nodes"]}
    for n in m["nodes"]:
        if n.get("parent"):
            kids.setdefault(n["parent"], []).append(n)
    status, v = call("GET", "/api/documents?node=" + urllib.parse.quote(PROJECT_NODE, safe=""), ok=None)
    if not (status == 200 and isinstance(v, dict) and (v.get("body") or (v.get("document") or {}).get("body"))):
        made += write_document(PROJECT_NODE, with_pictures(read("README.md")))
    for n in m["nodes"]:
        if n["level"] not in ("context", "container", "component"):
            continue
        inside = sorted(kids.get(n["id"], []), key=lambda k: k["label"])
        lines = [f"# {n['label']}", "", (n.get("description") or "").strip() or f"The {n['level']} {n['label']}.", ""]
        if n["level"] == "component":
            counts = {}
            for k in inside:
                counts[k.get("kind") or "?"] = counts.get(k.get("kind") or "?", 0) + 1
            if counts:
                lines += ["## What is inside", "",
                          ", ".join(f"{v} {k}{'s' if v != 1 and k != 'class' else ''}" for k, v in sorted(counts.items())) + ".", ""]
            files = sorted({k["label"] for k in inside if k.get("kind") == "module"})
            if files:
                lines += ["Files kept whole:", ""] + [f"- `{f}`" for f in files] + [""]
            types = [k["label"] for k in inside if k.get("kind") in ("class", "enum", "trait")][:12]
            if types:
                lines += ["Main types:", ""] + [f"- `{t}`" for t in types] + [""]
        else:
            word = "Containers" if n["level"] == "context" else "Components"
            if inside:
                lines += [f"## {word}", ""]
                for k in inside:
                    d = (k.get("description") or "").strip().split(". ")[0].rstrip(".")
                    lines.append(f"- **{k['label']}**" + (f": {d}." if d else ""))
                lines.append("")
        made += write_document(n["id"], "\n".join(lines))
    # the release document of the open release
    rel = m["release"]
    _, r = call("GET", "/api/releases/" + urllib.parse.quote(rel["id"].split("/")[1], safe=""))
    level = {}
    for n in m["nodes"]:
        key = n["level"] if n["level"] != "symbol" else (n.get("kind") or "code")
        level[key] = level.get(key, 0) + 1
    body = "\n".join([
        f"# Release {rel['label']}", "",
        "The first release of Kodehub held in Kodehub: this repository, imported through "
        "`kodehub import` with the C4 mapping of its real architecture.", "",
        f"- Label: `{rel['label']}` (semantic versioning)",
        f"- Root hash: `{(r.get('release') or r).get('root_hash', '')}`",
        f"- State: {rel.get('state')}", "",
        "## What it holds", "",
        ", ".join(f"{v} {k}" for k, v in sorted(level.items())) + ".", "",
        "## What was done", "",
        "- Rust is decomposed into functions, types and tests; TypeScript, shell, YAML, TOML, "
        "JSON, CSS, HTML, Dockerfiles and the Makefile came in whole, one `module` node a file.",
        "- Requirements of the build spec and the v0.1 spec are attached to the nodes they are about.",
        "- Tests were run with `cargo test` outside the hub and reported to it; the code is "
        "not yet built from the graph.", ""])
    made += write_document(rel["id"], body)
    by_id.clear()
    return made


def philosophy():
    _, cur = call("GET", "/api/philosophy", ok=None)
    if isinstance(cur, dict) and (cur.get("text") or "").strip():
        return False
    claude = read("CLAUDE.md")
    keep = []
    for head in ("## Hard rules", "## Credentials (hard rules)", "## Product shape: Local and Hosted"):
        keep.append(head + claude.split(head)[1].split("\n## ")[0])
    # the vision from its core principle on: the first line is what the banner shows
    vision = read("docs/00-vision.md").split("## Core principle", 1)[1].strip()
    vision = vision.replace("**Humans face the future. AI handles the past and present.**",
                            "Humans face the future. AI handles the past and present.", 1)
    text = vision + "\n\n---\n\n# What must always hold (CLAUDE.md)\n\n" + "\n\n".join(k.strip() for k in keep) + "\n"
    call("PUT", "/api/philosophy", {"text": text, "title": "Kodehub: vision and hard rules"})
    return True


def main():
    steps = sys.argv[2:] or ["philosophy", "requirements", "use_cases", "decisions", "later", "documents"]
    if "philosophy" in steps:
        print("philosophy:", "written" if philosophy() else "kept")
    if "requirements" in steps:
        print("build spec requirements:", build_spec_requirements())
        print("v0.1 spec requirements:", v01_requirements())
        print("hard rules:", hard_rules())
    if "use_cases" in steps:
        print("use cases:", use_cases())
    if "decisions" in steps:
        print("decisions:", decisions())
    if "later" in steps:
        print("later work queued:", later_work())
    if "documents" in steps:
        print("documents:", documents())


if __name__ == "__main__":
    main()
