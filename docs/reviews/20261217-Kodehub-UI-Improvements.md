# Kodehub UI/UX Improvements: Implementation Spec

Source: verbal walkthrough of the Kodehub application by the product owner (Stephen). Notes were dictated while clicking through the UI and have been cleaned up and grouped by area. The application name is **Kodehub** (spelled with a K).

## How to use this document

- Each item has an ID so it can be tracked and referenced in commits or PRs.
- "Observed" describes current behavior. "Desired" describes the target behavior.
- Items marked **[CONFIRM]** are places where the owner was unsure or hasn't verified the current behavior; check the code before changing anything.
- Items marked **[DESIGN DECISION]** leave some latitude; pick a sensible, consistent approach and document it.
- **Verify all UI changes visually with Playwright** (the owner explicitly asked for this). Several issues below are layout bugs (overlap, clipping, wrapping) that only show up when rendered. Test at multiple zoom levels on the design graph.
- Cross-cutting principle: **no control should ever sit on top of text**, and every info bubble, pill, and lightbox should be built from shared components, defined once and reused.

## Suggested implementation order

1. Cross-cutting components and conventions (Section 1): shared hover-help, pills, lightbox shell, icons, colors.
2. Global shell: headers, navigation, user menu, footer (Sections 2–4).
3. Project selection and the project/graph landing flow (Sections 5–6).
4. Design graph visuals and layout (Sections 7–8).
5. Lightboxes by node type (Sections 9–10).
6. Requirements, Work, Configuration, and Releases tabs (Sections 11–15).
7. Test scheduling (Section 14) and Agents (Section 13), which need some backend work.
8. Infrastructure items (Section 16).

---

## 1. Cross-cutting conventions and shared components

### 1.1 Replace "?"-in-a-circle help bubbles with a shared hover-help component
- **Observed:** Small circled "?" icons are scattered through lightboxes. Clicking one expands a text block inline, which takes up layout space, collides with neighboring controls (for example, a dropdown), and gets squished and unreadable. Many lightboxes (git sync, agent types, environment nodes, test containers, release nodes, external agents) show a node name, then a line break, then one or two "?" icons on their own lines.
- **Desired:**
  - Remove the click-to-expand "?" paradigm everywhere.
  - Build **one** reusable hover-help (tooltip/popover) component: visually polished, consistent, floating above content (never reflowing or overlapping controls), dismissed as soon as the pointer leaves.
  - Use it for every place help text currently appears.
- **Hover delay is user-configurable** (see 3.3). Default delay: ~2 seconds. In tutorial mode (see 1.2): ~0.25 seconds.

### 1.2 Tutorial mode
- **Desired:** A user-level toggle, "Tutorial mode" / "Show me what everything means" (located in the user menu, see 3.2).
- When on, hover-help appears almost immediately (about 0.25s) and shows explanations for terms like "#secure-authentication" (see 9.8), "at risk", "merge candidate", and so on.
- When off (experienced users), the UI is uncluttered and help appears only on slow hover or not at all, per the user's hover-delay setting.

### 1.3 Standard rule: nothing overlaps anything
- No selector, dropdown, button, or icon may be painted over text. This was observed repeatedly in Configuration-graph lightboxes (git sync, external agents, and others). If space is tight, enlarge the lightbox or restructure its layout. Do not stack controls on text.

### 1.4 Consistent small-info pills
- Small status/metadata values (for example, release "open", "function", "rust", "at risk", environment "dev") should be rendered as **pills** in a consistent location (upper right of the lightbox or the header row), not as plain inline text on their own lines.

### 1.5 Icons for node types
- **Desired:** Give each node type a small, distinct icon displayed on the node and in its lightbox title.
  - Agents: robot icon.
  - Processes (git sync, backups, object store, etc.): gear icon.
  - Provide icons for the C4 levels, test nodes, releases, environments, ephemeral containers, and so on.
  - The project node may not need an icon (owner was unsure).
- Use the same icon set in the graph, the legends, and the lightboxes.

### 1.6 Clearer placeholder/example text in "add" forms
- **Observed:** Adding a requirement, constraint, example, or edge case shows gray placeholder text such as "A rule or limit". This is only marginally helpful.
- **Desired:** Placeholder text should say what the field is **and** give a short concrete example, for example "A rule or limit, e.g., 'Only applies to admin users'". Apply this to every add form: intent, constraint, example, edge case, out-of-scope, and others. The goal is to show the user what "good" looks like.

