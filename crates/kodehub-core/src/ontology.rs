//! The ontology (build spec A10): every node type, edge type and property Kodehub stores.
//!
//! One definition (`ontology.def`, parsed once) drives everything:
//! - the documents written to `ontology_node_types` / `ontology_edge_types` at bootstrap, which
//!   the API (`GET /api/ontology`) and MCP (`get_ontology`) serve (N-1);
//! - the ArangoDB collection schemas and the named graphs' edge definitions (N-2);
//! - the validator every write passes on its way into the store (N-2, N-3);
//! - the generated reference in `docs/ontology.md`.
//!
//! Property rules (N-3): `req` must be given; `fill` is filled in and saved at creation; `inh`
//! is inherited at read time and stored only when set explicitly; `opt` may be left out and is
//! then not stored; `sys` is set by Kodehub and cannot be written by clients. No property is
//! ever stored as null.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde_json::{json, Map, Value};

/// Collections that hold the stored ontology itself.
pub const NODE_TYPES_COLLECTION: &str = "ontology_node_types";
pub const EDGE_TYPES_COLLECTION: &str = "ontology_edge_types";
/// The hub collection and its two edges (A10.4).
pub const HUBS: &str = "hubs";
pub const HAS_HUB: &str = "has_hub";
pub const HAS_MEMBER: &str = "has_member";
/// The cluster singleton: `meta/cluster`.
pub const CLUSTER_COLLECTION: &str = "meta";
pub const CLUSTER_KEY: &str = "cluster";
pub const CLUSTER_ID: &str = "meta/cluster";
/// The named graph of the cluster-wide edges (hubs, identity and access). The project graph is
/// `kodehub`; the two are separate so a walk inside a project never reaches a hub.
pub const GLOBAL_GRAPH: &str = "kodehub_global";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Req,
    Fill,
    Inh,
    Opt,
    Sys,
}

