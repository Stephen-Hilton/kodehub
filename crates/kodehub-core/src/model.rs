//! Model types shared by every crate. Field names match the ArangoDB documents (doc 02).

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Function,
    Class,
    Trait,
    Enum,
    Test,
    /// A whole source file kept as one node, not decomposed into functions and types: a
    /// file in a language Kodehub does not parse (v0.1 spec §13.1, "opaque module").
    Module,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Function => "function",
            Kind::Class => "class",
            Kind::Trait => "trait",
            Kind::Enum => "enum",
            Kind::Test => "test",
            Kind::Module => "module",
        }
    }
    /// Types are rendered before functions when ordering is otherwise free.
    pub fn is_type(&self) -> bool {
        // a module is a whole file, not a type: it is ordered with the functions
        matches!(self, Kind::Class | Kind::Trait | Kind::Enum)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Rust,
    Python,
    // Languages Kodehub keeps as whole files (opaque modules): never rendered, built or run.
    Typescript,
    Javascript,
    Shell,
    Yaml,
    Toml,
    Json,
    Css,
    Html,
    Dockerfile,
    Makefile,
    Sql,
    Text,
}

/// The languages a node may be written in, with the file extensions that name them.
/// `Dockerfile` and `Makefile` are named by the file's own name.
const LANGUAGES: &[(Language, &str, &[&str])] = &[
    (Language::Rust, "rust", &["rs"]),
    (Language::Python, "python", &["py"]),
    (
        Language::Typescript,
        "typescript",
        &["ts", "tsx", "mts", "cts"],
    ),
    (
        Language::Javascript,
        "javascript",
        &["js", "jsx", "mjs", "cjs"],
    ),
    (Language::Shell, "shell", &["sh", "bash", "zsh"]),
    (Language::Yaml, "yaml", &["yaml", "yml"]),
    (Language::Toml, "toml", &["toml"]),
    (Language::Json, "json", &["json"]),
    (Language::Css, "css", &["css", "scss"]),
    (Language::Html, "html", &["html", "htm"]),
    (Language::Dockerfile, "dockerfile", &["dockerfile"]),
    (Language::Makefile, "makefile", &["mk"]),
    (Language::Sql, "sql", &["sql", "aql"]),
    (Language::Text, "text", &[]),
];

impl Language {
    pub fn as_str(&self) -> &'static str {
        LANGUAGES
            .iter()
            .find(|l| l.0 == *self)
            .map(|l| l.1)
            .unwrap_or("text")
    }

    /// Rust and Python are decomposed into functions and types, rendered, built and run.
    /// Every other language is kept as whole files.
    pub fn is_decomposed(&self) -> bool {
        matches!(self, Language::Rust | Language::Python)
    }

    /// The language of a name as stored (`rust`, `typescript`, …).
    pub fn from_name(name: &str) -> Option<Language> {
        LANGUAGES.iter().find(|l| l.1 == name).map(|l| l.0)
    }

    /// The language a file's name says it is written in. `None` when the name says nothing
    /// (a file kept whole can still be stored as `text`).
    pub fn of_file(path: &str) -> Option<Language> {
        let file = path.rsplit('/').next().unwrap_or(path);
        let lower = file.to_ascii_lowercase();
        if lower == "dockerfile" || lower.starts_with("dockerfile.") {
            return Some(Language::Dockerfile);
        }
        if lower == "makefile" || lower == "gnumakefile" {
            return Some(Language::Makefile);
        }
        let ext = lower.rsplit_once('.').map(|x| x.1)?;
        LANGUAGES.iter().find(|l| l.2.contains(&ext)).map(|l| l.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    #[default]
    Public,
    Internal,
}

/// The hashed part of a version. Display names are deliberately absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionContent {
    pub kind: Kind,
    pub language: Language,
    /// Name-free signature, e.g. `(password: &str) -> String`.
    pub signature: String,
    /// Item body without the enclosing braces / `def` line, unindented.
    pub body: String,
    #[serde(default = "empty_object")]
    pub attributes: Value,
}

pub fn empty_object() -> Value {
    Value::Object(Default::default())
}