### 1.7 Lightbox reuse
- Wherever a detail panel can be a lightbox, reuse the same lightbox shell (see 5.x, 11.3). Keep behavior consistent: open on click, stack on top of a parent lightbox, and returning to the parent when closed.

---

## 2. Global header (top bar) and navigation

### 2.1 Logo and app name are not clickable
- **Observed:** The Kodehub icon (upper left) does nothing. The app name "Kodehub" next to it also does nothing.
- **Desired:** Both are hyperlinks to the top-level "All projects" page (project list).

### 2.2 Top bar shows project-specific data on the All Projects page
- **Observed:** On the All Projects page, the top bar still shows "philosophy" and the beginning of a project's philosophy document text. On the right it shows pills like "0 of 2 passed", "2 at risk", and "0 open proposals". In the all-projects context these are meaningless.
- **Desired:**
  - Nothing project-specific appears on the All Projects page, in the header or anywhere else on the page.
  - Project-specific status pills and the philosophy text appear only when a project is selected, and live in a project-level area (secondary/tertiary header), not the global top bar.

### 2.3 "Live" indicator
- **Observed:** A green dot labeled "live" is at the far upper right. It is unclear what it means.
- **Desired:** If it indicates that the Kodehub service/application (running on Kubernetes) is live, keep it but **move it to the upper left**, grouped with the app-level (above-project) items such as the logo and app name. If it was meant to be project status, remove it.

### 2.4 Header structure is confused overall
- **Observed:** Items that conventionally belong in the topmost header (account/user, sign out) sit on the secondary header, while project-specific items sit on the primary header.
- **Desired header hierarchy:**
  - **Primary (global) header:** logo and app name (left), live status (left), user menu (far right).
  - **Secondary (project) header:** project selector and project-level navigation tabs (design, requirements, work, configuration, and others).
  - Tertiary header or in-page controls for anything more specific.
- Nothing project-specific in the primary header. Nothing account-related in the secondary header.

---

## 3. User menu

### 3.1 Current behavior
- Clicking the user name ("Stephen") shows only a time zone setting. A separate "Sign out" button is always visible on the secondary header.

### 3.2 Desired: standard user context menu
- Clicking the user name opens a dropdown menu with, at minimum:
  - **Settings**: all user-specific (not project-specific) settings: time zone, display name change, tutorial mode toggle (1.2), hover-help delay (3.3), and others.
  - **Security**: for now, change password. Add other security options if appropriate.
  - **Sign out**: always the **last** item in the menu.
- Remove the standalone "Sign out" button and the standalone account link from the secondary header.

### 3.3 Hover-help delay setting
- In user Settings, add a slider "Hover help delay" with discrete stops: instant, 0.25s, 0.5s, 1s, 2s, 3s, 4s, 5s, 10s, never. Applies to the shared hover-help component (1.1).

---

## 4. Footer / status bar

### 4.1 Footer items are project-specific but shown globally
- **Observed:** On the All Projects page the footer shows a time, an environment selector (dev/test/QA/prod), agent backend ("Claude code"), agent login ("Claude login default"), model, "releases", and a terminal. The owner set the environment to "prod" on All Projects and got "nothing deployed", and asked what exactly he was setting.
- **Desired:** On All Projects, the footer contains **only** items that apply to every project at once. Remove or hide project-specific items there. Show them only when a project is selected.

### 4.2 Time component
- Does nothing. **[CONFIRM]** whether it is supposed to do something. Remove it if it has no purpose.

### 4.3 Agent backend / login / model should move to agents
- **Observed:** Clicking "Claude code" (agent backend) does nothing. "Claude login default" has no way to configure it. The model (e.g., Claude Sonnet 5.5) is shown in the footer.
- **Desired:** These three settings belong **per agent**, not in the footer:
  - **Harness/backend** (today: Claude Code; later possibly Codex/OpenAI).
  - **Login/credential set.**
  - **Model.**
- Provide an "Agent default" configuration (can itself be a node/agent in the configuration graph) that applies to any agent that doesn't override these values.
- This enables, for example, a Claude-based coder and an OpenAI-based reviewer, or reviewer A on Claude and reviewer B on OpenAI.
- See also 13.x. Remove these from the footer, or make footer items link to the relevant agent configuration.