impl Rule {
    pub fn as_str(&self) -> &'static str {
        match self {
            Rule::Req => "req",
            Rule::Fill => "fill",
            Rule::Inh => "inh",
            Rule::Opt => "opt",
            Rule::Sys => "sys",
        }
    }
    fn parse(s: &str) -> Option<Rule> {
        Some(match s {
            "req" => Rule::Req,
            "fill" => Rule::Fill,
            "inh" => Rule::Inh,
            "opt" => Rule::Opt,
            "sys" => Rule::Sys,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropType {
    Text,
    Markdown,
    Integer,
    Number,
    Boolean,
    Time,
    Hash,
    Color,
    Document,
    /// A list, optionally of one item type.
    List(Option<Box<PropType>>),
    Enum(Vec<String>),
    /// A reference to a node (its id or key), optionally limited to some collections.
    Ref(Vec<String>),
    Bytes,
    /// Any JSON value except null.
    Any,
}

impl PropType {
    pub fn name(&self) -> &'static str {
        match self {
            PropType::Text => "text",
            PropType::Markdown => "markdown",
            PropType::Integer => "integer",
            PropType::Number => "number",
            PropType::Boolean => "boolean",
            PropType::Time => "time",
            PropType::Hash => "hash",
            PropType::Color => "color",
            PropType::Document => "document",
            PropType::List(_) => "list",
            PropType::Enum(_) => "enum",
            PropType::Ref(_) => "ref",
            PropType::Bytes => "bytes",
            PropType::Any => "any",
        }
    }

    /// How the type reads in a table: `enum open|frozen`, `list of text`, `ref org|user`.
    pub fn display(&self) -> String {
        match self {
            PropType::List(Some(t)) => format!("list of {}", t.display()),
            PropType::Enum(v) => format!("enum {}", v.join("|")),
            PropType::Ref(v) if !v.is_empty() => format!("ref {}", v.join("|")),
            other => other.name().to_string(),
        }
    }

    fn parse(s: &str) -> Option<PropType> {
        if let Some(inner) = s.strip_prefix("list<").and_then(|r| r.strip_suffix('>')) {
            return Some(PropType::List(Some(Box::new(PropType::parse(inner)?))));
        }
        if let Some(inner) = s.strip_prefix("enum(").and_then(|r| r.strip_suffix(')')) {
            return Some(PropType::Enum(
                inner.split(',').map(|x| x.trim().to_string()).collect(),
            ));
        }
        if let Some(inner) = s.strip_prefix("ref(").and_then(|r| r.strip_suffix(')')) {
            return Some(PropType::Ref(
                inner.split(',').map(|x| x.trim().to_string()).collect(),
            ));
        }
        Some(match s {
            "text" => PropType::Text,
            "markdown" => PropType::Markdown,
            "integer" => PropType::Integer,
            "number" => PropType::Number,
            "boolean" => PropType::Boolean,
            "time" => PropType::Time,
            "hash" => PropType::Hash,
            "color" => PropType::Color,
            "document" => PropType::Document,
            "list" => PropType::List(None),
            "ref" => PropType::Ref(vec![]),
            "bytes" => PropType::Bytes,
            "any" => PropType::Any,
            _ => return None,
        })
    }

    /// True when `v` is a value of this type. Null is never a value (N-3).
    pub fn accepts(&self, v: &Value) -> bool {
        match self {
            PropType::Text
            | PropType::Markdown
            | PropType::Time
            | PropType::Hash
            | PropType::Bytes
            | PropType::Ref(_) => v.is_string(),
            PropType::Color => v.as_str().is_some_and(valid_color),
            PropType::Integer => v.is_i64() || v.is_u64(),
            PropType::Number => v.is_number(),
            PropType::Boolean => v.is_boolean(),
            PropType::Document => v.is_object(),
            PropType::List(None) => v.is_array(),
            PropType::List(Some(t)) => v.as_array().is_some_and(|a| a.iter().all(|x| t.accepts(x))),
            PropType::Enum(vals) => v.as_str().is_some_and(|s| vals.iter().any(|x| x == s)),
            PropType::Any => !v.is_null(),
        }
    }

    /// The JSON Schema fragment ArangoDB validates this type with.
    pub fn json_schema(&self) -> Value {
        match self {
            PropType::Text
            | PropType::Markdown
            | PropType::Time
            | PropType::Hash
            | PropType::Bytes
            | PropType::Ref(_) => json!({"type": "string"}),
            PropType::Color => json!({"type": "string", "pattern": COLOR_PATTERN}),
            PropType::Integer => json!({"type": "integer"}),
            PropType::Number => json!({"type": "number"}),
            PropType::Boolean => json!({"type": "boolean"}),
            PropType::Document => json!({"type": "object"}),
            PropType::List(None) => json!({"type": "array"}),
            PropType::List(Some(t)) => json!({"type": "array", "items": t.json_schema()}),
            PropType::Enum(vals) => json!({"type": "string", "enum": vals}),
            PropType::Any => {
                json!({"type": ["string", "number", "boolean", "object", "array"]})
            }
        }
    }
}

/// A color is `#rgb`, `#rrggbb` or a plain CSS color name.
pub const COLOR_PATTERN: &str = "^(#[0-9a-fA-F]{3}|#[0-9a-fA-F]{6}|[a-z]{3,20})$";

pub fn valid_color(s: &str) -> bool {
    let hex = |h: &str| (h.len() == 3 || h.len() == 6) && h.chars().all(|c| c.is_ascii_hexdigit());
    match s.strip_prefix('#') {
        Some(h) => hex(h),
        None => (3..=20).contains(&s.len()) && s.chars().all(|c| c.is_ascii_lowercase()),
    }
}

/// How a `fill` property gets its saved value when the writer leaves it out (N-4).
#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    /// A constant.
    Const(Value),
    /// A copy of another property of the same document.
    Copy(String),
    /// The slug of another property of the same document.
    Slug(String),
    /// Computed by the operation that creates the node, and present from the first write.
    Computed,
    /// Computed by Kodehub just after the node is created (it needs the node to exist).
    Late,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    /// The name as stored.
    pub name: String,
    pub ty: PropType,
    pub rule: Rule,
    pub fill: Option<Fill>,
    /// The name build spec A10.2 gives the property, when the stored name differs.
    pub spec_name: Option<String>,
    /// Listed in build spec A10.2 (under `name` or `spec_name`).
    pub in_spec: bool,
    /// A10.2 lists it as a property but the graph holds it as this edge (N-6): not stored.
    pub via_edge: Option<String>,
    /// Added to every type of its scope (`project`, `created_at`, `created_by`: N-8).
    pub base: bool,
    /// A lifecycle property of an immutable node: the decision about it (accepted, by whom,
    /// when) may be recorded after creation; its content never changes (N-7).
    pub lifecycle: bool,
    pub description: String,
}

impl Prop {
    /// Stored on the document (not expressed as an edge).
    pub fn stored(&self) -> bool {
        self.via_edge.is_none()
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("name".into(), json!(self.name));
        o.insert("type".into(), json!(self.ty.name()));
        o.insert("type_text".into(), json!(self.ty.display()));
        match &self.ty {
            PropType::Enum(v) => {
                o.insert("values".into(), json!(v));
            }
            PropType::List(Some(t)) => {
                o.insert("items".into(), json!(t.name()));
            }
            PropType::Ref(v) if !v.is_empty() => {
                o.insert("targets".into(), json!(v));
            }
            _ => {}
        }
        o.insert("rule".into(), json!(self.rule.as_str()));
        match &self.fill {
            Some(Fill::Const(v)) => {
                o.insert("default".into(), v.clone());
            }
            Some(Fill::Copy(p)) => {
                o.insert("fill".into(), json!({"copy_of": p}));
            }
            Some(Fill::Slug(p)) => {
                o.insert("fill".into(), json!({"slug_of": p}));
            }
            Some(Fill::Computed) => {
                o.insert("fill".into(), json!("computed"));
            }
            Some(Fill::Late) => {
                o.insert("fill".into(), json!("computed_after_creation"));
            }
            None => {}
        }
        if let Some(s) = &self.spec_name {
            o.insert("spec_name".into(), json!(s));
        }
        o.insert("in_spec".into(), json!(self.in_spec));
        o.insert("stored".into(), json!(self.stored()));
        if let Some(e) = &self.via_edge {
            o.insert("via_edge".into(), json!(e));
        }
        if self.base {
            o.insert("base".into(), json!(true));
        }
        if self.lifecycle {
            o.insert("lifecycle".into(), json!(true));
        }
        o.insert("description".into(), json!(self.description));
        Value::Object(o)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Cluster-wide.
    Global,
    /// Belongs to exactly one project (hard rule 9).
    Project,
    /// Plumbing outside the graph: listed so that no collection is undescribed, not validated.
    System,
}

impl Scope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Scope::Global => "global",
            Scope::Project => "project",
            Scope::System => "system",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeType {
    /// The plural name of the ArangoDB collection that stores the nodes.
    pub collection: String,
    /// The singular name of the type: what people and agents see as a node's type (N-22).
    pub label: String,
    pub scope: Scope,
    /// Documents are never updated after creation.
    pub immutable: bool,
    /// The kind of hub its nodes are members of (`users` for `user`), if any (N-14).
    pub hub: Option<String>,
    /// The collection is shared with system documents, so it carries no database schema; the
    /// API validates the type's writes.
    pub shared_collection: bool,
    pub props: Vec<Prop>,
    pub description: String,
}

impl NodeType {
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    /// Properties validated on write (system types have none).
    pub fn validated(&self) -> bool {
        self.scope != Scope::System
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("type".into(), json!(self.label));
        o.insert("collection".into(), json!(self.collection));
        o.insert("scope".into(), json!(self.scope.as_str()));
        o.insert("immutable".into(), json!(self.immutable));
        o.insert("description".into(), json!(self.description));
        // the plural thing each node of this type hangs from, and how (N-20, N-22)
        match (&self.hub, self.scope) {
            (Some(h), _) => {
                o.insert(
                    "member_of".into(),
                    json!({"hub": h, "edge": HAS_MEMBER, "cardinality": "1:M"}),
                );
            }
            (None, Scope::Project) => {
                o.insert(
                    "member_of".into(),
                    json!({"type": "project", "collection": "projects", "cardinality": "1:M"}),
                );
            }
            _ => {}
        }
        o.insert(
            "properties".into(),
            Value::Array(self.props.iter().map(Prop::to_json).collect()),
        );
        Value::Object(o)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EdgeType {
    pub name: String,
    pub scope: Scope,
    /// `1:M`, `M:1` or `M:M`, read from → to.
    pub cardinality: String,
    /// Allowed (from collection, to collection) pairs.
    pub pairs: Vec<(String, String)>,
    pub props: Vec<Prop>,
    /// Listed in build spec A10.2.
    pub in_spec: bool,
    pub description: String,
}

impl EdgeType {
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }
    pub fn allows(&self, from: &str, to: &str) -> bool {
        self.pairs.iter().any(|(f, t)| f == from && t == to)
    }
    pub fn from_collections(&self) -> Vec<String> {
        let s: BTreeSet<String> = self.pairs.iter().map(|(f, _)| f.clone()).collect();
        s.into_iter().collect()
    }
    pub fn to_collections(&self) -> Vec<String> {
        let s: BTreeSet<String> = self.pairs.iter().map(|(_, t)| t.clone()).collect();
        s.into_iter().collect()
    }
}

/// One of the six hub kinds: the plural hub and the singular member type (N-14, N-22).
#[derive(Debug, Clone, PartialEq)]
pub struct HubKind {
    /// The plural name of the hub (`users`, `work_queue`).
    pub hub: String,
    /// The singular type of each member (`user`, `work_item`).
    pub member_type: String,
    /// The collection that stores the members.
    pub member_collection: String,
}

impl HubKind {
    pub fn to_json(&self) -> Value {
        json!({
            "hub": self.hub, "hub_collection": HUBS, "hub_id": format!("{HUBS}/{}", self.hub),
            "edge": HAS_MEMBER, "cardinality": "1:M",
            "member_type": self.member_type, "member_collection": self.member_collection,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ontology {
    pub nodes: Vec<NodeType>,
    pub edges: Vec<EdgeType>,
}

const DEFINITION: &str = include_str!("ontology.def");

/// The ontology, parsed once.
pub fn ontology() -> &'static Ontology {
    static O: OnceLock<Ontology> = OnceLock::new();
    O.get_or_init(|| parse(DEFINITION).expect("crates/kodehub-core/src/ontology.def is valid"))
}

fn base_prop(name: &str, ty: PropType, description: &str) -> Prop {
    Prop {
        name: name.into(),
        ty,
        rule: Rule::Sys,
        fill: None,
        spec_name: None,
        in_spec: true,
        via_edge: None,
        base: true,
        lifecycle: false,
        description: description.into(),
    }
}

fn project_prop() -> Prop {
    base_prop(
        "project",
        PropType::Ref(vec!["projects".into()]),
        "The project it belongs to (N-8).",
    )
}

fn stamp_props() -> Vec<Prop> {
    vec![
        base_prop("created_at", PropType::Time, "When it was created (N-8)."),
        base_prop(
            "created_by",
            PropType::Ref(vec![]),
            "Who created it: a user, remote agent or agent id, or `system` (N-8).",
        ),
    ]
}

fn parse_prop(line: &str, n: usize) -> Result<Prop, String> {
    let (head, description) = match line.split_once('|') {
        Some((h, d)) => (h, d.trim()),
        None => (line, ""),
    };
    let mut tok = head.split_whitespace();
    let err = |m: &str| format!("ontology.def line {n}: {m}: `{}`", line.trim());
    let name = tok.next().ok_or_else(|| err("missing property name"))?;
    let ty = tok
        .next()
        .and_then(PropType::parse)
        .ok_or_else(|| err("bad type"))?;
    let rule = tok
        .next()
        .and_then(Rule::parse)
        .ok_or_else(|| err("bad rule"))?;
    let mut p = Prop {
        name: name.to_string(),
        ty,
        rule,
        fill: None,
        spec_name: None,
        in_spec: true,
        via_edge: None,
        base: false,
        lifecycle: false,
        description: description.to_string(),
    };
    for t in tok {
        if let Some(v) = t.strip_prefix('=') {
            let v: Value = serde_json::from_str(v).map_err(|e| err(&format!("default: {e}")))?;
            if !p.ty.accepts(&v) {
                return Err(err("the default is not a value of the type"));
            }
            p.fill = Some(Fill::Const(v));
        } else if let Some(x) = t.strip_prefix("copy(").and_then(|r| r.strip_suffix(')')) {
            p.fill = Some(Fill::Copy(x.to_string()));
        } else if let Some(x) = t.strip_prefix("slug(").and_then(|r| r.strip_suffix(')')) {
            p.fill = Some(Fill::Slug(x.to_string()));
        } else if t == "computed" {
            p.fill = Some(Fill::Computed);
        } else if t == "late" {
            p.fill = Some(Fill::Late);
        } else if let Some(x) = t.strip_prefix("spec:") {
            p.spec_name = Some(x.to_string());
        } else if let Some(x) = t.strip_prefix("via:") {
            p.via_edge = Some(x.to_string());
        } else if t == "+" {
            p.in_spec = false;
        } else if t == "~" {
            p.lifecycle = true;
        } else {
            return Err(err(&format!("unknown word `{t}`")));
        }
    }
    if (p.rule == Rule::Fill) != p.fill.is_some() {
        return Err(err(
            "a `fill` property needs its rule (=value, copy(), slug(), computed, late), \
             and only a `fill` property has one",
        ));
    }
    Ok(p)
}

/// Parse the definition text (see the header of `ontology.def` for the format).
pub fn parse(text: &str) -> Result<Ontology, String> {
    enum Cur {
        None,
        Node(usize),
        Edge(usize),
    }
    let mut nodes: Vec<NodeType> = Vec::new();
    let mut edges: Vec<EdgeType> = Vec::new();
    let mut cur = Cur::None;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let line = raw.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let err = |m: &str| format!("ontology.def line {n}: {m}: `{}`", line.trim());
        if !line.starts_with(' ') {
            let (head, description) = match line.split_once('|') {
                Some((h, d)) => (h, d.trim().to_string()),
                None => (line, String::new()),
            };
            let tok: Vec<&str> = head.split_whitespace().collect();
            match tok.first().copied() {
                Some("node") => {
                    if tok.len() < 4 {
                        return Err(err("node <collection> <label> <scope>"));
                    }
                    let scope = match tok[3] {
                        "global" => Scope::Global,
                        "project" => Scope::Project,
                        "system" => Scope::System,
                        _ => return Err(err("bad scope")),
                    };
                    let mut t = NodeType {
                        collection: tok[1].to_string(),
                        label: tok[2].to_string(),
                        scope,
                        immutable: false,
                        hub: None,
                        shared_collection: false,
                        props: Vec::new(),
                        description,
                    };
                    for w in &tok[4..] {
                        if *w == "immutable" {
                            t.immutable = true;
                        } else if *w == "shared" {
                            t.shared_collection = true;
                        } else if let Some(h) = w.strip_prefix("hub:") {
                            t.hub = Some(h.to_string());
                        } else {
                            return Err(err(&format!("unknown word `{w}`")));
                        }
                    }
                    nodes.push(t);
                    cur = Cur::Node(nodes.len() - 1);
                }
                Some("edge") => {
                    if tok.len() < 4 {
                        return Err(err("edge <name> <scope> <cardinality>"));
                    }
                    let scope = match tok[2] {
                        "global" => Scope::Global,
                        "project" => Scope::Project,
                        _ => return Err(err("bad scope")),
                    };
                    if !["1:M", "M:1", "M:M", "1:1"].contains(&tok[3]) {
                        return Err(err("bad cardinality"));
                    }
                    let mut e = EdgeType {
                        name: tok[1].to_string(),
                        scope,
                        cardinality: tok[3].to_string(),
                        pairs: Vec::new(),
                        props: Vec::new(),
                        in_spec: true,
                        description,
                    };
                    for w in &tok[4..] {
                        if *w == "+" {
                            e.in_spec = false;
                        } else {
                            return Err(err(&format!("unknown word `{w}`")));
                        }
                    }
                    edges.push(e);
                    cur = Cur::Edge(edges.len() - 1);
                }
                _ => return Err(err("expected `node` or `edge`")),
            }
            continue;
        }
        let body = line.trim_start();
        match cur {
            Cur::None => return Err(err("a property before any node or edge")),
            Cur::Node(ix) => nodes[ix].props.push(parse_prop(body, n)?),
            Cur::Edge(ix) => {
                if let Some(rest) = body.strip_prefix("pair ") {
                    let (from, to) = rest
                        .split_once("->")
                        .ok_or_else(|| err("pair <from,..> -> <to,..>"))?;
                    for f in from.split(',').map(str::trim) {
                        for t in to.split(',').map(str::trim) {
                            let p = (f.to_string(), t.to_string());
                            if !edges[ix].pairs.contains(&p) {
                                edges[ix].pairs.push(p);
                            }
                        }
                    }
                } else {
                    edges[ix].props.push(parse_prop(body, n)?);
                }
            }
        }
    }
    // the properties every document of a scope carries (N-8)
    for t in &mut nodes {
        if t.scope == Scope::Project {
            let mut base = vec![project_prop()];
            base.extend(stamp_props());
            for b in base.into_iter().rev() {
                if t.prop(&b.name).is_none() {
                    t.props.insert(0, b);
                }
            }
        }
    }
    for e in &mut edges {
        let mut base = Vec::new();
        if e.scope == Scope::Project {
            base.push(project_prop());
        }
        base.extend(stamp_props());
        for b in base.into_iter().rev() {
            if e.prop(&b.name).is_none() {
                e.props.insert(0, b);
            }
        }
    }
    let o = Ontology { nodes, edges };
    o.check()?;
    Ok(o)
}

/// What a write is checked against: an insert of a whole document, or a patch of some of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    Insert,
    Patch,
}

/// The stamp put on new documents (N-8).
#[derive(Debug, Clone)]
pub struct Stamp {
    pub at: String,
    pub by: String,
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn is_system_attr(k: &str) -> bool {
    matches!(k, "_key" | "_id" | "_rev" | "_from" | "_to")
}

/// True for `<collection>/<key>`: text that can name a node.
fn is_node_id(s: &str) -> bool {
    s.split_once('/')
        .is_some_and(|(c, k)| !c.is_empty() && !k.is_empty() && !c.contains(' '))
}

impl Ontology {
    /// Internal consistency of the definition.
    fn check(&self) -> Result<(), String> {
        let mut labels = BTreeSet::new();
        let mut colls = BTreeSet::new();
        for t in &self.nodes {
            if !labels.insert(t.label.as_str()) {
                return Err(format!("type label `{}` is used twice", t.label));
            }
            if !colls.insert(t.collection.as_str()) && !t.shared_collection {
                return Err(format!("collection `{}` is used twice", t.collection));
            }
            let mut names = BTreeSet::new();
            for p in &t.props {
                if !names.insert(p.name.as_str()) {
                    return Err(format!("{}.{} is defined twice", t.collection, p.name));
                }
                for src in match &p.fill {
                    Some(Fill::Copy(s)) | Some(Fill::Slug(s)) => vec![s],
                    _ => vec![],
                } {
                    if t.prop(src).is_none() {
                        return Err(format!(
                            "{}.{} is filled from the unknown property `{src}`",
                            t.collection, p.name
                        ));
                    }
                }
                if let Some(e) = &p.via_edge {
                    if !self.edges.iter().any(|x| &x.name == e) {
                        return Err(format!(
                            "{}.{} names the unknown edge `{e}`",
                            t.collection, p.name
                        ));
                    }
                }
            }
        }
        let mut enames = BTreeSet::new();
        for e in &self.edges {
            if !enames.insert(e.name.as_str()) || colls.contains(e.name.as_str()) {
                return Err(format!("edge `{}` is defined twice", e.name));
            }
            if e.pairs.is_empty() {
                return Err(format!("edge `{}` has no endpoint pair", e.name));
            }
            for (f, t) in &e.pairs {
                for c in [f, t] {
                    if !self.nodes.iter().any(|n| &n.collection == c) {
                        return Err(format!("edge `{}` names unknown collection `{c}`", e.name));
                    }
                }
            }
        }
        for h in self.hub_kinds() {
            let hub = self.node(HUBS).ok_or("no `hubs` node type")?;
            match hub.prop("kind").map(|p| &p.ty) {
                Some(PropType::Enum(v)) if v.contains(&h.hub) => {}
                _ => return Err(format!("hub kind `{}` is not in hubs.kind", h.hub)),
            }
        }
        Ok(())
    }

    /// The node type stored in `collection` (for a shared collection: its described type).
    pub fn node(&self, collection: &str) -> Option<&NodeType> {
        self.nodes.iter().find(|t| t.collection == collection)
    }

    pub fn node_by_label(&self, label: &str) -> Option<&NodeType> {
        self.nodes.iter().find(|t| t.label == label)
    }

    pub fn edge(&self, name: &str) -> Option<&EdgeType> {
        self.edges.iter().find(|e| e.name == name)
    }

    /// The singular type label of a node id or collection (`users/bob` → `user`).
    pub fn label_of(&self, id_or_collection: &str) -> Option<&str> {
        let coll = id_or_collection
            .split_once('/')
            .map(|x| x.0)
            .unwrap_or(id_or_collection);
        if id_or_collection == CLUSTER_ID {
            return Some("cluster");
        }
        self.node(coll).map(|t| t.label.as_str())
    }

    /// Every collection of the given kind and scope.
    pub fn collections(&self, scope: Scope, edges: bool) -> Vec<&str> {
        if edges {
            self.edges
                .iter()
                .filter(|e| e.scope == scope)
                .map(|e| e.name.as_str())
                .collect()
        } else {
            let mut seen = BTreeSet::new();
            self.nodes
                .iter()
                .filter(|t| t.scope == scope)
                .map(|t| t.collection.as_str())
                .filter(|c| seen.insert(*c))
                .collect()
        }
    }

    /// The six hub kinds, in definition order (N-14).
    pub fn hub_kinds(&self) -> Vec<HubKind> {
        self.nodes
            .iter()
            .filter_map(|t| {
                t.hub.as_ref().map(|h| HubKind {
                    hub: h.clone(),
                    member_type: t.label.clone(),
                    member_collection: t.collection.clone(),
                })
            })
            .collect()
    }

    /// The hub kind whose members live in `collection`.
    pub fn hub_kind_of(&self, collection: &str) -> Option<HubKind> {
        self.hub_kinds()
            .into_iter()
            .find(|h| h.member_collection == collection)
    }

    /// The `inh` properties of the type stored in `collection`.
    pub fn inherited_props(&self, collection: &str) -> Vec<&Prop> {
        self.node(collection)
            .map(|t| t.props.iter().filter(|p| p.rule == Rule::Inh).collect())
            .unwrap_or_default()
    }

    fn props_of(&self, collection: &str) -> Option<(&[Prop], bool, &str)> {
        if let Some(t) = self.node(collection) {
            return Some((&t.props, t.validated(), &t.label));
        }
        self.edge(collection)
            .map(|e| (e.props.as_slice(), true, e.name.as_str()))
    }

    /// True when the ontology describes this collection (node or edge).
    pub fn knows(&self, collection: &str) -> bool {
        self.props_of(collection).is_some()
    }

    /// Bring a document about to be inserted into `collection` in line with the ontology, or
    /// say why it cannot be stored (N-2, N-3, N-4):
    /// - nulls are dropped (a property that is left out is not stored);
    /// - `created_at` / `created_by` are stamped where the type has them;
    /// - `fill` properties with a constant, copy or slug rule are filled in;
    /// - an unknown collection, an unknown property, a value of the wrong type, a missing
    ///   `req` property and an edge between a disallowed pair are refused.
    pub fn prepare_insert(
        &self,
        collection: &str,
        doc: &mut Map<String, Value>,
        stamp: &Stamp,
    ) -> Result<(), String> {
        let Some((props, validated, label)) = self.props_of(collection) else {
            return Err(format!(
                "ontology: `{collection}` is not a node or edge type"
            ));
        };
        if !validated {
            return Ok(());
        }
        let shared = self.node(collection).is_some_and(|t| t.shared_collection);
        if shared && doc.get("_key").and_then(Value::as_str) != Some(CLUSTER_KEY) {
            // a system document in a collection the cluster node shares
            return Ok(());
        }
        doc.retain(|_, v| !v.is_null());
        // `created_by` is a reference (N-8, D-085): the id of who wrote it, or `system`. A
        // bare word a caller passed down (`seed`, `human`, `kodehub`) names no node, so the
        // writer of the request stands in its place.
        if props.iter().any(|p| p.name == "created_by" && p.stored()) {
            let names_no_node = doc
                .get("created_by")
                .is_some_and(|v| !v.as_str().is_some_and(|s| s == "system" || is_node_id(s)));
            if names_no_node {
                doc.insert("created_by".into(), json!(stamp.by));
            }
        }
        for p in props.iter().filter(|p| p.stored()) {
            if doc.contains_key(&p.name) {
                continue;
            }
            match p.name.as_str() {
                "created_at" => {
                    doc.insert(p.name.clone(), json!(stamp.at));
                }
                "created_by" => {
                    doc.insert(p.name.clone(), json!(stamp.by));
                }
                _ => {}
            }
        }
        // constants first, so a copy or slug may read a filled value
        for p in props {
            if let (Some(Fill::Const(v)), false) = (&p.fill, doc.contains_key(&p.name)) {
                doc.insert(p.name.clone(), v.clone());
            }
        }
        for p in props {
            if doc.contains_key(&p.name) {
                continue;
            }
            match &p.fill {
                Some(Fill::Copy(src)) => {
                    if let Some(v) = doc.get(src).cloned() {
                        doc.insert(p.name.clone(), v);
                    }
                }
                Some(Fill::Slug(src)) => {
                    if let Some(s) = doc.get(src).and_then(Value::as_str) {
                        doc.insert(p.name.clone(), json!(slug(s)));
                    }
                }
                _ => {}
            }
        }
        self.check_values(collection, label, props, doc)?;
        for p in props.iter().filter(|p| p.stored()) {
            let needed = match (&p.rule, &p.fill) {
                (Rule::Req, _) => true,
                (Rule::Fill, Some(Fill::Late)) => false,
                (Rule::Fill, _) => true,
                _ => p.base,
            };
            if needed && !doc.contains_key(&p.name) {
                return Err(format!(
                    "ontology: a `{label}` needs `{}` ({})",
                    p.name,
                    p.rule.as_str()
                ));
            }
        }
        if let Some(e) = self.edge(collection) {
            let end = |k: &str| -> Result<String, String> {
                doc.get(k)
                    .and_then(Value::as_str)
                    .and_then(|id| id.split_once('/'))
                    .map(|x| x.0.to_string())
                    .ok_or_else(|| format!("ontology: a `{}` edge needs `{k}`", e.name))
            };
            let (from, to) = (end("_from")?, end("_to")?);
            if !e.allows(&from, &to) {
                return Err(format!(
                    "ontology: a `{}` edge cannot connect `{from}` to `{to}`",
                    e.name
                ));
            }
        }
        Ok(())
    }

    /// The stored property names of a validated collection and the ones every document must
    /// have. `None` for a collection that carries no schema (system and shared collections).
    pub fn stored_names(&self, collection: &str) -> Option<(Vec<&str>, Vec<&str>)> {
        let (props, validated, _) = self.props_of(collection)?;
        if !validated || self.node(collection).is_some_and(|t| t.shared_collection) {
            return None;
        }
        let stored: Vec<&Prop> = props.iter().filter(|p| p.stored()).collect();
        let needed = stored
            .iter()
            .filter(|p| match (&p.rule, &p.fill) {
                (Rule::Req, _) => true,
                (Rule::Fill, Some(Fill::Late)) => false,
                (Rule::Fill, _) => true,
                _ => p.base,
            })
            .map(|p| p.name.as_str())
            .collect();
        Some((stored.iter().map(|p| p.name.as_str()).collect(), needed))
    }

    /// Bring a document an earlier build stored into line with the ontology (N-2, N-3, N-8):
    /// properties under a retired name move to the current one, nulls and properties the
    /// ontology does not describe are dropped, a missing creation stamp is set (`at` is used
    /// when the document itself carries no time), and constant, copy and slug defaults are
    /// filled in. Returns what was done, one short note per change (empty: nothing to do), or
    /// why the document still cannot pass (a missing `req` value, a value of the wrong type).
    pub fn repair_document(
        &self,
        collection: &str,
        doc: &mut Map<String, Value>,
        renames: &[(&str, &str)],
        at: &str,
    ) -> Result<Vec<String>, String> {
        let Some((props, _, label)) = self.props_of(collection) else {
            return Err(format!(
                "ontology: `{collection}` is not a node or edge type"
            ));
        };
        let mut notes = Vec::new();
        let known = |k: &str| props.iter().any(|p| p.name == k && p.stored());
        for (old, new) in renames {
            if !known(old) && doc.contains_key(*old) {
                let v = doc.remove(*old).unwrap_or(Value::Null);
                if known(new) && !doc.contains_key(*new) && !v.is_null() {
                    doc.insert((*new).to_string(), v);
                    notes.push(format!("renamed {old} to {new}"));
                } else {
                    notes.push(format!("dropped {old}"));
                }
            }
        }
        let before = doc.len();
        doc.retain(|_, v| !v.is_null());
        if doc.len() != before {
            notes.push("dropped nulls".into());
        }
        let unknown: Vec<String> = doc
            .keys()
            .filter(|k| !is_system_attr(k) && !known(k))
            .cloned()
            .collect();
        for k in unknown {
            doc.remove(&k);
            notes.push(format!("dropped {k}"));
        }
        if known("created_at") && !doc.contains_key("created_at") {
            // the document's own record of when it happened, when it has one
            let own = [
                "at",
                "started_at",
                "queued_at",
                "ran_at",
                "requested_at",
                "updated_at",
                "finished_at",
            ]
            .iter()
            .find_map(|k| doc.get(*k).and_then(Value::as_str).map(str::to_string));
            doc.insert(
                "created_at".into(),
                json!(own.unwrap_or_else(|| at.to_string())),
            );
            notes.push("set created_at".into());
        }
        if known("created_by") && !doc.contains_key("created_by") {
            doc.insert("created_by".into(), json!("system"));
            notes.push("set created_by".into());
        }
        if known("project") && !doc.contains_key("project") {
            // project documents and edges are keyed `<project>.<rest>`
            let from = doc
                .get("_from")
                .and_then(Value::as_str)
                .and_then(|id| id.split_once('/'))
                .map(|x| x.1)
                .or_else(|| doc.get("_key").and_then(Value::as_str));
            if let Some((project, _)) = from.and_then(|k| k.split_once('.')) {
                doc.insert("project".into(), json!(project));
                notes.push("set project".into());
            }
        }
        for p in props.iter().filter(|p| p.stored()) {
            if let (Some(Fill::Const(v)), false) = (&p.fill, doc.contains_key(&p.name)) {
                doc.insert(p.name.clone(), v.clone());
                notes.push(format!("filled {}", p.name));
            }
        }
        for p in props.iter().filter(|p| p.stored()) {
            if doc.contains_key(&p.name) {
                continue;
            }
            let v = match &p.fill {
                Some(Fill::Copy(src)) => doc.get(src).cloned(),
                Some(Fill::Slug(src)) => {
                    doc.get(src).and_then(Value::as_str).map(|s| json!(slug(s)))
                }
                _ => None,
            };
            if let Some(v) = v {
                doc.insert(p.name.clone(), v);
                notes.push(format!("filled {}", p.name));
            }
        }
        self.check_values(collection, label, props, doc)?;
        if let Some((_, needed)) = self.stored_names(collection) {
            if let Some(missing) = needed.iter().find(|n| !doc.contains_key(**n)) {
                return Err(format!("ontology: a `{label}` needs `{missing}`"));
            }
        }
        Ok(notes)
    }

    /// True when a patch may be applied to a node of an immutable type: it touches lifecycle
    /// properties only (N-7).
    pub fn immutable_allows(&self, collection: &str, patch: &Map<String, Value>) -> bool {
        let Some(t) = self.node(collection) else {
            return false;
        };
        !t.immutable
            || patch
                .keys()
                .filter(|k| !is_system_attr(k))
                .all(|k| t.prop(k).is_some_and(|p| p.lifecycle))
    }

    /// Check a patch of a document in `collection`: only known properties with values of the
    /// right type. A null removes the property, which a `req` or `fill` property refuses.
    pub fn check_patch(&self, collection: &str, patch: &Map<String, Value>) -> Result<(), String> {
        let Some((props, validated, label)) = self.props_of(collection) else {
            return Err(format!(
                "ontology: `{collection}` is not a node or edge type"
            ));
        };
        if !validated || self.node(collection).is_some_and(|t| t.shared_collection) {
            return Ok(());
        }
        for (k, v) in patch {
            if !v.is_null() || is_system_attr(k) {
                continue;
            }
            if let Some(p) = props.iter().find(|p| &p.name == k) {
                if matches!(p.rule, Rule::Req | Rule::Fill) || p.base {
                    return Err(format!(
                        "ontology: `{k}` of a `{label}` cannot be removed ({})",
                        p.rule.as_str()
                    ));
                }
            }
        }
        self.check_values(collection, label, props, patch)
    }

    fn check_values(
        &self,
        collection: &str,
        label: &str,
        props: &[Prop],
        doc: &Map<String, Value>,
    ) -> Result<(), String> {
        for (k, v) in doc {
            if is_system_attr(k) {
                continue;
            }
            let Some(p) = props.iter().find(|p| &p.name == k) else {
                return Err(format!(
                    "ontology: `{k}` is not a property of `{label}` (collection `{collection}`)"
                ));
            };
            if let Some(e) = &p.via_edge {
                return Err(format!(
                    "ontology: `{k}` of a `{label}` is the `{e}` edge, not a stored property"
                ));
            }
            if !v.is_null() && !p.ty.accepts(v) {
                return Err(format!(
                    "ontology: `{k}` of a `{label}` must be {} (got {v})",
                    p.ty.display()
                ));
            }
        }
        Ok(())
    }

    /// Check a document or patch a *client* sent for `collection`: everything `check_patch`
    /// refuses, and any `sys` property (N-3).
    pub fn check_client(&self, collection: &str, body: &Map<String, Value>) -> Result<(), String> {
        let Some((props, _, label)) = self.props_of(collection) else {
            return Err(format!(
                "ontology: `{collection}` is not a node or edge type"
            ));
        };
        for k in body.keys() {
            if let Some(p) = props.iter().find(|p| &p.name == k) {
                if p.rule == Rule::Sys {
                    return Err(format!(
                        "ontology: `{k}` of a `{label}` is set by Kodehub and cannot be written"
                    ));
                }
            }
        }
        self.check_values(collection, label, props, body)
    }

    /// Check a hub's `defaults` against its member kind: only `inh` properties of the member
    /// type, with values of the right type (N-18).
    pub fn check_hub_defaults(&self, hub_kind: &str, defaults: &Value) -> Result<(), String> {
        let kind = self
            .hub_kinds()
            .into_iter()
            .find(|h| h.hub == hub_kind)
            .ok_or_else(|| format!("ontology: `{hub_kind}` is not a hub kind"))?;
        let Some(map) = defaults.as_object() else {
            return Err("ontology: a hub's `defaults` is a document".into());
        };
        let member = self
            .node(&kind.member_collection)
            .ok_or("ontology: the hub's member type is missing")?;
        for (k, v) in map {
            match member.prop(k) {
                Some(p) if p.rule == Rule::Inh => {
                    if !p.ty.accepts(v) {
                        return Err(format!(
                            "ontology: the default `{k}` of `{}` must be {} (got {v})",
                            kind.member_type,
                            p.ty.display()
                        ));
                    }
                }
                Some(p) => {
                    return Err(format!(
                    "ontology: `{k}` of `{}` is `{}`, not inherited, so a hub cannot default it",
                    kind.member_type,
                    p.rule.as_str()
                ))
                }
                None => {
                    return Err(format!(
                        "ontology: `{k}` is not a property of `{}`",
                        kind.member_type
                    ))
                }
            }
        }
        Ok(())
    }

    /// Check the cluster's `defaults`: every key is an `inh` property of some type, and the
    /// value fits every type that has it.
    pub fn check_cluster_defaults(&self, defaults: &Value) -> Result<(), String> {
        let Some(map) = defaults.as_object() else {
            return Err("ontology: the cluster's `defaults` is a document".into());
        };
        for (k, v) in map {
            let users: Vec<&Prop> = self
                .nodes
                .iter()
                .filter_map(|t| t.prop(k))
                .filter(|p| p.rule == Rule::Inh)
                .collect();
            if users.is_empty() {
                return Err(format!(
                    "ontology: `{k}` is not an inherited property of any type"
                ));
            }
            if let Some(p) = users.iter().find(|p| !p.ty.accepts(v)) {
                return Err(format!(
                    "ontology: the default `{k}` must be {} (got {v})",
                    p.ty.display()
                ));
            }
        }
        Ok(())
    }

    /// The ArangoDB schema (`{rule, level, message}`) of a collection, or `None` for one that
    /// carries no schema (system and shared collections).
    pub fn collection_schema(&self, collection: &str) -> Option<Value> {
        let (props, validated, label) = self.props_of(collection)?;
        if !validated || self.node(collection).is_some_and(|t| t.shared_collection) {
            return None;
        }
        let mut properties = Map::new();
        // system attributes are not validated by ArangoDB; listing them keeps the rule
        // readable as "these and nothing else"
        for k in ["_key", "_id", "_rev", "_from", "_to"] {
            properties.insert(k.into(), json!({}));
        }
        let mut required: Vec<&str> = Vec::new();
        for p in props.iter().filter(|p| p.stored()) {
            properties.insert(p.name.clone(), p.ty.json_schema());
            let needed = match (&p.rule, &p.fill) {
                (Rule::Req, _) => true,
                (Rule::Fill, Some(Fill::Late)) => false,
                (Rule::Fill, _) => true,
                _ => p.base,
            };
            if needed {
                required.push(&p.name);
            }
        }
        let mut rule = json!({
            "type": "object",
            "properties": properties,
            "additionalProperties": false,
        });
        // ArangoDB refuses an empty `required` list
        if !required.is_empty() {
            rule["required"] = json!(required);
        }
        Some(json!({
            "rule": rule,
            // new and changed documents must pass; a document written before the schema
            // existed can still be changed (D-083)
            "level": "moderate",
            "message": format!(
                "ontology: the document is not a valid `{label}` (collection `{collection}`): \
                 an unknown property, a wrong type, a null or a missing required property"
            ),
        }))
    }

    /// Edge definitions of a named graph: (edge, from collections, to collections).
    pub fn edge_definitions(&self, scope: Scope) -> Vec<(String, Vec<String>, Vec<String>)> {
        self.edges
            .iter()
            .filter(|e| e.scope == scope)
            .map(|e| (e.name.clone(), e.from_collections(), e.to_collections()))
            .collect()
    }

    /// The documents stored in `ontology_node_types`, keyed by the singular type label.
    pub fn node_type_documents(&self) -> Vec<Value> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut d = t.to_json();
                d["_key"] = json!(t.label);
                d["order"] = json!(i);
                d
            })
            .collect()
    }

    /// The documents stored in `ontology_edge_types`, keyed by the edge name.
    pub fn edge_type_documents(&self) -> Vec<Value> {
        self.edges
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let pairs: Vec<Value> = e
                    .pairs
                    .iter()
                    .map(|(f, t)| {
                        json!({
                            "from": f, "to": t,
                            "from_type": self.label_of(f), "to_type": self.label_of(t),
                        })
                    })
                    .collect();
                let mut d = json!({
                    "_key": e.name, "name": e.name, "scope": e.scope.as_str(),
                    "cardinality": e.cardinality, "pairs": pairs, "in_spec": e.in_spec,
                    "graph": if e.scope == Scope::Global { GLOBAL_GRAPH } else { "kodehub" },
                    "properties": e.props.iter().map(Prop::to_json).collect::<Vec<_>>(),
                    "description": e.description, "order": i,
                });
                if e.name == HAS_MEMBER {
                    // the plural hub and the singular member type, stated pair by pair (N-22)
                    d["hub_pairs"] =
                        Value::Array(self.hub_kinds().iter().map(HubKind::to_json).collect());
                }
                d
            })
            .collect()
    }

    /// The whole ontology as one document: what `GET /api/ontology` and MCP `get_ontology`
    /// return when built from stored documents (`from_documents`) or from this definition.
    pub fn to_json(&self) -> Value {
        assemble(self.node_type_documents(), self.edge_type_documents())
    }

    /// The generated reference for `docs/ontology.md`.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let esc = |s: &str| s.replace('|', "\\|");
        out.push_str("### Hubs: plural hub, singular member (N-14, N-22)\n\n");
        out.push_str("| Hub (plural, a node in `hubs`) | Edge | Card. | Member type (singular) | Members are stored in |\n|---|---|---|---|---|\n");
        for h in self.hub_kinds() {
            out.push_str(&format!(
                "| `{}` | `has_member` | 1:M | `{}` | `{}` |\n",
                h.hub, h.member_type, h.member_collection
            ));
        }
        out.push_str("\n### Node types\n\n");
        out.push_str("| Type (singular) | Collection (plural) | Scope | Hangs from | One node is |\n|---|---|---|---|---|\n");
        for t in &self.nodes {
            let from = match (&t.hub, t.scope) {
                (Some(h), _) => format!("hub `{h}` --1:M--> `{}`", t.label),
                (None, Scope::Project) => format!("`project` --1:M--> `{}`", t.label),
                _ => "—".to_string(),
            };
            out.push_str(&format!(
                "| `{}` | `{}` | {}{} | {} | {} |\n",
                t.label,
                t.collection,
                t.scope.as_str(),
                if t.immutable { ", immutable" } else { "" },
                from,
                esc(&t.description)
            ));
        }
        out.push_str("\n### Properties\n\n");
        out.push_str(
            "Rules: `req` required, `fill` saved default, `inh` inherited, `opt` optional, \
             `sys` set by Kodehub. \"A10.2 name\" is the name the build spec gives a property \
             that is stored under another name (D-083); \"added\" marks a property the build \
             spec does not list.\n\n",
        );
        let prop_table = |out: &mut String, props: &[Prop]| {
            out.push_str(
                "| Property | Type | Rule | Default or source | Notes |\n|---|---|---|---|---|\n",
            );
            for p in props {
                let default = match &p.fill {
                    Some(Fill::Const(v)) => format!("`{v}`"),
                    Some(Fill::Copy(s)) => format!("copied from `{s}`"),
                    Some(Fill::Slug(s)) => format!("slug of `{s}`"),
                    Some(Fill::Computed) => "computed at creation".into(),
                    Some(Fill::Late) => "computed just after creation".into(),
                    None => String::new(),
                };
                let mut notes = Vec::new();
                if let Some(s) = &p.spec_name {
                    notes.push(format!("A10.2 name: `{s}`"));
                }
                if let Some(e) = &p.via_edge {
                    notes.push(format!("not stored: the `{e}` edge"));
                }
                if !p.in_spec {
                    notes.push("added".to_string());
                }
                if !p.description.is_empty() {
                    notes.push(esc(&p.description));
                }
                out.push_str(&format!(
                    "| `{}` | {} | `{}` | {} | {} |\n",
                    p.name,
                    esc(&p.ty.display()),
                    p.rule.as_str(),
                    esc(&default),
                    notes.join(". ")
                ));
            }
            out.push('\n');
        };
        for t in self.nodes.iter().filter(|t| t.validated()) {
            out.push_str(&format!(
                "#### `{}` (collection `{}`)\n\n",
                t.label, t.collection
            ));
            prop_table(&mut out, &t.props);
        }
        out.push_str("### Edge types\n\n");
        out.push_str("| Edge | From → to | Card. | Graph | Meaning |\n|---|---|---|---|---|\n");
        for e in &self.edges {
            let mut by_from: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for (f, t) in &e.pairs {
                by_from.entry(f).or_default().push(t);
            }
            let pairs: Vec<String> = by_from
                .iter()
                .map(|(f, ts)| {
                    format!(
                        "`{f}` → {}",
                        ts.iter()
                            .map(|t| format!("`{t}`"))
                            .collect::<Vec<_>>()
                            .join(" \\| ")
                    )
                })
                .collect();
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {}{} |\n",
                e.name,
                pairs.join("; "),
                e.cardinality,
                if e.scope == Scope::Global {
                    "global"
                } else {
                    "project"
                },
                esc(&e.description),
                if e.in_spec { "" } else { " (added)" }
            ));
        }
        out.push_str("\n### Edge properties\n\n");
        for e in &self.edges {
            let own: Vec<Prop> = e.props.iter().filter(|p| !p.base).cloned().collect();
            if own.is_empty() {
                continue;
            }
            out.push_str(&format!("#### `{}`\n\n", e.name));
            prop_table(&mut out, &own);
        }
        out.push_str(
            "Every edge also carries `created_at` and `created_by`, and a project edge its \
             `project`.\n",
        );
        out
    }
}

