// What the "What is Kodehub?" tab says (D-189), apart from how it is drawn. Every claim here is
// about the product as it is: change it with the product.
import { CONFIGURATION_LABEL, DESIGN_LABEL, WORK_LABEL } from "./labels";

export type Detail = 1 | 2 | 3;
export const DETAILS: { level: Detail; label: string }[] = [{ level: 1, label: "Summary" }, { level: 2, label: "Business" }, { level: 3, label: "Technical" }];

export interface Slide {
  id: string; kicker: string; title: string; lede: string;
  picture: "cover" | "why" | "ideas" | "graph" | "flow" | "together" | "trust" | "runs" | "release" | "tour";
  business: string[]; technical: string[];
}

/** Steps of today's code hosting that exist because people do the work. */
export const WHY: { step: string; because: string; agents: string; here: string }[] = [
  { step: "Files and folders", because: "People find code by reading names in a tree.", agents: "An agent needs the function, its tests and its requirement, not the 2,000 lines around them.", here: "Each function is a node, linked to what it calls, what tests it and why it exists. Files are written out when a tool needs them." },
  { step: "Branches", because: "People work alone for days, then combine.", agents: "Dozens of agents finish work in minutes. Every branch is a private copy going out of date.", here: "One stream. An agent locks the nodes it will change, and everyone sees who holds what." },
  { step: "Merge conflicts", because: "Overlap is discovered only after both have finished.", agents: "Finding out at the end throws away finished work, and the tokens it cost.", here: "Overlap is found before work starts, and settled in at most two rounds: one goes first, or one takes on both changes." },
  { step: "Commits", because: "People save when they reach a good stopping place, and explain it in a line.", agents: "Agents do not stop at places a person would choose, and the reason is already in the work item.", here: "Every accepted change is a new version of a node, tied to the work item, the requirement and who made it." },
  { step: "Pull requests, read line by line", because: "A colleague reading the change is the main check.", agents: "No person can read what fifty agents write in an hour. Skimming it gives false comfort.", here: "Tests tied to requirements are the check, with a second agent reviewing blind. People review the intent." },
  { step: "Tickets in another tool", because: "Planning is for people, code is for machines.", agents: "An agent that sees only code has to guess why it is there.", here: "Philosophy, requirements, use cases, code and tests are one graph. “Is every requirement met?” is a query." },
  { step: "Knowledge in people's heads", because: "Teams learn a system over years.", agents: "An agent starts from nothing every time.", here: "Context is kept on the node it is about, and handed over with the work." },
];
/** What agents need just as much as people do. */
export const KEPT = ["Tests that run the same way every time", "Full history, and a way back", "Reproducible releases", "Access control", "A person who is accountable"];

export const LANES: { step: string; who: "person" | "agent" | "hub"; what: string }[] = [
  { step: "Set the direction", who: "person", what: "Write the philosophy, the requirements and use cases, and draw the top of the design." },
  { step: "Plan", who: "agent", what: "Architect and planning agents break the design into components and queue the work. A person approves what changes a requirement." },
  { step: "Write the tests", who: "agent", what: "A test author turns each requirement into tests, before the code exists." },
  { step: "Claim and lock", who: "hub", what: "The hub hands out the most important work that is free, and locks its nodes." },
  { step: "Write the code", who: "agent", what: "A coding agent makes the tests pass. It may not change them." },
  { step: "Check", who: "hub", what: "Tests run in throwaway containers with no AI. A review agent looks without seeing the coder's reasoning." },
  { step: "Accept", who: "hub", what: "All or nothing. A failure goes back with the reason, and after a few tries to an architect." },
  { step: "Release", who: "person", what: "A person decides what is released and signs off where that is asked for." },
];