### 4.4 Footer "Releases" button does nothing
- **Desired:** It navigates to a **Releases tab/page** listing all releases (see 15.1).

### 4.5 Terminal and "Connect Claude Code" button
- The terminal pop-up works and the owner likes it.
- **Bug:** The "Connect Claude Code" button runs `claude mcp add ...` and fails with `claude: command not found`. Claude Code is not installed in the environment Kodehub runs in.
- **Desired:** Ensure Claude Code is installed in the Kodehub server/container image so the terminal and the connect button work.

---

## 5. Projects list and project selection flow

### 5.1 "All projects" selector behaves wrongly
- **Observed:** Choosing "All projects" from the project dropdown shows the All Projects page but then re-selects "My first project". There is no way to be in a state with no project selected.
- **Desired:**
  - Selecting "All projects" sets the dropdown to "All projects" and stays there.
  - Selecting a project from the list or from the dropdown navigates to that project and updates the dropdown, and vice versa (the two controls stay in sync).

### 5.2 Hard refresh jumps to the first project **[CONFIRM]**
- **Observed:** After a hard refresh while on a project's design page, the app went back to "My first project". Some layout changes were kept and others were lost. Determine whether the selected project and node positions persist across reloads. They should (see 8.3 and 15.x).

### 5.3 Secondary-header icon has a stray hover highlight
- **Observed:** The icon button left of the project selector (tooltip: "Project page: what this project is, its releases and documents") highlights a region wider than the icon on hover, suggesting a hidden wider button behind it.
- **Desired:** Remove the oversized hover highlight. The icon alone should be the hit target. Keep the tooltip text.

---

## 6. Project landing page and the graph-first model

### 6.1 Current project page is confusing
- **Observed:** Clicking a project lands on an unlabeled page showing the project name, "philosophy" text, "Explore the code", and contexts (for example "authentication" and a container). No guidance on what the page is or what to do. "Edit" and "Edit children" do not explain what they edit. Once the user clicks "Design graph", this page disappears with no way back except All projects, then the project again.

### 6.2 Desired: send users straight into the graph
- Clicking a project from the projects list opens the **design graph** (high-level fit-to-view of the whole graph). Users zoom in for detail or click nodes for lightboxes.
- Move any content from the old project page that isn't represented in the graph into the graph or a node lightbox, then remove the old page.

### 6.3 Add a project node to the graph
- Add a **project node** as the highest-level node in the design graph (either a container-style node holding contexts, or a free-floating node that contexts connect to). **[DESIGN DECISION]**
- Clicking it opens a project lightbox, as large as needed, holding project-level information (philosophy, project settings, test schedule, releases summary, and so on), with clear hierarchical navigation so users understand what goes where.
- This replaces the need for the separate project setup page.

### 6.4 Guidance for users
- Ensure every page or panel has a title and brief explanation. The current project page had none.

---

## 7. Design graph: visual design

### 7.1 Distinct visual styles per level
- **Observed:** Context, container, component, and code nodes all look alike (same yellow edge, bluish background), except code, which is a dull yellow-brown. Test nodes look like code nodes.
- **Desired:**
  - Give context, container, component, and code clearly different colors/styles.
  - Give **test** nodes a distinct neutral style (for example light gray) indicating "not part of the application proper".
  - Provide an accurate legend (see 12.x for the configuration graph).

### 7.2 Status pills clipped at the left edge when zooming
- **Observed:** On context/container nodes, the "In build" pill with a blue dot is left-justified and starts clipping outside the node's edge as the user zooms in.
- **Desired:** Add margin, or adjust positioning with zoom, so pills never clip against or beyond the node boundary.

### 7.3 Component pills wrap and look right-justified
- **Observed:** At a mid zoom level, context and container pills are left-justified, but component pills are crowded and wrap onto a new line, appearing right-justified. Content includes: "Ready to test", "0 of 8", "B and T" requirement counts (business 0 / 1 with children; technical 0 / 0), "Documentation: none yet", and "Not built yet". When zoomed in, everything looks left-justified again.
- **Desired:**
  - Consistent alignment across all node levels.
  - Pills should not overflow their node at any zoom level.
  - Shorten the "Ready to test" label to "Test ready" (saves ~4 characters). Also verify the wrapping is actually fixed at the problem zoom levels, and fix alignment so wrapped content does not appear right-justified.
- The owner offered screenshots if needed.

