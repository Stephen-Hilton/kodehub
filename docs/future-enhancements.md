# Future enhancements

Wanted, agreed, and not being built yet. Newest first. When one is started, move it to the build
plan and record its design in `docs/decisions.md`.

- **Full role-based access control** (asked for 2026-12-28). Today a person has one of three fixed
  permissions on a project (view, edit, admin), is a member or an admin of an organization, and may
  be a system admin of the hub. Wanted: roles an administrator defines, each a set of permissions
  (for example "may deploy to test but not to prod", "may edit requirements but not
  configuration"), given to people and organizations on the Admin tab and shown on the Users box
  of the Configuration graph.
