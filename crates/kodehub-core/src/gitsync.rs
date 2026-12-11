//! The rules of the Git sync that need no I/O (build spec A4.2 to A4.4): the granularity
//! levels, the timer's steps, which release labels a level lets through, and how a document
//! body becomes a repository `README.md` and back.
//!
//! The sync itself is run by the Kodehub CLI on the customer's machine. The hub only answers
//! "what is ready" and "what does the repository look like", so these rules are shared.

use crate::semver::ReleaseLabel;

/// Granularity levels, coarse to fine (C-9).
pub const GRANULARITIES: &[&str] = &[
    "major_release",
    "minor_release",
    "release",
    "context",
    "container",
    "timer",
];

/// The default: every release, patches included.
pub const DEFAULT_GRANULARITY: &str = "release";

/// The timer moves in steps of this many minutes, and this is also its minimum (C-11).
pub const TIMER_STEP_MINUTES: u64 = 15;

/// How far back before the last run a timer run looks again, so nothing accepted while the
/// last run was reading is missed (C-11).
pub const TIMER_OVERLAP_SECS: i64 = 120;

/// The first line of a file the sync generated and nobody may edit in Git (C-17).
pub const GENERATED_MARK: &str = "<!-- kodehub:generated read-only -->";

/// The committed manifest: path to node (A4.1, C-18).
pub const MANIFEST_PATH: &str = ".kodehub/manifest.json";

/// The trailer of every commit the sync makes, so a pull can tell its own commits apart.
pub const COMMIT_TRAILER: &str = "Kodehub-Sync";

pub fn valid_granularity(g: &str) -> bool {
    GRANULARITIES.contains(&g)
}

/// A repository address without the user part it may carry, for anything that is stored, shown
/// or sent to the hub. The user part of a URL is everything in its authority (the text between
/// `://` and the first `/`, `?` or `#`) up to the LAST `@`: a password may itself contain an
/// `@`, so cutting at the first one would leave its tail behind. The whole user part goes, the
/// harmless `git` of `ssh://git@host/…` included, because a token can sit there just as well.
/// The scp form (`git@host:owner/repo.git`) and paths have no place for a credential and are
/// returned as they are.
pub fn redact_remote(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    match authority.rsplit_once('@') {
        Some((_userinfo, host)) => format!("{scheme}://{host}{tail}"),
        None => url.to_string(),
    }
}

/// Why a repository address may not be kept as the `git_sync_remote` setting, if it may not:
/// the address is stored and shown in plain text, so it never carries a credential. Any user
/// part in a URL is refused (`https://token@host/…` as much as `https://user:password@host/…`),
/// except the plain user name of an SSH address (`ssh://git@host/…`), which is not a secret.
/// The scp form (`git@host:owner/repo.git`) and paths have no place for one.
pub fn remote_url_problem(url: &str) -> Option<&'static str> {
    const WHY: &str = "repo_url must not carry a password or token (nothing before an @ in a web address): the CLI uses the Git credentials of its own machine";
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') {
        return Some("repo_url is required");
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Some("repo_url must be one address without spaces");
    }
    // no scheme (a path, or the scp form) and no user part: nothing to refuse
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (userinfo, _host) = authority.rsplit_once('@')?;
    let ssh = matches!(
        scheme.to_ascii_lowercase().as_str(),
        "ssh" | "git+ssh" | "ssh+git"
    );
    let plain_user = !userinfo.is_empty()
        && userinfo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if ssh && plain_user {
        None
    } else {
        Some(WHY)
    }
}

/// A timer interval: 15, 30, 45, … minutes. Anything else is refused.
pub fn validate_timer_minutes(minutes: i64) -> Result<u64, String> {
    if minutes < TIMER_STEP_MINUTES as i64 {
        return Err(format!(
            "the Git sync timer runs at most every {TIMER_STEP_MINUTES} minutes (got {minutes})"
        ));
    }
    if !(minutes as u64).is_multiple_of(TIMER_STEP_MINUTES) {
        return Err(format!(
            "the Git sync timer moves in {TIMER_STEP_MINUTES}-minute steps: 15, 30, 45, … (got {minutes})"
        ));
    }
    Ok(minutes as u64)
}

/// True when a release with this label is synced at this granularity. `major_release` lets
/// through `X.0.0`, `minor_release` `X.Y.0`, and every finer level every release. A
/// pre-release is a release of its own only at `release` and finer.
pub fn release_in_granularity(granularity: &str, label: &ReleaseLabel) -> bool {
    match granularity {
        "major_release" => label.minor == 0 && label.patch == 0 && label.prerelease.is_none(),
        "minor_release" => label.patch == 0 && label.prerelease.is_none(),
        _ => true,
    }
}