### 7.4 Pill placement consistency across levels
- **Observed:** At the code level, context/container/component pills sit inside the node, while code-node pills sit outside, on top of a separate small container.
- **Desired:** Pick one placement (inside or outside) and use it consistently for all levels. The owner doesn't care which, but it must be consistent. Inside is preferred if feasible.

### 7.5 Node labels in the graph
- Nodes should visibly show their type/class (via icon and/or label), not just color. See 1.5.

---

## 8. Design graph: layout and behavior

### 8.1 Children overlap when zooming in, are far apart when zoomed out
- **Observed:** Two components default to far apart. If the user drags them close together at the high level, zooming in to reveal code makes them overlap (the lower one sits mostly inside the upper). If the user drags the lower one next to the upper at the detailed zoom and zooms back out, they are far apart again.
- **Desired:**
  - When zooming in and expanding to the next detail level, push sibling nodes apart so they never overlap. When zooming out and collapsing, bring them back together.
  - Exact placement does not need to be preserved; nodes may shift.
  - Likely also affects multiple containers under one parent.

### 8.2 Snap to grid
- Add snap-to-grid for node dragging. This simplifies overlap avoidance (pushing nodes down or aside) and tidies the layout. Free-floating is "fun" but impractical.

### 8.3 Position persistence is inconsistent
- **Observed:** After a hard refresh, some manually moved nodes stayed and others reset.
- **Desired:** Persist node positions reliably (see also the save-positions option in 8.4).

### 8.4 Auto-layout controls (also for the Configuration graph, see 12.7)
- **Desired:** A "Layout" button/menu with:
  - **Layout** options: top-down, left-to-right, hierarchical, best fit, and so on.
  - **Adjustments**: **minimize line crossings** (move nodes to reduce edge crossings, ideally to zero; nodes need not be left-aligned or grid-aligned beyond this).
  - A checkbox "Save positions I place nodes in" so manual arrangements are remembered.
- Rationale: the owner showed that moving one node eliminated many crossings, and that a zero-crossing arrangement exists. The default layout is always the same and not crossing-aware.

---

## 9. Lightboxes: general and per node type

### 9.1 Context/container/component lightboxes: title and type label
- **Observed:** The node name is the title, followed by a full-width pill showing the type (for example "Component"). The highlight-the-whole-node behavior when clicked is good and should stay.
- **Desired:**
  - Title format: **"Type: Name"**, for example "Context: Authentication", displayed slightly larger (~10% bigger) so it reads as a title.
  - Remove the full-width type pill (the type is now in the title). The type must be obvious without relying on color alone.
- Code lightbox does not need this, but a "Code: <name>" style title is acceptable for consistency. **[DESIGN DECISION]**

### 9.2 Code lightbox: duplicate close button
- **Observed:** Two close buttons appear at diagonal corners (likely nested outer/inner containers each with their own).
- **Desired:** Keep exactly one close button.

### 9.3 Code lightbox: "Run now" should be a real button
- **Observed:** "Run now" is plain text; next to it a message such as "Not runnable. Is a method that needs an instance." is shown.
- **Desired:**
  - Render "Run now" as a button (small button or pill), disabled when not runnable, with the reason in a hover-help.
  - Make the not-runnable explanation clearer.

### 9.4 Code lightbox: environment indicator placement
- **Observed:** "Env: dev" is right-justified on the same line as "Run now".
- **Desired:** If it is purely informational (the owner believes it is: environment is set in the footer and promotion is a release-level operation), move it to the header pills with "function / rust / at risk". **[CONFIRM]** that it is not interactive.

### 9.5 "At risk" is unexplained
- Add hover-help explaining "at risk" and other status terms.

### 9.6 Clicking a dependency can place the lightbox on top of the target node
- **Observed:** Clicking a dependency navigates to that node (good), but the lightbox can end up painted over the target node, hiding it, and cannot be moved. Seen when zoomed out just enough for code to show.
- **Desired:** After navigating, ensure the lightbox is positioned so it never overlaps the focused node. Reposition the lightbox or pan the view. Consider making lightboxes draggable.

### 9.7 Clicking a test in a code lightbox is slow and destructive
- **Observed:** There is a 3–4 second delay with no feedback; then the code lightbox closes and a test lightbox opens near a node that is invisible when tests are hidden. Closing it loses the user's place in the code.
- **Desired:**
  - Open the test lightbox **on top of** the code lightbox, exactly like clicking a requirement does. Closing it returns to the code lightbox.
  - Do not navigate/pan to the test node.
  - Investigate and fix the 3–4s latency; show a loading indicator for any wait.

