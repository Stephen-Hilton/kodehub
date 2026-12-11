//! The old-terms check (`scripts/check-terms.sh`, wired into `make check`): plan step S1
//! criterion 12. Each retired term is planted in a temporary file and the check must fail,
//! naming the file; clean files and the repository itself must pass.
//!
//! The terms are assembled from pieces here so that this file passes the check it tests.
use std::path::{Path, PathBuf};
use std::process::Command;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/check-terms.sh")
        .canonicalize()
        .expect("scripts/check-terms.sh exists")
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kodehub-terms-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("src/nested")).unwrap();
    d
}

/// Run the check on a directory: (passed, everything it printed).
fn check(dir: Option<&Path>) -> (bool, String) {
    let mut c = Command::new("bash");
    c.arg(script());
    if let Some(d) = dir {
        c.arg(d);
    }
    let out = c.output().expect("bash runs");
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn every_retired_term_fails_the_check() {
    let (p, v, c, s) = ("project", "version", "change", "set");
    let (va, su) = ("valid", ["sup", "ports"].concat());
    let planted: Vec<(&str, String)> = vec![
        // the old name of the releases collection, in every spelling the code used
        ("collection", format!("FOR r IN @@{p}_{v}s RETURN r")),
        ("field", format!("let x = doc[\"{p}_{v}\"];")),
        (
            "type",
            format!("export interface {}{} {{}}", "Project", "Version"),
        ),
        ("route", format!("GET /api/{p}-{v}s")),
        ("prose", format!("Open a new {p} {v} from the current one.")),
        // the old word for a work item's proposal
        ("word", format!("You review a {c}{s}.")),
        ("plural", format!("openC{}{s}s={{3}}", &c[1..])),
        ("snake", format!("pub no_{c}_{s}: bool,")),
        // a time interval on a version's edge
        ("camel-from", format!("e.{va}From <= @at")),
        ("camel-to", format!("e.{va}To > @at")),
        ("snake-from", format!("\"{va}_from\": now")),
        ("snake-to", format!("\"{va}_to\": null")),
        ("words", format!("each edge carries a {va}ity interval")),
        // release membership by edges from versions
        (
            "bind",
            format!("FOR e IN @@{su} FILTER e._to == @release RETURN e._from"),
        ),
        ("quoted", format!("edge_key(\"{su}\", version, release)")),
        (
            "named",
            format!("a version is in a release through a {su} edge"),
        ),
        (
            "aql",
            format!("FOR v IN 1..1 INBOUND @release {su} RETURN v"),
        ),
        ("aql-direct", format!("FOR e IN {su} RETURN e")),
    ];
    for (name, text) in &planted {
        let d = scratch(name);
        std::fs::write(d.join("src/clean.rs"), "fn main() {}\n").unwrap();
        let file = d.join("src/nested/planted.txt");
        std::fs::write(&file, format!("line one\n{text}\nline three\n")).unwrap();
        let (ok, out) = check(Some(&d));
        assert!(
            !ok,
            "`{text}` ({name}) must fail the check; it printed:\n{out}"
        );
        assert!(
            out.contains("planted.txt:2:"),
            "{name}: the file and line are named:\n{out}"
        );
        assert!(
            !out.contains("clean.rs"),
            "{name}: clean files are not reported:\n{out}"
        );
        assert!(out.contains("check-terms: FAILED"), "{name}:\n{out}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn current_wording_passes_the_check() {
    let d = scratch("clean");
    // words that look close to the retired ones but are the current model
    std::fs::write(
        d.join("src/ok.md"),
        "A release belongs to a project; a version belongs to a node.\n\
         `releases`, `has_release`, `has_version`, `code_versions`, `component_versions`.\n\
         The runner supports free functions. This build supports three platforms.\n\
         A work item's proposal; a change to the set of tests.\n\
         The token is valid from now on; a valid token; invalid_to_use.\n",
    )
    .unwrap();
    let (ok, out) = check(Some(&d));
    assert!(ok, "current wording must pass:\n{out}");
    assert!(out.contains("check-terms: ok"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn the_repository_itself_is_clean() {
    let (ok, out) = check(None);
    assert!(ok, "the repository uses a retired term:\n{out}");
}
