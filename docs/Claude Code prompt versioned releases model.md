# Claude Code prompt: releases and versions

Apply this change to the Kodehub data model and code. Read `docs/ontology.md` and the build spec `docs/Kodehub Build Spec - Tiers, Ontology, Releases and UI.md` (sections A3.6, A4.2 and A10) first. Audit the current code, keep the system running at each step, and record every decision you make in `docs/decisions.md`.

## Words

- A **version** belongs to a node: any node in the graph can have many immutable versions (`code_versions`, `component_versions`, and so on).
- A **release** belongs to a project: it is the full, immutable snapshot of the project's tree. The repo's `project_versions` collection is renamed `releases`, and `has_version` from a project becomes `has_release`. Update code, docs and the UI wording to match.
- A release that is still being built, before all its tests pass, is a **candidate release**. This is the same state the repo calls "open".

## What the repo already does (keep it)

- Identity nodes are stable and unversioned. Their content lives in immutable version nodes.
- Every C4 version lists all of its child versions through `contains` edges written once at creation.
- Changing code writes the new code version, then one new version per ancestor level, then moves the open release's `contains` edge, in one ArangoDB transaction with a compare-and-set.
- Reading a release is one walk down from its root. Cost does not depend on how many releases exist.
- A hotfix is a new release `based_on` a frozen one.

## One stream, no branches

- There are no named lines such as main or release-2, and no pointers to them. There is one stream of work and releases are fixed marks on it. Do not add branch or line collections.
- If an old release ever needs a security fix while the stream moves on, a second head may be added later. The immutable design keeps that cheap. Do not build it now.
- Merging streams is out of scope.

## Changes to make

1. **Rename** `project_versions` to `releases` and the related edges, indexes, queries, API routes, docs and UI text. Provide a migration for existing data.
2. **Release label.** Add `major`, `minor`, `patch` (integers), optional `prerelease` and `build_metadata` (text), and a computed `label`. Follow semantic versioning: numeric segments compare as numbers (1.2.10 after 1.2.9), other segments compare alphabetically, a pre-release orders before the plain number, and build metadata such as `+win` is ignored when ordering. Major, minor and patch are required for now.
3. **Defaults.** If a new release has no patch number, fill it with the previous release's patch plus one and save it. Do the same for major and minor from the previous release. Saved defaults are computed once and never change.
4. **Root hash.** Add `root_hash` to every release, as its own field and not part of the label: a Merkle-style hash over everything in the release, so anyone can verify what they received. Reuse the existing `tree_hash` and `closure_hash` where they fit, and record how you did it.
5. **Candidate and frozen.** Keep `open` and `frozen` as stored states. A release is a candidate release while open and not all of its tests have passed. Reconcile the version states (candidate, live, retired, discarded) in the spec with this model and record the decision.
6. **Platforms are build targets.** A release is one snapshot with one number. Build targets such as macOS, Linux and Windows produce one artifact each. A compiled component declares its targets (`build_targets`, inherited from its container if not set); interpreted components need none. A release is complete only when every declared target builds and passes its tests. Add `platform` to `builds`.
7. **Concurrency.** Writing a new ancestor chain and moving the open release's edge stay one atomic ArangoDB transaction with a compare-and-set.
8. **Git sync hook.** A later task will sync to GitHub when a release is complete. Make sure a release exposes what that needs: its label, its state, and whether all tests and use cases passed. Do not build the sync here.

## Acceptance checks

- No `project_versions` collection remains; `releases` and `has_release` are used everywhere.
- Labels sort correctly: 1.2.9 < 1.2.10, 1.2.3a < 1.2.3b, 1.2.3-beta.1 < 1.2.3, and `1.2.3+win` equals `1.2.3` for ordering.
- Creating a release without a patch number saves the previous patch plus one.
- Every release has a `root_hash`, and changing one code node changes the root hash of the next release and no earlier one.
- Reading release N costs the same regardless of how many releases exist.
- Changing one code node writes one new version per ancestor level plus the edges to their children, and nothing else.
- Requirements, locks and intents still attach to identity nodes and survive across versions.