### 9.8 Unexplained tags
- **Observed:** Under "requirements served", a pill like "#secure-authentication" is unexplained.
- **Desired:** Hover-help (tutorial-mode-aware) explaining what tags mean.

### 9.9 Version history rows should be clickable
- **Observed:** Version history looks informational. Tests, dependencies, and requirements are hover-highlighted clickable rows, but version history is not.
- **Desired:** Make version history rows the same kind of clickable rows, opening a view of that past version.

### 9.10 "Text view" label
- **Observed:** The bottom section of the code lightbox is labeled "Text view" and shows the function text (for example, "self users get username dot cloned") with an edit button. It's unclear.
- **Desired:** Rename to **"Code"** or **"Code view"**.

### 9.11 Descriptions and context/container/component lightboxes
- They include add component / add test / add requirement / add use-case actions. The owner was undecided whether they should be more differentiated by level. **[DESIGN DECISION]** Make sure each level shows only actions relevant to it, with clear labels.
- **Add-component flow from a container lightbox** was being tested when the walkthrough was interrupted; verify it works end to end and note any issues. **[CONFIRM]**

---

## 10. Requirement and merge/orphan workflows

*(These came from the Requirements tab walkthrough.)*

### 10.1 Merge candidate lists are not actionable
- **Observed:** A "merge candidate" entry appears in a maintenance list with no context. It's unclear what it relates to or what to do.
- **Desired:**
  - Show the merge candidate as an expandable (accordion) group listing **all** the items that could be merged (two or more requirements).
  - Each listed item opens the standard requirement lightbox when clicked.
  - Provide clear merge controls ("merge this way / that way", or equivalent) in the group.
  - A "Show in graph" button for navigating to the nodes.

### 10.2 Orphans and other maintenance categories
- Same pattern for **orphans** and other maintenance categories (the owner has none to test with, so verify against fixtures): show the category, the full details of the item, open the standard lightbox on click, and provide a recommendation with an action button (for example, an orphan gets an **"Expire"** button). Include "Show in graph".

### 10.3 Requirements tab layout labeling
- **Observed:** Below the philosophy document the screen splits in two. Left: the requirements list (clear). Right: an **unlabeled** detail panel that changes when a requirement is clicked.
- **Desired:** Title the right panel with the selected requirement's title. Alternatively (preferred direction from the owner): clicking a requirement opens the standard requirement lightbox in that space.

### 10.4 Tests button on requirements tab
- The "Tests" button worked ("9 out of 9 tests passed"). No change needed. Keep.

### 10.5 Time slider
- **Observed:** A time slider at the bottom of these views does nothing.
- **Desired:** Check whether it's broken or just has only one time point to show. **[CONFIRM]** Fix or hide it when there is no history.

---

## 11. Work tab ("Work queue")

### 11.1 Rename
- Rename the tab, header, and page title to **"Work queue"**.

### 11.2 "Agents at work"
- Shows "No agents connected through the CLI". Owner expects it to make more sense in real use. No change except make sure the empty state is explanatory.

### 11.3 Bottom-right "Agent team" panel
- Lists orchestrator, tester, coder, reviewer (more may be added). Information is good.
- **Unclear sections:** "Proposals", "Orchestrator", "Decisions" are unexplained. Add titles/explanations (and hover-help).

### 11.4 Cost and subscription usage header
- Keep the existing "$0 spent" display.
- **If** the Claude connection is a **subscription** (not API), also show the **5-hour** and **7-day** usage limits, for example "50% of your 5-hour limit remaining; 20% of 7-day limit used". This info is available from API responses (the owner has examples).
- **Subscription naming:** when saving a subscription credential, allow a user-provided **name** (consultants may have several subscriptions tied to different clients). Show the active subscription's name as a small pill/bullet in the work header so the user can instantly verify which is in use.

### 11.5 Clickable agents
- Clicking an agent (orchestrator, tester, coder, reviewer) opens a **lightbox to configure that agent** in place (see Section 13).