/// Put stored (or generated) type documents together as the one ontology document.
pub fn assemble(mut node_types: Vec<Value>, mut edge_types: Vec<Value>) -> Value {
    let clean = |v: &mut Vec<Value>| {
        v.sort_by_key(|d| d["order"].as_i64().unwrap_or(0));
        for d in v.iter_mut() {
            if let Some(o) = d.as_object_mut() {
                for k in ["_key", "_id", "_rev", "order"] {
                    o.remove(k);
                }
            }
        }
    };
    clean(&mut node_types);
    clean(&mut edge_types);
    let hubs = edge_types
        .iter()
        .find(|e| e["name"] == HAS_MEMBER)
        .map(|e| e["hub_pairs"].clone())
        .unwrap_or_else(|| json!([]));
    json!({
        "rules": {
            "req": "must be given",
            "fill": "filled in and saved at creation by a deterministic rule if left out",
            "inh": "inherited at read time: the node, its contains parent, the project, its hub chain, the owning organization, the cluster; stored only when set explicitly",
            "opt": "may be left out and is then not stored",
            "sys": "set by Kodehub; cannot be written by clients",
        },
        "pattern": "plural hub --has_member 1:M--> singular member type; a project --1:M--> each project-scoped type",
        "hubs": hubs,
        "node_types": node_types,
        "edge_types": edge_types,
    })
}

