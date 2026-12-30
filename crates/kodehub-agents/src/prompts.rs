//! Agent prompts live in `crates/kodehub-agents/prompts/*.md` (compiled in) and can be tuned
//! without rebuilding by dropping a file with the same name into `$KODEHUB_HOME/prompts/`.

use crate::Role;

const CONVENTIONS: &str = include_str!("../prompts/conventions.md");

fn builtin(role: Role) -> &'static str {
    match role {
        Role::Orchestrator => include_str!("../prompts/orchestrator.md"),
        Role::Coder => include_str!("../prompts/coder.md"),
        Role::Reviewer => include_str!("../prompts/reviewer.md"),
        Role::Tester => include_str!("../prompts/tester.md"),
        Role::Environment => include_str!("../prompts/environment.md"),
        Role::Documentation => include_str!("../prompts/documentation.md"),
    }
}

/// A built-in prompt by its file name, as an agent reads it.
pub fn base_prompt(file: &str) -> String {
    let path = kodehub_core::config::kodehub_home()
        .join("prompts")
        .join(format!("{file}.md"));
    std::fs::read_to_string(path)
        .unwrap_or_else(|_| crate::roles::prompt_text(file).to_string())
        .replace("{{CONVENTIONS}}", CONVENTIONS)
}

pub fn system_prompt(role: Role) -> String {
    let override_path = kodehub_core::config::kodehub_home()
        .join("prompts")
        .join(format!("{}.md", role.as_str()));
    let base = std::fs::read_to_string(override_path).unwrap_or_else(|_| builtin(role).to_string());
    base.replace("{{CONVENTIONS}}", CONVENTIONS)
}

#[cfg(test)]
mod tests {
    /// People read these in the application, in boxes of any width: a paragraph is one line.
    #[test]
    fn a_paragraph_is_never_broken_over_lines() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("prompts");
        let starts = |l: &str| {
            let t = l.trim_start();
            let n = t.trim_start_matches(|c: char| c.is_ascii_digit());
            t.starts_with(['#', '-', '*', '+', '|', '>'])
                || (n.len() < t.len() && n.starts_with(['.', ')']))
        };
        for f in std::fs::read_dir(dir).unwrap() {
            let path = f.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let (mut fence, mut before) = (false, "");
            for l in text.lines() {
                if l.trim_start().starts_with("```") {
                    fence = !fence;
                } else if !fence && !l.trim().is_empty() && !starts(l) {
                    let ok = before.trim().is_empty() || before.starts_with(['#', '`']);
                    assert!(ok, "{}: broken before `{l}`", path.display());
                }
                before = l;
            }
        }
    }
}