### 11.6 "All agents" pseudo-agent
- Add a hard-coded pseudo-entry at the top of the agent team: **"All agents"**, which opens project-wide agent settings: per-type maximums (for example 3 coders, 1 tester, 1 orchestrator, 2 reviewers) plus a **global cap on total simultaneous agents** (for example 5). The global cap avoids having to artificially constrain per-type maximums.

### 11.7 Agent ownership model **[CONFIRM]**
- The owner believes agent team setup and all agent settings belong to the **project**; an agent definition may be shared between projects, but its configuration/settings do not traverse projects. Verify against the current behavior and implement or flag any discrepancy.

---

## 12. Configuration tab and graph

### 12.1 Legend
- **Observed:** The legend is at the bottom in a tiny font, and it is incomplete (for example, orange nodes are not in it).
- **Desired:** Make the legend readable, complete, and ideally next to or integrated with the node icons/labels (see 1.5). Every color/type used must appear.

### 12.2 Node lightboxes are broken (git sync, external agents, and others)
- **Observed:** Example: "git sync" lightbox shows the name only, with no type indication; a "?" icon on its own line; a "Sync to" dropdown rendered **on top of** its own description; another "?" next to the selector clobbering a long description.
- **Desired:**
  - Show the node type (and icon) on every lightbox.
  - No overlapping controls (see 1.3). Make the lightbox larger if needed.
  - Convert help bubbles to hover-help (1.1).
  - A name is needed for this class of node (git sync, backups, object store). Suggested: **"Process"** or "Operation"; the owner asked for a sensible name. **[DESIGN DECISION]**

### 12.3 Project node
- Shows "20 settings"; the owner doesn't see the value. Replace with "Project" plus the project's name.

### 12.4 External agents lightbox
- A selector sits on top of the descriptive text. Fix per 1.3/12.2.

### 12.5 Agent type nodes (purple)
- Lightbox already labels type ("agent type: architect"), which is good. Fix the help-bubble and layout problems.