/// The Git tag of a release (C-13): its label exactly (`1.2.0`, `1.2.0-beta.1`, `1.2.0+win`).
pub fn release_tag(label: &str) -> String {
    label.to_string()
}

/// The path of `to` as a link written in the file `from` (both repository paths).
pub fn relative_link(from: &str, to: &str) -> String {
    let from_dir: Vec<&str> = from.split('/').collect();
    let from_dir = &from_dir[..from_dir.len().saturating_sub(1)];
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from_dir
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out: Vec<String> = Vec::new();
    for _ in common..from_dir.len() {
        out.push("..".into());
    }
    out.extend(to_parts[common..].iter().map(|s| s.to_string()));
    out.join("/")
}

/// One link a README shows in place of a child directive.
#[derive(Debug, Clone, PartialEq)]
pub struct ChildLink {
    pub node: String,
    pub title: String,
    /// Relative link from the README to the child's README.
    pub link: String,
}

fn link_line(c: &ChildLink) -> String {
    format!(
        "- [{}]({})",
        c.title.replace('[', "(").replace(']', ")"),
        c.link.replace(' ', "%20")
    )
}

fn fence_of(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if t.starts_with("```") {
        Some("```")
    } else if t.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

const CHILDREN_OPEN: &str = "<!-- kodehub:children -->";
const CHILDREN_CLOSE: &str = "<!-- /kodehub:children -->";
const CHILD_OPEN: &str = "<!-- kodehub:child ";
const CHILD_CLOSE: &str = "<!-- /kodehub:child -->";
const LINKS_OPEN: &str = "<!-- kodehub:links -->";
const LINKS_CLOSE: &str = "<!-- /kodehub:links -->";
/// What the top README calls its links to the contexts (C-16).
pub const EXPLORE: &str = "Explore the code";

/// A document body as a repository README (C-16). GitHub cannot expand anything, so each
/// child directive becomes a plain link to the child's README:
///
/// - `::children` becomes the list of `children`;
/// - `::child[node]` becomes one link, found with `named`;
/// - a body with no `::children` line gets the list at its end.
///
/// The links sit between HTML comments (invisible on GitHub, and never part of a body, which
/// holds no raw HTML), so [`readme_to_body`] gives the body back exactly. With `explore` the
/// list is introduced by "Explore the code" (the project's README).
pub fn body_to_readme(
    body: &str,
    children: &[ChildLink],
    named: &dyn Fn(&str) -> Option<ChildLink>,
    explore: bool,
) -> String {
    let list = |out: &mut String| {
        if explore {
            out.push_str(&format!("**{EXPLORE}**\n\n"));
        }
        for c in children {
            out.push_str(&link_line(c));
            out.push('\n');
        }
        if children.is_empty() {
            out.push_str("_Nothing here yet._\n");
        }
    };
    let mut out = String::new();
    let mut fence: Option<&str> = None;
    let mut slot = false;
    for line in body.lines() {
        if let Some(f) = fence_of(line) {
            fence = match fence {
                None => Some(f),
                Some(open) if open == f => None,
                keep => keep,
            };
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let t = line.trim();
        if fence.is_none() && t == crate::markdown::CHILDREN_DIRECTIVE {
            slot = true;
            out.push_str(CHILDREN_OPEN);
            out.push('\n');
            list(&mut out);
            out.push_str(CHILDREN_CLOSE);
            out.push('\n');
        } else if let (None, Some(id)) = (
            fence,
            t.strip_prefix("::child[").and_then(|r| r.strip_suffix(']')),
        ) {
            out.push_str(&format!("{CHILD_OPEN}{id} -->\n"));
            match named(id) {
                Some(c) => out.push_str(&link_line(&c)),
                None => out.push_str(&format!("- `{id}`")),
            }
            out.push('\n');
            out.push_str(CHILD_CLOSE);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !slot && !children.is_empty() {
        out.push_str(LINKS_OPEN);
        out.push_str("\n\n");
        if !explore {
            out.push_str("**Contents**\n\n");
        }
        list(&mut out);
        out.push_str(LINKS_CLOSE);
        out.push('\n');
    }
    out
}

/// The document body a README was made from: the inverse of [`body_to_readme`]. Text a
/// person wrote in Git outside the marked blocks is kept as it is.
pub fn readme_to_body(readme: &str) -> String {
    let mut out = String::new();
    let mut skip: Option<&str> = None;
    for line in readme.replace("\r\n", "\n").lines() {
        let t = line.trim();
        if let Some(close) = skip {
            if t == close {
                skip = None;
            }
            continue;
        }
        if t == GENERATED_MARK {
            continue;
        }
        if t == CHILDREN_OPEN {
            out.push_str(crate::markdown::CHILDREN_DIRECTIVE);
            out.push('\n');
            skip = Some(CHILDREN_CLOSE);
        } else if let Some(id) = t
            .strip_prefix(CHILD_OPEN)
            .and_then(|r| r.strip_suffix(" -->"))
        {
            out.push_str(&format!("::child[{id}]\n"));
            skip = Some(CHILD_CLOSE);
        } else if t == LINKS_OPEN {
            skip = Some(LINKS_CLOSE);
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// A README for a node that has no document of its own: generated, read-only (C-17).
pub fn generated_readme(title: &str, description: &str, children: &[ChildLink]) -> String {
    let mut out = format!("{GENERATED_MARK}\n# {title}\n\n");
    if !description.trim().is_empty() {
        out.push_str(description.trim());
        out.push_str("\n\n");
    }
    out.push_str(
        "_Generated by Kodehub: this node has no document yet. Edits to this file are not \
         taken back into Kodehub._\n",
    );
    if !children.is_empty() {
        out.push('\n');
        for c in children {
            out.push_str(&link_line(c));
            out.push('\n');
        }
    }
    out
}

/// True when a file's text says it was generated by the sync.
pub fn is_generated(content: &str) -> bool {
    content.lines().next().map(str::trim) == Some(GENERATED_MARK)
}

/// A name as one path segment: letters, digits, `-`, `_` and `.` kept, everything else `_`.
pub fn path_segment(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let s = s.trim_matches('.').to_string();
    if s.is_empty() {
        "_".into()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_is_redacted_at_the_last_at_sign_of_its_authority() {
        for (given, want) in [
            (
                "https://u:secret@h.example/a.git",
                "https://h.example/a.git",
            ),
            ("https://u:p@ss@h.example/a.git", "https://h.example/a.git"),
            ("https://u:p@ss@h.example", "https://h.example"),
            ("https://u:p@ss@h.example?q=1", "https://h.example?q=1"),
            ("https://h.example/a@b.git", "https://h.example/a@b.git"),
            ("ssh://git@h.example/a.git", "ssh://h.example/a.git"),
            ("file:///tmp/x@y/repo", "file:///tmp/x@y/repo"),
            ("git@h.example:a/b.git", "git@h.example:a/b.git"),
            ("/tmp/x@y/repo", "/tmp/x@y/repo"),
        ] {
            assert_eq!(redact_remote(given), want, "{given}");
        }
    }

    #[test]
    fn a_repository_address_never_carries_a_credential() {
        for ok in [
            "https://github.com/you/repo.git",
            "http://example.invalid:8080/a/b.git",
            "ssh://git@github.com/you/repo.git",
            "ssh://git@github.com:22/you/repo.git",
            "git@github.com:you/repo.git",
            "file:///tmp/x@y/repo",
            "/srv/git/repo.git",
            "https://example.invalid/a/b@c.git",
        ] {
            assert_eq!(remote_url_problem(ok), None, "{ok}");
        }
        for bad in [
            "https://someone:hunter2@example.invalid/a/b.git",
            // the token-only form GitHub accepts
            "https://ghp_FAKEFAKEFAKEFAKE1234@github.com/a/b.git",
            "https://x-access-token:ghp_FAKE@github.com/a/b.git",
            "HTTPS://token@github.com/a/b.git",
            "http://token@example.invalid/a/b.git",
            "https://token@github.com",
            "https://@github.com/a/b.git",
            "git://token@example.invalid/a/b.git",
            "ssh://git:secret@github.com/you/repo.git",
            "https://a@b@github.com/a/b.git",
            "https://example.invalid/a b.git",
            "",
            "--upload-pack=x",
        ] {
            assert!(remote_url_problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn the_timer_moves_in_fifteen_minute_steps() {
        for ok in [15, 30, 45, 60, 720] {
            assert_eq!(validate_timer_minutes(ok), Ok(ok as u64));
        }
        for bad in [-15, 0, 1, 10, 14, 20, 31, 50] {
            assert!(
                validate_timer_minutes(bad).is_err(),
                "{bad} must be refused"
            );
        }
    }

    #[test]
    fn six_levels_and_no_per_change_level() {
        assert_eq!(GRANULARITIES.len(), 6);
        assert!(valid_granularity(DEFAULT_GRANULARITY));
        assert_eq!(DEFAULT_GRANULARITY, "release");
        for no in ["change", "every_change", "code", "component", ""] {
            assert!(!valid_granularity(no), "{no}");
        }
    }

    #[test]
    fn a_level_lets_through_its_releases() {
        let l = |s: &str| ReleaseLabel::parse(s).unwrap();
        assert!(release_in_granularity("major_release", &l("2.0.0")));
        assert!(!release_in_granularity("major_release", &l("2.1.0")));
        assert!(!release_in_granularity("major_release", &l("2.0.1")));
        assert!(!release_in_granularity("major_release", &l("2.0.0-beta.1")));
        assert!(release_in_granularity("minor_release", &l("2.0.0")));
        assert!(release_in_granularity("minor_release", &l("1.3.0")));
        assert!(!release_in_granularity("minor_release", &l("1.3.1")));
        for g in ["release", "context", "container", "timer"] {
            assert!(release_in_granularity(g, &l("1.3.1")), "{g}");
            assert!(release_in_granularity(g, &l("1.3.1-rc.1")), "{g}");
        }
    }

    #[test]
    fn links_are_relative_to_the_file() {
        assert_eq!(
            relative_link("README.md", "src/auth/README.md"),
            "src/auth/README.md"
        );
        assert_eq!(
            relative_link("src/auth/README.md", "src/auth/api/README.md"),
            "api/README.md"
        );
        assert_eq!(
            relative_link("docs/1.2.0.md", "src/auth/README.md"),
            "../src/auth/README.md"
        );
        assert_eq!(
            relative_link("src/a/b/README.md", "src/c/README.md"),
            "../../c/README.md"
        );
    }

    fn kids() -> Vec<ChildLink> {
        vec![
            ChildLink {
                node: "contexts/auth".into(),
                title: "Authentication".into(),
                link: "src/auth/README.md".into(),
            },
            ChildLink {
                node: "contexts/store".into(),
                title: "Data storage".into(),
                link: "src/store/README.md".into(),
            },
        ]
    }

    #[test]
    fn a_child_directive_becomes_a_plain_link_and_comes_back() {
        let body = "# Shop\n\nWhat it is.\n\n## Parts\n\n::children\n\nSee also:\n\n::child[contexts/auth]\n\n```md\n::children\n```\n";
        let all = kids();
        let named = |id: &str| all.iter().find(|c| c.node == id).cloned();
        let readme = body_to_readme(body, &all, &named, true);
        assert!(readme.contains("**Explore the code**"), "{readme}");
        assert!(
            readme.contains("- [Authentication](src/auth/README.md)"),
            "{readme}"
        );
        assert!(
            readme.contains("- [Data storage](src/store/README.md)"),
            "{readme}"
        );
        // nothing is expanded in place and no directive is left for GitHub to show as text
        let outside_code: String = readme.split("```").step_by(2).collect();
        assert!(!outside_code.contains("::children"), "{readme}");
        assert!(!outside_code.contains("::child["), "{readme}");
        // the fenced sample is text and is untouched
        assert!(readme.contains("```md\n::children\n```"), "{readme}");
        assert_eq!(readme_to_body(&readme), body);
    }

    #[test]
    fn a_body_with_no_slot_gets_its_links_at_the_end_and_comes_back() {
        let body = "# Auth\n\nSigns people in.\n";
        let all = kids();
        let readme = body_to_readme(body, &all, &|_| None, false);
        assert!(readme.contains("**Contents**"), "{readme}");
        assert!(readme.contains("(src/store/README.md)"), "{readme}");
        assert_eq!(readme_to_body(&readme), body);
        // with no children nothing is added at all
        assert_eq!(body_to_readme(body, &[], &|_| None, false), body);
    }

    #[test]
    fn an_edit_made_in_git_survives_the_way_back() {
        let body = "# Auth\n\nOld words.\n\n::children\n";
        let readme = body_to_readme(body, &kids(), &|_| None, false);
        let edited = readme.replace("Old words.", "New words, written on GitHub.");
        assert_eq!(
            readme_to_body(&edited),
            "# Auth\n\nNew words, written on GitHub.\n\n::children\n"
        );
    }

    #[test]
    fn a_generated_readme_is_marked() {
        let r = generated_readme("Billing", "Takes payments.", &kids());
        assert!(is_generated(&r));
        assert!(r.contains("# Billing"));
        assert!(r.contains("- [Authentication](src/auth/README.md)"));
        assert!(!is_generated("# Billing\n"));
    }

    #[test]
    fn path_segments_are_safe() {
        assert_eq!(path_segment("demo-lib"), "demo-lib");
        assert_eq!(path_segment("a/b c"), "a_b_c");
        assert_eq!(path_segment(".."), "_");
        assert_eq!(path_segment("1.2.0-beta.1+win"), "1.2.0-beta.1_win");
    }
}