impl VersionContent {
    pub fn hash(&self) -> String {
        crate::canonical::content_hash(self)
    }
    /// A copy with signature/body normalised exactly as hashed.
    pub fn normalized(&self) -> VersionContent {
        VersionContent {
            kind: self.kind,
            language: self.language,
            signature: crate::canonical::normalize_text(&self.signature)
                .trim()
                .to_string(),
            body: crate::canonical::normalize_text(&self.body),
            attributes: self.attributes.clone(),
        }
    }
}

/// Edge collections between code symbols that matter for rendering and closure hashing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeEdgeKind {
    Calls,
    DependsOn,
    MemberOf,
    TestedWith,
    BindsTo,
}

impl CodeEdgeKind {
    pub fn collection(&self) -> &'static str {
        match self {
            CodeEdgeKind::Calls => "calls",
            CodeEdgeKind::DependsOn => "depends_on",
            CodeEdgeKind::MemberOf => "member_of",
            CodeEdgeKind::TestedWith => "tested_with",
            CodeEdgeKind::BindsTo => "binds_to",
        }
    }
    pub fn from_collection(s: &str) -> Option<Self> {
        Some(match s {
            "calls" => CodeEdgeKind::Calls,
            "depends_on" => CodeEdgeKind::DependsOn,
            "member_of" => CodeEdgeKind::MemberOf,
            "tested_with" => CodeEdgeKind::TestedWith,
            "binds_to" => CodeEdgeKind::BindsTo,
            _ => return None,
        })
    }
    /// Edges that make the target part of the source's build closure.
    pub fn is_build_dependency(&self) -> bool {
        matches!(
            self,
            CodeEdgeKind::Calls
                | CodeEdgeKind::DependsOn
                | CodeEdgeKind::MemberOf
                | CodeEdgeKind::BindsTo
        )
    }
}

/// Requirement example / edge case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Example {
    pub description: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub expected: Value,
}

/// Health / coverage status used everywhere (map colours, badges, merge checks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Pass,
    AtRisk,
    Fail,
    Uncovered,
    Orphan,
}

/// Project-scoped document collections (docs/ontology.md), in bootstrap order. Every document
/// carries `project` and a `<project>.`-qualified key (D-055).
pub const DOCUMENT_COLLECTIONS: &[&str] = &[
    "philosophy",
    "requirements",
    "requirement_versions",
    "use_cases",
    "agents",
    "agent_chats",
    "agent_chat_msgs",
    "container_images",
    "schedules",
    "contexts",
    "containers",
    "components",
    "code",
    "tests",
    "docs",
    "doc_versions",
    "releases",
    "context_versions",
    "container_versions",
    "component_versions",
    "code_versions",
    "test_versions",
    "builds",
    "test_logs",
    "environments",
    "deploy_targets",
    "deployers",
    "deployments",
    "deploy_logs",
    // system collection (not graph data): a Git import's staged units
    "import_staging",
    // system collection (not graph data): the saved moments of the project's history (D-186)
    "moments",
];

/// Project-scoped edge collections (docs/ontology.md).
pub const EDGE_COLLECTIONS: &[&str] = &[
    "owns",
    "contains",
    "has_version",
    "has_release",
    "based_on",
    "calls",
    "depends_on",
    "member_of",
    "binds_to",
    "tested_with",
    "applies_to",
    "verified_by",
    "relates_to",
    "interacts_with",
    "exercises",
    "documents",
    "summarizes",
    "has_message",
    "authored",
    "refers_to",
    "has_work_item",
    "intends_changes",
    "targets",
    "build_of",
    "built_for",
    "logs_to",
    "deployed_to",
    "has_deployment",
    "uses",
    "has_deployer",
    "runs",
];

/// The project graph's edge definitions: which collections each edge may connect (from, to),
/// taken from the ontology (`ontology.def`). The database refuses an edge between any other
/// pair when it is written through the graph; the store checks the exact pair on every write.
pub fn edge_definitions() -> Vec<(&'static str, Vec<&'static str>, Vec<&'static str>)> {
    let o = crate::ontology::ontology();
    o.edges
        .iter()
        .filter(|e| e.scope == crate::ontology::Scope::Project)
        .map(|e| {
            let side = |from: bool| -> Vec<&'static str> {
                let mut v: Vec<&'static str> = e
                    .pairs
                    .iter()
                    .map(|(f, t)| if from { f.as_str() } else { t.as_str() })
                    .collect();
                v.sort();
                v.dedup();
                v
            };
            (e.name.as_str(), side(true), side(false))
        })
        .collect()
}