### 12.6 Ephemeral containers node
- **Observed:** Test schedule "has children": backup, credential verification, project, and Rust/Python/browser test containers. Confusing and redundant. The test containers' lightboxes show only information, with no actionable controls, and have the squished "?" problems.
- **Desired:**
  - Remove the test-schedule node from the configuration graph (test scheduling moves into each C4 object's lightbox, see Section 14).
  - Introduce a parent node **"Ephemeral containers"** with N children, each an ephemeral container definition. Each definition has a purpose (testing, agent use, development, and so on), language (Rust, Python, browser, and so on), requirements, the image to use (internal image registry, Docker Hub, or other), and so on.
  - Rust/Python/browser test containers become children of it.

### 12.7 Layout and persistence for the Configuration graph
- **Observed:** Many overlapping lines. User-moved nodes were reset to the default layout after clicking "Deploy".
- **Desired:**
  - Persist node positions (save per project/user) and do **not** reset after actions such as deploy.
  - Same layout controls as the design graph (8.4): layouts (top-to-bottom, left-to-right, hierarchical), adjustments (minimize overlap), and "save positions I place nodes in".

### 12.8 Environments
- **Observed:** The "dev" environment node shows just "dev", a "?" bubble, and "running –". No real information. The flow of promotion (release → dev → test → QA → …) is unclear, and Ctrl-clicking nodes does nothing different. It isn't clear how to edit anything.
- **Desired:**
  - Show the information fields/labels in environment nodes even when nothing is deployed yet (for example: current release, status, last deployed, and so on), so the user can see what information will appear.
  - Make it clear whether the chain defines **what promotes to what**. Customers without a pre-prod environment must be able to remove that node.
  - Provide actual ways to edit the environment chain.
  - A workflow design is still needed for promoting releases through environments. **Needs further design.**

---

## 13. Agents configuration

### 13.1 Compute / concurrency on agent type nodes (for example "coding")
- **Observed:** The "Compute" setting (default "small job") is hard to understand ("how much processor and memory each agent of this type is given…"). The concurrency control is separate.
- **Desired (direction):**
  - Put **"At most N jobs at once"** and **Compute** adjacent, because they are interrelated.
  - Make **"Automatic"** the default for compute: the system looks at the cluster Kodehub runs on (available memory/CPU) plus the concurrency requested and the other workloads, and sizes each agent. This will need backend work. At minimum, add the "Automatic" option and an estimation strategy.
  - Keep a manual override.

### 13.2 Startup prompt
- Provide a way to **view the built-in role prompt**: a read-only text area or button showing the actual startup prompt the agent uses (alongside the editable custom portion).

### 13.3 Per-agent harness, login, model
- See 4.3: each agent has its own harness/backend, credential set (login), and model, with an "Agent default" fallback.

### 13.4 "Who does the work"
- The existing choice (Kodehub's own agent, or the user's own agents via the Kubernetes CLI) is fine. Keep.

---

## 14. Test scheduling

### 14.1 Move the scheduler into each C4 object's lightbox
- **Desired:** A **test schedule** section in the lightbox for **project, context, container, component, and code**, rather than a separate configuration-graph node. Remove the separate "Test schedule" node from the config graph (a separate graph node may optionally remain; the owner is fine either way as long as the UI is easier).
- Example uses: test the whole project daily; test a volatile component every 12 hours; test a stable container monthly; test an open-source container weekly.

### 14.2 Cleanup of the current test schedule UI
- Remove "from default" (unclear) and the redundant "Test cadence" label vs. "Test schedule".
- Level rows (code, component, container, context, project): replace single-option dropdowns with plain labels. The levels are fixed. No add/remove-level controls.
- Each level: **off**, or "every X hours/days/…".

### 14.3 Parent runs count toward child cadence
- **Problem:** Testing a project daily also tests all its containers, so a container scheduled every 6h would actually run ~9 times a day (project once + context 2x + container 6x).
- **Desired:** Add an option **"Parent test runs count"** (on by default; can be turned off). When a parent's run includes the child and the child's tests pass, that run satisfies the child's cadence ("don't ever go more than N hours between tests"), so the next scheduled child run is computed from the latest successful run, parent or own.

### 14.4 "Test every time it's updated"
- Add a button/option on code (and probably other levels) to test on every update, in addition to time-based schedules.

---

## 15. Releases

### 15.1 Releases tab and footer link
- Add a **Releases tab** showing all releases and which environments each is currently deployed to. Filters: all releases; releases currently tied to an environment (for example five environments → five releases); upcoming releases; and so on.
- The footer "Releases" button should navigate here (see 4.4).

### 15.2 Release creation workflow
- **Observed:** The release node lightbox shows "0.1.0 / current / open" with no way to choose between them and a freeform form. Creating a release gives no sense of what will happen.
- **Desired:** A larger lightbox with a guided workflow:
  - Choose release type: **major / minor / patch** (auto-compute the next version number).
  - Optional name.
  - Associate the requirements and bugs this release will address (the owner's flow: enter new requirements and bugs, then say "once all of these are fixed, this becomes the release").
  - Promotion criteria, for example: after **N consecutive runs with 100% of tests passing** (for example 3), the release becomes a **release candidate**; once an approver approves, it is **released**.
  - Show the state (open / candidate / released, and so on) as a pill.
- The "open" label should be a pill in the upper right of the lightbox (see 1.4).

### 15.3 Graph shape for releases
- For now: a **"Releases" (plural) node** connected to individual, sequential release nodes; a release is assigned to an environment (dev, test, QA, and so on). The owner notes there could eventually be hundreds or thousands of release nodes and wants to revisit this later. Add a note or TODO.

---

## 16. Infrastructure (Kubernetes)

### 16.1 Insecure IP and port
- Kodehub is reachable at an IP that is not secured with HTTPS, and requires port **7878**. A load balancer was set up to avoid ports.
- **Desired:** Serve Kodehub over HTTPS through the load balancer/ingress on the standard port, with no port number needed. This is a cluster configuration item, not an application UI change.

### 16.2 Claude Code in the container
- See 4.5: install Claude Code in the Kodehub environment.

---

## Open questions and items to verify

- Is "Env: dev" in the code lightbox purely informational? (9.4)
- Does the time slider work with more than one time point? (10.5)
- What does the footer time component represent, and should it exist? (4.2)
- Does project selection persist across hard refresh? (5.2)
- Agent configuration scope: per project, with shareable agent definitions? (11.7)
- Why does clicking a test in the code lightbox take 3–4 seconds? (9.7)
- What should the process/operation node class (git sync, backups, object store) be called? (12.2)
- Does the add-component flow in the container lightbox work correctly? (9.11)
- Release workflow and environment promotion workflow need a deeper design pass. (12.8, 15.2)
- The owner has no orphan fixtures to test the orphan view; create test data. (10.2)

---

## 17. Bug reporter and test validity

### 17.1 Bug reporter: every real bug becomes a permanent test
- **Desired:** A "bug reporter" that accepts a new bug report or an error message and turns it into a test attached to the correct C4 object (context, container, component or code).
- Every time there is a real bug, a test is built for it. That test becomes **required for all future releases**, so the bug never comes back.

### 17.2 Obsolete bug tests
- The one thing to watch for: a bug's test can become obsolete because of a change elsewhere. Example: a web element bug where a line is the wrong color gets a test for that color; later, "skins" make line color dynamic, and the old test is no longer valid.
- **Desired:** An agent that periodically combs through the tests (for example, before each release) to keep them 100% valid: it flags or retires tests that a later change has made obsolete.

## 18. Design graph tweaks and templates

- **18.1 Following a dependency** — the node you came from and the line between the two light up
  with the node you went to, and the view fits both. *Done (`25aa86d`).*
- **18.2 Lines under code** — "Minimize line crossings" also counts lines running underneath code
  and nudges code (up to 60 px, inside its box, clear of other nodes) until none do. *Done (D-181).*
- **18.3 Expire and delete** — Expire (now or at a time; anyone who can edit the design) takes a
  node and what it holds out of the open release; Undo expiry from the history view restores it.
  Delete (owners and admins, typing the name) only for a node with no children that never left
  an open release. *Done (D-182).*
- **18.4 Change parent; misplaced** — "Change parent…", then drag into the new box. Outside its C4
  parent a node is orange and "misplaced": left out of scheduled tests and builds, calls into it
  still work, and no release goes out until it is placed. *Done (D-183).*
- **18.5 Templates** — "Save as template…" in any context, container, component or code lightbox
  (mine or my organization's; can be linked and/or cloned). "Templates" on the map bar or
  "Add from template…" on the empty-canvas menu opens Select templates: search by words
  (ArangoSearch over title, description, code, signatures) and by idea (embeddings from the local
  nomic-embed-text model, or the project's own model under Configuration → project → Embedding),
  filter by type, grouped by type and ordered by use, a small graph of what each holds. Choose
  several; each comes in by a read-only link to one exact version, or by copy; overlaps are
  flagged. What comes in waits misplaced until placed. Linked code is part of the project's
  releases, builds and deployments; its badge reads "Linked v0.1.3", and its lightbox moves it to
  another version, turns it into a copy or removes it. Test results come along. A template is
  deleted from the picker, unless a project links to it. *Done (D-184, D-185).*
- **18.6 Timeline** — the bar at the bottom is a real timeline, from the project's creation to now:
  drag or click to see the design and code at any moment, click a node there to restore it.
  Releases are yellow lines (faint for patches), changes are ticks. Replaces *Undo expiry* from a
  past release (18.3), which did not work in a project with a single release. Requirements and
  test results are still shown as they are today. *Done (D-186).*

## 19. Configuration in boxes, and Admin

- **19.1 Boxes** — Agents, Ephemeral containers, Environments, Data storage, Users and Credentials
  are boxes with their nodes inside. *Done (D-187).*
- **19.2 Environments are setup only** — no release nodes; add, order and remove environments.
  Everything done to a release or a deployment is on the Releases tab. *Done (D-187).*
- **19.3 Users and credentials** — who has access and as what; one node per credential with lines to
  the agents that use it. *Done (D-187).*
- **19.4 Admin tab** — defaults for my projects, an organization's or this hub's; people;
  organizations. *Done (D-187).*

## 20. Prompts, the story, and groups of environments

- **20.1 Prompts and logins inherited** — per agent type, for a hub, a person, an organization or a project:
  no changes, wrap, adjust or replace, with the current default always in view. *Done (D-188).*
- **20.2 Credentials** — lines to their owner and to what uses them; access tokens of external agents. *Done (D-188).*
- **20.3 What is Kodehub?** — ten slides at three levels of detail, and a glossary. *Done (D-189).*
- **20.4 Environments** — any names, groups in groups, promotion with chosen checks, a group's order and what
  must succeed, scripts in a container or on your own machine. *Done (D-190).*

## 21. New project from a Git repository

- **21.1** — New project → From a Git repository: address, proposed layout to change, create. *Done (D-191).*

## 22. Star layout

- **22.1** — A layout with the central item in the middle and the rest around it; the default of the Configuration page. *Done (D-192).*