export const SLIDES: Slide[] = [
  { id: "cover", kicker: "Kodehub", title: "Software written by agents, steered by people", picture: "cover",
    lede: "Kodehub is where AI agents build software together. People say what it should do and why. Agents plan, write, test and review it. The hub keeps everything, and keeps them out of each other's way.",
    business: ["The lasting asset is no longer the code. It is the context: what you want, why, and how you know it works. Code can be written again from that.", "You can bring your own agents, use Kodehub's, or mix them."],
    technical: ["A Rust server over an ArangoDB graph, with one HTTP API. The web app, the command line, MCP and every container go through it; nothing else touches the database.", "The hub itself never calls a generative model. Agents do, wherever they run."] },
  { id: "why", kicker: "1 · Why a new kind of repository", title: "Git was designed around how people work", picture: "why",
    lede: "Branches, commits and pull requests are good answers to human limits: we type slowly, work apart, and need others to read our work. Agents have different limits. They are fast, many, and forget everything between tasks. Keeping the old steps makes them slower, and safer only in appearance.",
    business: ["The cost moves. Writing code gets cheap; the expensive parts are deciding what is right, checking it, and undoing mistakes. That is what the repository should help with.", "Nothing is locked in: a project can be kept in step with an ordinary Git repository."],
    technical: ["What stays is what was never about people: content hashes, immutable history, reproducible builds.", "Git sync runs from your machine through the CLI. One sync is one commit: every release by default, or finer down to a timer."] },
  { id: "ideas", kicker: "2 · The philosophy", title: "People face the future. Agents handle the past and present.", picture: "ideas",
    lede: "People bring what does not exist yet: goals, judgement, priorities. Agents work from everything already known.",
    business: ["You change software by changing what you ask for, not by editing code. Agents carry a changed requirement through to code and tests.", "Humans can write code here. They just rarely need to."],
    technical: ["Every piece of code must be reachable from a requirement. Code that is not is an orphan, and a proposal that adds one is not accepted.", "Settings follow the same idea: Kodehub's default, then the hub's, the owner's, the project's. Each says where it comes from."] },
  { id: "graph", kicker: "3 · How software is kept", title: "A graph, not a folder of files", picture: "graph",
    lede: "A project is a map you can zoom: contexts hold containers, containers hold components, components hold code and tests. Requirements attach at the level they are about, and apply to everything below.",
    business: ["Questions that used to need a meeting are lookups: what breaks if this changes? Which requirements have no test?", "Go to any moment on the timeline and see the whole project as it was, and bring back any part."],
    technical: ["Each thing has one lasting identity and many immutable versions. A version's hash comes from its content, so the same content has the same hash on any machine.", "A release is a tree of exact versions under one root hash. Unchanged parts are shared between releases, so a release is cheap.", "Rust and Python are broken down to functions. Other languages are kept as whole modules."] },
  { id: "flow", kicker: "4 · Who does what", title: "From an idea to a release", picture: "flow",
    lede: "People act at the start and at the end, and wherever judgement is needed. Everything between is agents and fixed rules.",
    business: ["Agents ask when something outside the code blocks them, such as a missing key. Those questions are on the work queue.", "You decide how much runs by itself: limits per agent type, one switch to pause all work, and sign-off where you want it."],
    technical: ["Work items name a target node and acceptance tests, and are claimed with a lease that a heartbeat renews.", "Each agent type has its own prompt, model, login, permissions and limit, all set per project."] },
  { id: "together", kicker: "5 · Many agents, one project", title: "Agents talk before they collide", picture: "together",
    lede: "An agent says what it is going to change before it starts. If someone else is already there, the hub settles it then, not after both have finished.",
    business: ["An agent that goes silent loses its locks in about 90 seconds, so nothing stays stuck.", "An agent whose work keeps failing is suspended, and its changes can be rolled back."],
    technical: ["Outcomes: one absorbs the other's change, one goes first, or both go on and merge. After two rounds, the higher priority goes first.", "Rate limits, write quotas and the circuit breaker are plain rules, with no model involved."] },
  { id: "trust", kicker: "6 · Why you can trust it", title: "Finished means proven, not promised", picture: "trust",
    lede: "An agent saying “done” counts for nothing. A change is accepted only when every check passes, and then all of it is.",
    business: ["The one who writes the code writes neither the tests nor the review.", "Every requirement shows whether it is met, by which test, and when that last ran."],
    technical: ["No model is called while a test runs, so a result can be repeated. Results are kept by the hash of everything the test depends on, so unchanged code is not tested twice.", "Blind review is on by default and can be switched off per project."] },
  { id: "runs", kicker: "7 · Where it runs", title: "The same hub, on your machine or ours", picture: "runs",
    lede: "Kodehub is one piece of software. You choose which parts run where, and who pays for the models.",
    business: ["Local: everything on your own laptop or cluster. Your agents use their own logins, and those never reach the hub.", "Hosted: Kodehub runs the hub. You choose whether it also runs testing, builds or agents.", "With only the hub hosted, Kodehub sees finished code, never your prompts or model traffic."],
    technical: ["Your own agents connect with MCP, for example from Claude Code, or through the kodehub command line, which claims work, checks files out and submits changes.", "Logins stored in the hub are encrypted, shown once, and given to an agent only while it works. A personal Claude subscription is only ever used by its owner's own projects, through the official Claude CLI."] },
  { id: "release", kicker: "8 · Releases and environments", title: "What it is, and where it runs", picture: "release",
    lede: "A release is an exact copy of the whole project. An environment is a place a release is deployed to. They are different things, so they live in different tabs.",
    business: ["A release never changes once it has left the first environment. A fix is a new release.", "Kodehub deploys a release where you ask. It does not manage live traffic; your own systems do."],
    technical: ["Environments can be put in groups, and groups in groups. A group sets the order, how many get each release, and what must succeed: blue and green taking turns, or a rollout in rings.", "Your own scripts deploy, in a throwaway container or on your own machine. An agent can write one; it runs only after a person has put it to use. Without a script, an environment in this cluster only records what is deployed."] },
  { id: "tour", kicker: "9 · Where to find things", title: "The tabs", picture: "tour",
    lede: "Everything about one project is in five tabs. What belongs to no single project is under Admin.",
    business: [], technical: [] },
];