#[cfg(test)]
mod tests {
    /// Properties whose rule differs from build spec A10.2 on purpose (D-083). Filled in from
    /// the definition; a new difference fails `every_a10_2_node_edge_and_property_is_defined`.
    /// Where a property's type or enumeration is not the one A10.2 lists (D-133). Each is a
    /// deliberate difference: the system's own vocabulary is wider or older than the table's,
    /// and the stored name's description says how the two map. A difference that is not in
    /// this list fails `every_a10_2_node_edge_and_property_is_defined`.
    const TYPE_DIFFERENCES: &[&str] = &[
        // stored as a boolean; `status` active|disabled is derived (D-083)
        "users.disabled: boolean (A10.2: enum active|disabled)",
        "remote_agents.disabled: boolean (A10.2: enum active|disabled)",
        // the credential kinds of the layered settings: an LLM key is an API key or a
        // subscription token (the two are handled differently by rule), and there is no
        // cloud key yet
        "secrets.kind: enum api_key|deploy_key|git_token|subscription_token (A10.2: enum cloud_key|deploy_key|git_token|llm_key)",
        // the queue's states are the v0.1 workflow's (queued, claimed, in_review, negotiating,
        // waiting_human, blocked, done, failed, absorbed, withdrawn …): open text
        "work_items.state: text (A10.2: enum accepted|claimed|in_progress|in_review|negotiating|queued|rejected|withdrawn)",
        // the intent is one structured document, not a list
        "work_items.intent: document (A10.2: list)",
        // the owner is an actor id or `hub`, which is not a node
        "work_items.owner: text (A10.2: ref)",
        "requirements.state: text (A10.2: enum accepted|proposed|retired)",
        // a requirement's content is structured (statement, rationale, acceptance)
        "requirement_versions.content: document (A10.2: text)",
        "requirement_versions.state: text (A10.2: enum accepted|candidate|discarded)",
        "use_cases.state: text (A10.2: enum draft|live|retired)",
        "agent_chats.state: text (A10.2: enum open|resolved)",
        // lifecycle while being built: planned, in_build, ready_for_test, live
        "contexts.lifecycle: text (A10.2: enum active|retired)",
        "containers.lifecycle: text (A10.2: enum active|retired)",
        // A10.2 names no languages; the decomposed ones are Rust and Python
        "components.language: enum python|rust (A10.2: enum)",
        "components.lifecycle: text (A10.2: enum active|retired)",
        "code.kind: enum class|enum|function|module|trait (A10.2: enum class|enum|function|trait)",
        "code.language: enum css|dockerfile|html|javascript|json|makefile|python|rust|shell|sql|text|toml|typescript|yaml (A10.2: enum)",
        "code.lifecycle: text (A10.2: enum active|retired)",
        "tests.lifecycle: text (A10.2: enum active|retired)",
        // pass, fail, error, skipped as the test containers report them
        "test_logs.status: text (A10.2: enum error|failed|passed)",
        // fractions of a millisecond are kept
        "test_logs.duration_ms: number (A10.2: integer)",
        // test_run and backup; Git sync is run by the CLI and has no hub schedule (D-116)
        "schedules.action: text (A10.2: enum backup|git_export|sweep|test)",
        "deployments.state: text (A10.2: enum awaiting_approval|failed|pending|running|succeeded)",
        // a step's detail is structured
        "deploy_logs.detail: document (A10.2: text)",
    ];
    const ENDPOINT_DIFFERENCES: &[&str] = &[];

