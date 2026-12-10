# Kodehub UI Feedback: Update Guide for Claude Code

Dec 1, 2026 · @Stephen

This guide turns Stephen's review of a new Kodehub build into changes Claude Code can make. It layers on the existing code and the v0.1 spec, and the existing graph rendering stays. Item names are the labels Stephen read aloud, so confirm each against the real UI during the audit.

## Ground rules

- Audit first: for each item, find the code that owns it, say whether it matches the feedback, then change it in small steps.
- Where Stephen did not understand a label, the fix is an explanation (a help icon), not deletion, unless he said remove.
- Where this guide conflicts with the v0.1 spec, this guide wins. Conflicts are listed in the last section.
- Prefer fewer clicks, information inside the graph, and overlays over forms, side panels and extra tabs.

## 1. Settings tab fixes

- **1.1 Password manager prompt.** Opening Settings triggers the browser's password manager, probably from a credential field or another box that looks like a password. Find the field and stop it: use `autocomplete="off"` or `"new-password"` on secret fields, avoid `type=password` unless it is a real secret, and give inputs distinct names. Done when Chrome and Safari show no prompt on opening Settings.
- **1.2 Remove "How engaged do you want to be?"** This is the selector with context, container, plan, plans and none. Delete it from the UI and stop reading it. New rule: anything a human has not defined on the design graph is fair game for agents once planning or coding starts.
- **1.3 Agent backend.** The options are Claude Code, API and Recorded. Claude Code and API are clear. Recorded is not. Explain it in its help text (the README describes it as a demo replay that needs no credentials, so verify that), or hide it behind a demo or dev mode.
- **1.4 Rework label.** Change the label to "Rework cycles before escalating to an architect agent".
- **1.5 Help icons everywhere.** Add a very small question-mark icon to every setting, opening a short explanation: what it does, what the default is, what turning it on or off changes, and when to change it. Example: "Require a blind code review before promotion" must explain what a blind review is, how it works and what it costs, because seven words are not enough to decide.
- **1.6 Agent concurrency caps and Test cadence.** Both are raw JSON strings today. Replace each with a dynamic list of rows the user can add and remove. Agent caps: an agent type (choose from the defined agent types, including custom ones) plus a number. Test cadence: a level (code, component, container, context, project) plus an interval with a unit. Validate input, and keep the stored shape compatible with what exists.
- **1.7 "New project starts the kickoff chain."** Stephen read this as: creating a project starts processing at once, which he considers dangerous. Make the default off. Creating a project must not start agents; the user starts the build explicitly. Add help text saying exactly what the kickoff chain does. If the setting already behaves this way, only the help text changes.

## 2. Two graphs: Design and Configuration

Stephen wants the Settings tab, the Releases tab and the Use Cases tab folded into two graphs. The Design graph is what we are building. The Configuration graph is how we are building it.

- **2.1 Rename Settings to Configuration**, shown as a labeled property graph rather than a long page of labels and values. The project is a node. Attached to it are agent type nodes, test schedule nodes, a backup node, and further nodes the user can add. Worker or test container nodes attach to a schedule, one node per allowed container if the cap is small, or one node standing for several.
- **2.2 Move agent concurrency caps into the agent type nodes.** Today the caps sit apart from the Agent types section, and Stephen sees no reason for that. A cap is a property of the agent definition.
- **2.3 Fold Releases into the Configuration graph.** One project has many project versions (releases), and today the tab shows a single entry, "R1 current". Show releases as nodes attached to the project. Use the releases and versioning model from the earlier Claude Code prompt, and remove the separate tab.
- **2.4 Fold Use Cases into the Design graph** as a node type, and remove the separate tab. Requirements also live on Design graph nodes (see section 3).
- **2.5 Editing.** Each node in either graph is edited in an overlay next to the node, not a side panel. Keep the existing graph rendering and the time slider.
- **2.6 Rename the Map.** "Map" is the wrong name. Stephen suggested project architecture, or project design and code, since the graph goes all the way down to the code. Use "Design" unless something better fits, keep the label in one constant so it is easy to change, and record the choice for him.

## 3. Design graph (the former Map)

The goal: create nodes and edges freely and intuitively, with as few clicks as possible, from a high-level design to something the build engine can start on.

- **3.1 Context menu on nodes.** Right-click, control-click or two-finger click on a node opens a menu of what can be done to it: add a child (context gets a container, container gets a component, component gets code), add a test, add a requirement (business or technical), add a use case, and create an edge to another node. Clicking the requirement pill (business and technical counts) should also offer add requirement, so the pill and the menu do the same job.
- **3.2 Requirements popup.** Today it opens on the left, which Stephen does not like, and it dumps the whole philosophy document in light gray italics under the node's two requirements. Stop printing the philosophy text. Show a link labeled something like "Philosophy (used as tiebreaker)" that opens it separately. Open the requirements as an overlay next to the node, in line with the spec's rule against side panels (8.3).
- **3.3 The "path of" pill.** A pill reading "path of: data survives the loss of a machine" confused Stephen, and he may have seen it only because the graph is sparse. Do not redesign it. Add a tooltip saying what the pill means, and check that closing and reopening it behaves consistently.
- **3.4 Keep as is.** Find, auto layout by context and container, the time slider, the bottom status bar (environment, working state, Claude Code agent login), the buttons and the terminal.

## 4. Suggested order

1. Quick fixes: password manager prompt, remove the engagement selector, rework label, kickoff default off, philosophy text out of the requirements popup.
2. Help icons and the explanation text for every setting.
3. Replace the JSON fields with add-and-remove row editors.
4. Context menu and fast node and edge creation on the Design graph.
5. Merge Settings, Releases and Use Cases into the two graphs, then rename tabs.

## 5. Conflicts with the v0.1 spec and open questions

- **Kickoff chain.** Spec 14.2 starts the chain automatically when a project is created. This guide makes it off by default and started by the user.
- **Human engagement.** Spec 4.5 and 11.2 mention a project setting for how engaged the human wants to be. This guide removes it. The spec's rule that new contexts wait for human approval is not mentioned in the feedback, so keep it unless Stephen says otherwise.
- **Tabs.** Spec 8.4 lists separate screens for use cases and releases. This guide folds them into the two graphs.
- **Names.** Confirm the new names for the Map and for Settings (Configuration) with Stephen, and record the choice in the repository.
- **Recorded backend.** Confirm what it does before deciding between a help text and hiding it.