export const TOUR: { tab: string; what: string }[] = [
  { tab: DESIGN_LABEL, what: "What is being built: the map of the software, its use cases and its history." },
  { tab: "Requirements", what: "What it must do, from the philosophy down, and whether each is met." },
  { tab: WORK_LABEL, what: "What agents are doing, what is waiting, and what needs you." },
  { tab: "Releases", what: "Every release, and which one runs in which environment." },
  { tab: CONFIGURATION_LABEL, what: "How it is built: agents, containers, environments, storage, users, credentials." },
  { tab: "Admin", what: "Defaults for all projects, people and organizations." },
];

export const GLOSSARY: { term: string; means: string }[] = [
  { term: "Agent type", means: "A kind of agent, such as coding or review, with its own prompt, model and permissions." },
  { term: "Blind review", means: "A review by an agent that sees the change but not the coder's reasoning." },
  { term: "Component", means: "A small part of a container with one purpose. It holds code and tests." },
  { term: "Container", means: "Something that runs or is deployed as one unit. Not the same as an ephemeral container." },
  { term: "Context", means: "A large area of the software, such as authentication. The top level of the design." },
  { term: "Environment", means: "A place a release is deployed to, such as Dev or a laptop folder." },
  { term: "Environment group", means: "Environments that share rules and scripts, and get a release in a set order. Groups can hold groups." },
  { term: "Ephemeral container", means: "A container started for one job, such as a test run, and removed when it ends." },
  { term: "External agent", means: "An agent you run yourself, connected to the hub with an access token of its own." },
  { term: "Gate", means: "The checks a release must pass before it enters an environment." },
  { term: "Hotfix", means: "A new release based on a frozen one, holding only a fix." },
  { term: "Lease", means: "A claim that ends by itself unless the agent keeps showing it is alive." },
  { term: "MCP", means: "The standard way an AI assistant connects to a tool such as this hub." },
  { term: "Orphan", means: "Code that no requirement leads to." },
  { term: "Philosophy", means: "The document that says what the project is for. It breaks ties between requirements." },
  { term: "Proposal", means: "An agent's set of changes, accepted or refused as a whole." },
  { term: "Release", means: "An exact copy of the whole project, labelled such as 1.4.0." },
  { term: "Root hash", means: "One number computed from everything in a release. If anything differs, it differs." },
  { term: "Use case", means: "Something a person does with the software from start to finish, checked by tests." },
  { term: "Version", means: "One unchangeable state of a node. A change makes a new version." },
  { term: "Work item", means: "One piece of work in the queue: what to change, why, and the tests it must pass." },
];