    /// The collection an A10.2 edge end names: a collection, a singular type name, or the
    /// cluster. `None` for prose.
    fn endpoint_collection(o: &Ontology, word: &str) -> Option<String> {
        if word == "cluster" {
            return Some("meta".into());
        }
        if word.len() < 3 {
            return None;
        }
        if o.node(word).is_some() {
            return Some(word.to_string());
        }
        o.nodes
            .iter()
            .find(|n| n.label == word)
            .map(|n| n.collection.clone())
    }

    const RULE_DIFFERENCES: &[&str] = &[
        "projects.owner: opt (A10.2: req)",
        "work_items.title: fill (A10.2: req)",
        "work_items.intent: opt (A10.2: fill)",
        "agents.prompt: opt (A10.2: req)",
        "contexts.lifecycle: opt (A10.2: fill)",
        "containers.lifecycle: opt (A10.2: fill)",
        "components.lifecycle: opt (A10.2: fill)",
        "code.lifecycle: opt (A10.2: fill)",
        "tests.level: opt (A10.2: req)",
        "tests.lifecycle: opt (A10.2: fill)",
    ];
    use super::*;

    fn stamp() -> Stamp {
        Stamp {
            at: "2026-12-10T00:00:00.000Z".into(),
            by: "users/test".into(),
        }
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn the_definition_parses_and_is_consistent() {
        let o = ontology();
        assert!(o.nodes.len() > 40, "{} node types", o.nodes.len());
        assert!(o.edges.len() > 30, "{} edge types", o.edges.len());
    }

    /// N-22: every node type has a singular label and a plural collection, two fields.
    #[test]
    fn every_type_has_a_singular_label_and_a_collection() {
        let o = ontology();
        for d in o.node_type_documents() {
            let (label, coll) = (
                d["type"].as_str().unwrap(),
                d["collection"].as_str().unwrap(),
            );
            assert!(!label.is_empty() && !coll.is_empty(), "{d}");
            assert_eq!(d["_key"], label);
            // a singular label never ends in a plural `s`, except words that are their own
            // singular
            assert!(
                !label.ends_with('s') || ["philosophy"].contains(&label),
                "`{label}` does not read as a singular type name"
            );
        }
        for (label, coll) in [
            ("user", "users"),
            ("org", "orgs"),
            ("project", "projects"),
            ("remote_agent", "remote_agents"),
            ("work_item", "work_items"),
            ("audit_log", "audit_log"),
            ("requirement", "requirements"),
            ("context", "contexts"),
            ("code_version", "code_versions"),
            ("release", "releases"),
            ("hub", "hubs"),
            ("doc", "docs"),
        ] {
            assert_eq!(o.node(coll).map(|t| t.label.as_str()), Some(label));
        }
    }

    /// N-14, N-22: the six hub kinds, plural hub to singular member, 1:M.
    #[test]
    fn six_hub_kinds_pair_a_plural_hub_with_a_singular_member() {
        let o = ontology();
        let pairs: Vec<(String, String, String)> = o
            .hub_kinds()
            .into_iter()
            .map(|h| (h.hub, h.member_type, h.member_collection))
            .collect();
        let want = [
            ("orgs", "org", "orgs"),
            ("users", "user", "users"),
            ("remote_agents", "remote_agent", "remote_agents"),
            ("projects", "project", "projects"),
            ("work_queue", "work_item", "work_items"),
            ("audit_logs", "audit_log", "audit_log"),
        ];
        assert_eq!(pairs.len(), 6);
        for (h, m, c) in want {
            assert!(
                pairs.contains(&(h.to_string(), m.to_string(), c.to_string())),
                "{h} → {m}"
            );
            assert!(o.edge(HAS_MEMBER).unwrap().allows(HUBS, c));
        }
        let j = o.to_json();
        assert_eq!(j["hubs"].as_array().unwrap().len(), 6);
        for h in j["hubs"].as_array().unwrap() {
            assert_eq!(h["cardinality"], "1:M");
            assert_eq!(h["edge"], "has_member");
            assert_ne!(h["hub"], h["member_type"]);
        }
        // project-scoped types hang from the project (N-20)
        let ctx = o.node("contexts").unwrap().to_json();
        assert_eq!(ctx["member_of"]["type"], "project");
        assert_eq!(ctx["member_of"]["cardinality"], "1:M");
    }

    #[test]
    fn insert_rules() {
        let o = ontology();
        // unknown node type
        let e = o
            .prepare_insert("widgets", &mut obj(json!({"name": "x"})), &stamp())
            .unwrap_err();
        assert!(e.contains("not a node or edge type"), "{e}");
        // unknown property
        let e = o
            .prepare_insert(
                "orgs",
                &mut obj(json!({"name": "Acme", "nickname": "a"})),
                &stamp(),
            )
            .unwrap_err();
        assert!(e.contains("`nickname` is not a property of `org`"), "{e}");
        // wrong type
        let e = o
            .prepare_insert("orgs", &mut obj(json!({"name": 7})), &stamp())
            .unwrap_err();
        assert!(e.contains("must be text"), "{e}");
        // a `req` property left out
        let e = o
            .prepare_insert("orgs", &mut obj(json!({"color": "#aabbcc"})), &stamp())
            .unwrap_err();
        assert!(e.contains("needs `name` (req)"), "{e}");
        // `fill` is filled in and saved; `opt` and `inh` left out are absent; nulls are dropped
        let mut d = obj(json!({"name": "Acme Rockets", "color": null}));
        o.prepare_insert("orgs", &mut d, &stamp()).unwrap();
        assert_eq!(d["slug"], "acme-rockets");
        assert_eq!(d["archived"], false);
        assert!(!d.contains_key("color"));
        assert!(d.values().all(|v| !v.is_null()));
        // a given `fill` value is kept
        let mut d = obj(json!({"name": "Acme", "slug": "rockets"}));
        o.prepare_insert("orgs", &mut d, &stamp()).unwrap();
        assert_eq!(d["slug"], "rockets");
    }

    #[test]
    fn project_documents_are_stamped() {
        let o = ontology();
        let mut d = obj(json!({"_key": "p.c1", "project": "p", "title": "Billing"}));
        o.prepare_insert("contexts", &mut d, &stamp()).unwrap();
        assert_eq!(d["created_at"], "2026-12-10T00:00:00.000Z");
        assert_eq!(d["created_by"], "users/test");
        // an existing stamp is kept
        let mut d = obj(
            json!({"_key": "p.c1", "project": "p", "title": "Billing", "created_by": "agents/x"}),
        );
        o.prepare_insert("contexts", &mut d, &stamp()).unwrap();
        assert_eq!(d["created_by"], "agents/x");
        // a word that names no node is replaced by the writer of the request; `system` stays
        for word in ["seed", "human", "kodehub", ""] {
            let mut d = obj(
                json!({"_key": "p.c1", "project": "p", "title": "Billing", "created_by": word}),
            );
            o.prepare_insert("contexts", &mut d, &stamp()).unwrap();
            assert_eq!(d["created_by"], "users/test", "{word}");
        }
        let mut d = obj(
            json!({"_key": "p.c1", "project": "p", "title": "Billing", "created_by": "system"}),
        );
        o.prepare_insert("contexts", &mut d, &stamp()).unwrap();
        assert_eq!(d["created_by"], "system");
        // edges carry the same stamp
        let mut e = obj(
            json!({"_from": "contexts/p.a", "_to": "containers/p.b", "project": "p",
                               "created_by": "seed"}),
        );
        o.prepare_insert("contains", &mut e, &stamp()).unwrap();
        assert_eq!(e["created_by"], "users/test");
    }

    #[test]
    fn edges_connect_only_allowed_pairs() {
        let o = ontology();
        let ok = json!({"_from": "contexts/p.a", "_to": "containers/p.b", "project": "p"});
        o.prepare_insert("contains", &mut obj(ok), &stamp())
            .unwrap();
        let bad = json!({"_from": "code/p.a", "_to": "contexts/p.b", "project": "p"});
        let e = o
            .prepare_insert("contains", &mut obj(bad), &stamp())
            .unwrap_err();
        assert!(e.contains("cannot connect `code` to `contexts`"), "{e}");
        // has_version pairs are exact: a context has context versions, not code versions
        let e = o
            .prepare_insert(
                "has_version",
                &mut obj(json!({"_from": "contexts/p.a", "_to": "code_versions/p.b",
                               "project": "p", "state": "accepted"})),
                &stamp(),
            )
            .unwrap_err();
        assert!(e.contains("cannot connect"), "{e}");
    }

    #[test]
    fn patches_and_client_writes() {
        let o = ontology();
        o.check_patch("orgs", &obj(json!({"color": "red"})))
            .unwrap();
        // clearing an inherited property is how inheritance is restored
        o.check_patch("orgs", &obj(json!({"color": null}))).unwrap();
        assert!(o.check_patch("orgs", &obj(json!({"name": null}))).is_err());
        assert!(o
            .check_patch("orgs", &obj(json!({"colour": "red"})))
            .is_err());
        assert!(o.check_patch("orgs", &obj(json!({"color": 5}))).is_err());
        // `sys` properties are not writable by clients
        let e = o
            .check_client("hubs", &obj(json!({"member_count": 5})))
            .unwrap_err();
        assert!(e.contains("set by Kodehub"), "{e}");
        let e = o
            .check_client("releases", &obj(json!({"root_hash": "x"})))
            .unwrap_err();
        assert!(e.contains("set by Kodehub"), "{e}");
        o.check_client("contexts", &obj(json!({"color": "#123456"})))
            .unwrap();
    }

    #[test]
    fn hub_defaults_take_only_inherited_properties_of_the_member_kind() {
        let o = ontology();
        o.check_hub_defaults("users", &json!({"time_zone": "Europe/Berlin"}))
            .unwrap();
        // not an `inh` property
        let e = o
            .check_hub_defaults("users", &json!({"display_name": "x"}))
            .unwrap_err();
        assert!(e.contains("not inherited"), "{e}");
        // wrong type
        assert!(o
            .check_hub_defaults("users", &json!({"time_zone": 2}))
            .is_err());
        assert!(o
            .check_hub_defaults("remote_agents", &json!({"rate_limit": "fast"}))
            .is_err());
        // a property of another kind
        assert!(o
            .check_hub_defaults("users", &json!({"rate_limit": 10}))
            .is_err());
        assert!(o.check_hub_defaults("widgets", &json!({})).is_err());
        o.check_cluster_defaults(&json!({"time_zone": "UTC", "color": "#000000"}))
            .unwrap();
        assert!(o.check_cluster_defaults(&json!({"name": "x"})).is_err());
    }

    #[test]
    fn schemas_cover_exactly_the_stored_properties() {
        let o = ontology();
        let s = o.collection_schema("releases").unwrap();
        let props = s["rule"]["properties"].as_object().unwrap();
        for p in [
            "major",
            "minor",
            "patch",
            "label",
            "root_hash",
            "state",
            "project",
        ] {
            assert!(props.contains_key(p), "{p}");
        }
        assert_eq!(s["rule"]["additionalProperties"], false);
        let req: Vec<&str> = s["rule"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for p in [
            "major",
            "minor",
            "patch",
            "state",
            "project",
            "created_at",
            "created_by",
        ] {
            assert!(req.contains(&p), "{p} is required");
        }
        // system collections and the shared `meta` collection carry no schema
        assert!(o.collection_schema("settings").is_none());
        assert!(o.collection_schema("meta").is_none());
        // a property held as an edge is not in the schema
        let d = o.collection_schema("deployers").unwrap();
        assert!(d["rule"]["properties"].get("image").is_none());
    }

    #[test]
    fn colors() {
        assert!(valid_color("#fff") && valid_color("#A1b2C3") && valid_color("red"));
        assert!(!valid_color("#ffff") && !valid_color("Red 1") && !valid_color(""));
    }

    /// N-13: every node, edge and property build spec A10.2 lists exists in the ontology, under
    /// the same name or (D-083) under the stored name that carries it as `spec_name`.
    #[test]
    fn every_a10_2_node_edge_and_property_is_defined() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/Kodehub Build Spec - Tiers, Ontology, Releases and UI.md");
        let text = std::fs::read_to_string(&path).expect("the build spec");
        let a = text.find("### A10.2 Nodes and edges").expect("A10.2");
        let b = text[a..].find("### A10.4").expect("A10.4") + a;
        let o = ontology();
        let cell = |row: &str, n: usize| -> String {
            row.replace("\\|", "\u{1}")
                .split('|')
                .nth(n)
                .unwrap_or("")
                .replace('\u{1}', "|")
                .trim()
                .to_string()
        };
        let tick = |c: &str| c.trim_matches('`').to_string();
        let mut current: Vec<&NodeType> = vec![];
        let (mut in_edges, mut nodes, mut props, mut edges) = (false, 0, 0, 0);
        let mut differences: Vec<String> = vec![];
        let mut type_differences: Vec<String> = vec![];
        let mut endpoint_differences: Vec<String> = vec![];
        let mut endpoints = 0;
        // a type as a comparable word: the kind, and for an enumeration its values in order
        let spec_type = |c: &str| -> String {
            let c = c.trim();
            if let Some(v) = c.strip_prefix("enum ") {
                let mut vals: Vec<&str> = v.split('|').map(str::trim).collect();
                vals.sort();
                format!("enum {}", vals.join("|"))
            } else if c.starts_with("ref") {
                "ref".into()
            } else if c.starts_with("list") {
                "list".into()
            } else {
                c.to_string()
            }
        };
        let own_type = |t: &PropType| -> String {
            match t {
                PropType::Enum(v) => {
                    let mut vals: Vec<&str> = v.iter().map(String::as_str).collect();
                    vals.sort();
                    format!("enum {}", vals.join("|"))
                }
                other => other.name().to_string(),
            }
        };
        for line in text[a..b].lines() {
            if line.starts_with("#### Edges") {
                in_edges = true;
                continue;
            }
            if !in_edges && line.starts_with('`') {
                let head = line.split(" — ").next().unwrap_or("");
                current = head
                    .split('·')
                    .map(|n| {
                        let n = tick(n.trim());
                        let n = if n == "cluster" {
                            "meta".to_string()
                        } else {
                            n
                        };
                        nodes += 1;
                        o.node(&n)
                            .unwrap_or_else(|| panic!("A10.2 node `{n}` is not in the ontology"))
                    })
                    .collect();
                continue;
            }
            if !line.starts_with("| `") {
                continue;
            }
            let name = tick(&cell(line, 1));
            if in_edges {
                edges += 1;
                let e = o
                    .edge(&name)
                    .unwrap_or_else(|| panic!("A10.2 edge `{name}` is not in the ontology"));
                assert_eq!(e.cardinality, cell(line, 3), "cardinality of `{name}`");
                // every node kind A10.2 names at an end of the edge is at an end of one of
                // the pairs the ontology allows for it (prose such as "any project node" or
                // "hubs of the same kind" names no single kind and is not compared)
                for word in cell(line, 2).split(|c: char| !(c.is_ascii_lowercase() || c == '_')) {
                    let Some(coll) = endpoint_collection(o, word) else {
                        continue;
                    };
                    endpoints += 1;
                    // "context | container | component | code versions" names the version
                    // collections by the singular words
                    let versions = format!("{word}_versions");
                    let known = e.pairs.iter().any(|(f, t)| {
                        [f.as_str(), t.as_str()]
                            .iter()
                            .any(|x| *x == coll || *x == versions || *x == "*")
                    });
                    let d = format!("{name}: {word}");
                    if !known && !endpoint_differences.contains(&d) {
                        endpoint_differences.push(d);
                    }
                }
                let listed = cell(line, 4);
                if listed != "—" {
                    for p in listed.split(',') {
                        let p = p
                            .split([':', '('])
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_matches('`');
                        assert!(
                            e.props
                                .iter()
                                .any(|x| x.name == p || x.spec_name.as_deref() == Some(p)),
                            "A10.2 lists `{p}` on edge `{name}`"
                        );
                    }
                }
            } else {
                for t in &current {
                    props += 1;
                    let p = t
                        .props
                        .iter()
                        .find(|x| x.name == name || x.spec_name.as_deref() == Some(name.as_str()))
                        .unwrap_or_else(|| {
                            panic!(
                                "A10.2 lists `{name}` on `{}`: not in the ontology",
                                t.collection
                            )
                        });
                    // the type is the spec's too: the same kind of value, and for an
                    // enumeration the same values
                    let want = spec_type(&cell(line, 2));
                    let have = own_type(&p.ty);
                    if want != have {
                        type_differences.push(format!(
                            "{}.{}: {have} (A10.2: {want})",
                            t.collection, p.name
                        ));
                    }
                    // the rule is the spec's, except where D-083 records a deliberate difference
                    let rule = tick(&cell(line, 3));
                    if p.rule.as_str() != rule {
                        differences.push(format!(
                            "{}.{}: {} (A10.2: {rule})",
                            t.collection,
                            p.name,
                            p.rule.as_str()
                        ));
                    }
                }
            }
        }
        assert_eq!(
            endpoint_differences,
            ENDPOINT_DIFFERENCES
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            "the edge ends that differ from A10.2 are not the ones recorded (D-133):\n{}",
            endpoint_differences
                .iter()
                .map(|d| format!("        \"{d}\","))
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert!(endpoints >= 40, "{endpoints} edge ends were compared");
        let recorded_types: Vec<String> = TYPE_DIFFERENCES.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            type_differences, recorded_types,
            "the types and enumerations that differ from A10.2 are not the ones recorded (D-133):\n{}",
            type_differences
                .iter()
                .map(|d| format!("        \"{d}\","))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let recorded: Vec<String> = RULE_DIFFERENCES.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            differences, recorded,
            "the rules that differ from A10.2 are not the ones recorded (D-083)"
        );
        assert!(
            nodes >= 36 && props >= 160 && edges >= 30,
            "{nodes} {props} {edges}"
        );
    }

    /// `docs/ontology.md` carries the generated reference between two markers, and names every
    /// collection and edge (plan S2, criteria 10 and 11). Run with
    /// `KODEHUB_WRITE_ONTOLOGY_DOC=1` to rewrite the generated part after changing the
    /// definition.
    #[test]
    fn docs_ontology_md_matches_the_definition() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ontology.md");
        let text = std::fs::read_to_string(&path).expect("docs/ontology.md");
        let (begin, end) = (
            "<!-- ontology:generated:begin -->",
            "<!-- ontology:generated:end -->",
        );
        let o = ontology();
        let generated = o.to_markdown();
        let (b, e) = (
            text.find(begin).expect("begin marker"),
            text.find(end).expect("end marker"),
        );
        if std::env::var("KODEHUB_WRITE_ONTOLOGY_DOC").is_ok() {
            let new = format!("{}{begin}\n\n{generated}\n{}", &text[..b], &text[e..]);
            std::fs::write(&path, new).unwrap();
            return;
        }
        assert_eq!(
            text[b + begin.len()..e].trim(),
            generated.trim(),
            "docs/ontology.md is out of date: run \
             KODEHUB_WRITE_ONTOLOGY_DOC=1 cargo test -p kodehub-core docs_ontology_md"
        );
        // the hand-written part names every collection, every edge and every singular label
        let hand = format!("{}{}", &text[..b], &text[e..]);
        for t in &o.nodes {
            assert!(
                hand.contains(&format!("`{}`", t.collection)),
                "docs/ontology.md does not name collection `{}`",
                t.collection
            );
            assert!(
                text.contains(&format!("`{}`", t.label)),
                "docs/ontology.md does not name type `{}`",
                t.label
            );
        }
        for e in &o.edges {
            assert!(
                hand.contains(&format!("`{}`", e.name)),
                "docs/ontology.md does not name edge `{}`",
                e.name
            );
        }
        // … and names nothing in its tables that the definition lacks
        for line in hand.lines().filter(|l| l.starts_with("| `")) {
            let first = line
                .trim_start_matches("| ")
                .split('|')
                .next()
                .unwrap_or_default();
            for name in first.split('`').skip(1).step_by(2) {
                assert!(
                    o.knows(name)
                        || o.node_by_label(name).is_some()
                        || !is_table_of_types(&hand, line),
                    "docs/ontology.md lists `{name}`, which the ontology does not define"
                );
            }
        }
        // the six plural-hub → singular-member pairs, and the owner's drawing (N-22)
        for h in o.hub_kinds() {
            assert!(
                hand.contains(&format!("`{}` --1:M--> `{}`", h.hub, h.member_type)),
                "docs/ontology.md does not state `{}` --1:M--> `{}`",
                h.hub,
                h.member_type
            );
        }
        assert!(hand.contains("img/ontology-drawing-2026-11.png"));
    }

    /// True when `line` sits in a table under the "Node collections" or "Edge collections"
    /// heading (the mapping table from v0.1 names old collections on purpose).
    fn is_table_of_types(hand: &str, line: &str) -> bool {
        let at = hand.find(line).unwrap_or(0);
        let before = &hand[..at];
        let section = before
            .rfind("\n## ")
            .map(|i| &before[i + 4..])
            .unwrap_or("");
        section.starts_with("Node collections") || section.starts_with("Edge collections")
    }
}