/// Collections whose documents may never be updated after creation.
pub const IMMUTABLE_COLLECTIONS: &[&str] = &[
    "context_versions",
    "container_versions",
    "component_versions",
    "code_versions",
    "test_versions",
    "requirement_versions",
    "builds",
    "test_logs",
    "deploy_logs",
    "agent_chat_msgs",
    "doc_versions",
];

/// Default environments, lowest first (the `environments` setting may change them).
pub const ENVIRONMENTS: &[&str] = &["dev", "test", "qa", "preprod", "prod"];

/// Stages of a work item's proposal (D-058).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    Draft,
    Planned,
    Approved,
    Building,
    Reviewing,
    Testing,
    Ready,
    Accepted,
    Rejected,
    Escalated,
}

impl ProposalState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalState::Draft => "draft",
            ProposalState::Planned => "planned",
            ProposalState::Approved => "approved",
            ProposalState::Building => "building",
            ProposalState::Reviewing => "reviewing",
            ProposalState::Testing => "testing",
            ProposalState::Ready => "ready",
            ProposalState::Accepted => "accepted",
            ProposalState::Rejected => "rejected",
            ProposalState::Escalated => "escalated",
        }
    }
    /// Accepted and rejected are final. Escalated waits for a human resolution (review M6 #9).
    pub fn is_terminal(&self) -> bool {
        matches!(self, ProposalState::Accepted | ProposalState::Rejected)
    }
    /// Legal forward transitions. Rework loops go back to `Building`.
    pub fn can_transition_to(&self, next: ProposalState) -> bool {
        use ProposalState::*;
        if next == Rejected {
            return !self.is_terminal();
        }
        if next == Escalated {
            return !self.is_terminal() && *self != Escalated;
        }
        matches!(
            (self, next),
            (Draft, Planned)
                | (Planned, Planned)
                | (Planned, Approved)
                | (Approved, Building)
                | (Building, Reviewing)
                | (Reviewing, Testing)
                | (Reviewing, Building)
                | (Testing, Building)
                | (Testing, Ready)
                | (Ready, Accepted)
                | (Ready, Building)
                | (Ready, Testing)
                | (Building, Planned)
                | (Escalated, Building)
                | (Escalated, Testing)
        )
    }
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The collection lists and the ontology are the same set (one definition, N-1).
    #[test]
    fn collection_lists_match_the_ontology() {
        use crate::ontology::{ontology, Scope};
        let o = ontology();
        let mut docs: Vec<&str> = DOCUMENT_COLLECTIONS
            .iter()
            .copied()
            .filter(|c| !["import_staging", "moments"].contains(c))
            .collect();
        docs.sort();
        let mut want = o.collections(Scope::Project, false);
        want.sort();
        assert_eq!(docs, want);
        let mut edges: Vec<&str> = EDGE_COLLECTIONS.to_vec();
        edges.sort();
        let mut want = o.collections(Scope::Project, true);
        want.sort();
        assert_eq!(edges, want);
        let defs = edge_definitions();
        for e in EDGE_COLLECTIONS {
            assert!(defs.iter().any(|(c, _, _)| c == e), "{e}");
        }
        for c in IMMUTABLE_COLLECTIONS {
            assert!(o.node(c).is_some_and(|t| t.immutable), "{c}");
        }
        for t in o
            .nodes
            .iter()
            .filter(|t| t.immutable && t.scope == Scope::Project)
        {
            assert!(
                IMMUTABLE_COLLECTIONS.contains(&t.collection.as_str()),
                "{}",
                t.collection
            );
        }
    }

    #[test]
    fn proposal_transitions() {
        use ProposalState::*;
        assert!(Draft.can_transition_to(Planned));
        assert!(!Draft.can_transition_to(Accepted));
        assert!(Testing.can_transition_to(Building));
        assert!(Building.can_transition_to(Escalated));
        assert!(!Accepted.can_transition_to(Rejected));
        assert!(Escalated.can_transition_to(Building));
        assert!(Ready.can_transition_to(Testing));
    }

    #[test]
    fn only_classes_traits_and_enums_are_types() {
        assert!(Kind::Class.is_type() && Kind::Trait.is_type() && Kind::Enum.is_type());
        assert!(!Kind::Function.is_type() && !Kind::Test.is_type() && !Kind::Module.is_type());
    }
}
