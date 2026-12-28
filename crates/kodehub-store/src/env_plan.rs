//! Environments and groups of environments (D-190).
//!
//! The `environments` setting is a list. Each entry is an **environment** (a place a release is
//! deployed to) or a **group** (`group: true`): rules shared by what is in it. `in` names the
//! group an entry is in; groups nest. Names are the owner's: nothing here reads one.
//!
//! - `from`: promotion edges, `[{from, checks, requires_human_approval}]`. A release enters by
//!   promotion only when it runs in every `from`, and passes the edges' checks. An entry
//!   without one (and in no group that has one) is where releases start.
//! - A group's `sequence` (`listed`, `rotate`: longest ago first, `together`), `reach` (how many
//!   members each deployment goes to; none: all) and `required` (what must succeed: none for
//!   every member, a number of environments, or names).
//! - `scripts` (`before`, `deploy`, `after`) and `run_on` (`container`, `own_machine`): the
//!   nearest entry that sets one, from the environment outwards, decides.
//!
//! A list in which no entry has `from`, `in` or `group` is the older form: one chain.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const CHECKS: &[&str] = &["build", "tests", "smoke"];
pub const STEPS: &[&str] = &["before", "deploy", "after"];
pub const SEQUENCES: &[&str] = &["listed", "rotate", "together"];
pub const RUN_ON: &[&str] = &["container", "own_machine"];
const MAX_SCRIPT: usize = 64 * 1024;

/// A promotion edge into an entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Promotion {
    pub from: String,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub requires_human_approval: bool,
}

/// What must succeed for a group's deployment to be a success. None: every member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Required {
    Count(u64),
    Names(Vec<String>),
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One environment, or one group of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvDef {
    pub name: String,
    /// Its place in the list, groups before what is in them.
    #[serde(skip)]
    pub order: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub group: bool,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default)]
    pub from: Vec<Promotion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_releases: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub requires_human_approval: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<Required>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scripts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_on: Option<String>,
}

/// The key of an environment's node: its name when that can be a key, else made from it.
pub fn env_key(name: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.chars().all(ok) {
        return name.to_string();
    }
    let s: String = name
        .chars()
        .map(|c| if ok(c) { c.to_ascii_lowercase() } else { '-' })
        .collect();
    s.split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn name_ok(n: &str) -> bool {
    n.len() <= 40
        && n.trim() == n
        && n.starts_with(|c: char| c.is_ascii_alphanumeric())
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || " -_".contains(c))
}

/// The state of one environment of a group's deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Succeeded,
    Failed,
    /// Not finished: planned, running, or waiting for someone.
    Open,
}

#[derive(Debug, Clone, Default)]
pub struct EnvPlan {
    /// Groups before what is in them, in the owner's order.
    pub all: Vec<EnvDef>,
}

impl EnvPlan {
    /// Read and check the setting. The error is one a person can act on.
    pub fn parse(v: &Value) -> Result<EnvPlan, String> {
        let list = v
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("there must be at least one environment")?;
        let old = !list
            .iter()
            .any(|e| ["from", "in", "group"].iter().any(|k| e.get(k).is_some()));
        let mut defs: Vec<EnvDef> = Vec::new();
        for e in list {
            let d: EnvDef = serde_json::from_value(e.clone()).map_err(|x| {
                format!(
                    "environment `{}`: {x}",
                    e["name"].as_str().unwrap_or("(no name)")
                )
            })?;
            defs.push(d);
        }
        if old {
            // one chain: the first step builds, the others test; a sign-off runs them again
            for i in 1..defs.len() {
                let approval = defs[i].requires_human_approval;
                let check = match (i, approval) {
                    (_, true) => "smoke",
                    (1, _) => "build",
                    _ => "tests",
                };
                let from = defs[i - 1].name.clone();
                defs[i].from = vec![Promotion {
                    from,
                    checks: vec![check.into()],
                    requires_human_approval: false,
                }];
            }
        }
        let plan = EnvPlan { all: defs };
        plan.check()?;
        Ok(plan.sorted())
    }

    fn check(&self) -> Result<(), String> {
        let (mut keys, mut names) = (BTreeSet::new(), BTreeSet::new());
        for d in &self.all {
            let n = &d.name;
            if !name_ok(n) {
                return Err(format!(
                    "`{n}` cannot be a name: up to 40 letters, digits, spaces, - and _, starting with a letter or digit"
                ));
            }
            names.insert(n.clone());
            if !keys.insert(env_key(n).to_lowercase()) {
                return Err(format!("two environments are called `{n}`"));
            }
        }
        if !self.all.iter().any(|d| !d.group) {
            return Err("there must be at least one environment".into());
        }
        for d in &self.all {
            let n = &d.name;
            if let Some(p) = &d.parent {
                if !self.get(p).is_some_and(|g| g.group) {
                    return Err(format!("`{n}` is in `{p}`, which is not a group"));
                }
                if self.ancestors(n).is_none() {
                    return Err(format!("`{n}` is inside itself"));
                }
            }
            for e in &d.from {
                if !names.contains(&e.from) {
                    return Err(format!(
                        "`{n}` is promoted from `{}`, which does not exist",
                        e.from
                    ));
                }
                if self.get(&e.from).and_then(|f| f.parent.as_ref()) != d.parent.as_ref() {
                    return Err(format!(
                        "`{n}` and `{}` are not in the same group: a promotion goes between neighbours",
                        e.from
                    ));
                }
                if let Some(c) = e.checks.iter().find(|c| !CHECKS.contains(&c.as_str())) {
                    return Err(format!(
                        "`{c}` is not a check; the checks are {}",
                        CHECKS.join(", ")
                    ));
                }
            }
            if d.group {
                self.check_group(d)?;
            } else if d.sequence.is_some() || d.reach.is_some() || d.required.is_some() {
                return Err(format!("`{n}` is one environment: order, how many and what must succeed are rules of a group"));
            }
            if d.group && d.max_releases.is_some() {
                return Err(format!(
                    "`{n}` is a group: how many releases may run is a limit of one environment"
                ));
            }
            if d.max_releases == Some(0) {
                return Err(format!("`{n}`: at most 0 releases means none could run"));
            }
            for (k, s) in &d.scripts {
                if !STEPS.contains(&k.as_str()) {
                    return Err(format!(
                        "`{k}` is not a script; the scripts are {}",
                        STEPS.join(", ")
                    ));
                }
                if s.len() > MAX_SCRIPT {
                    return Err(format!("the `{k}` script of `{n}` is over 64 KB"));
                }
            }
            if d.run_on
                .as_ref()
                .is_some_and(|r| !RUN_ON.contains(&r.as_str()))
            {
                return Err(format!(
                    "scripts of `{n}` run on one of {}",
                    RUN_ON.join(", ")
                ));
            }
        }
        // a circle of promotions would never let a release in
        let mut done: BTreeSet<&str> = BTreeSet::new();
        while done.len() < self.all.len() {
            let next: Vec<&str> = self
                .all
                .iter()
                .filter(|d| !done.contains(d.name.as_str()))
                .filter(|d| d.from.iter().all(|e| done.contains(e.from.as_str())))
                .map(|d| d.name.as_str())
                .collect();
            if next.is_empty() {
                return Err(
                    "the promotions go round in a circle, so no release could enter".into(),
                );
            }
            done.extend(next);
        }
        Ok(())
    }

    fn check_group(&self, d: &EnvDef) -> Result<(), String> {
        let n = &d.name;
        if d.sequence
            .as_ref()
            .is_some_and(|s| !SEQUENCES.contains(&s.as_str()))
        {
            return Err(format!(
                "the order of `{n}` is one of {}",
                SEQUENCES.join(", ")
            ));
        }
        let members = self.members(n).len() as u64;
        if d.reach.is_some_and(|r| r == 0 || r > members.max(1)) {
            return Err(format!(
                "each deployment of `{n}` goes to between 1 and {members} of its members"
            ));
        }
        match &d.required {
            Some(Required::Count(0)) => {
                return Err(format!("at least 1 environment of `{n}` must succeed"))
            }
            Some(Required::Count(c)) if d.reach.is_none() && *c > self.leaves(n).len() as u64 => {
                return Err(format!(
                    "`{n}` holds {} environments, fewer than the {c} that must succeed",
                    self.leaves(n).len()
                ))
            }
            Some(Required::Names(l)) => {
                if d.reach.is_some() {
                    return Err(format!("`{n}` goes to some of its members each time, so what must succeed is a number, not names"));
                }
                if l.is_empty() {
                    return Err(format!("name at least one that must succeed in `{n}`"));
                }
                if let Some(x) = l
                    .iter()
                    .find(|x| !self.ancestors(x).is_some_and(|a| a.contains(n)))
                {
                    return Err(format!("`{x}` must succeed in `{n}`, but is not in it"));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn sorted(&self) -> EnvPlan {
        fn add(p: &EnvPlan, parent: Option<&str>, out: &mut Vec<EnvDef>) {
            for d in p.all.iter().filter(|d| d.parent.as_deref() == parent) {
                let mut d = d.clone();
                d.order = out.len();
                let (name, group) = (d.name.clone(), d.group);
                out.push(d);
                if group {
                    add(p, Some(&name), out);
                }
            }
        }
        let mut all = Vec::new();
        add(self, None, &mut all);
        EnvPlan { all }
    }

    pub fn get(&self, name: &str) -> Option<&EnvDef> {
        self.all.iter().find(|d| d.name == name)
    }

    /// What is directly in a group, in order.
    pub fn members(&self, group: &str) -> Vec<&EnvDef> {
        self.all
            .iter()
            .filter(|d| d.parent.as_deref() == Some(group))
            .collect()
    }

    /// The environments in a group, at any depth (an environment: itself).
    pub fn leaves(&self, name: &str) -> Vec<&EnvDef> {
        match self.get(name) {
            Some(d) if d.group => self
                .members(name)
                .into_iter()
                .flat_map(|m| self.leaves(&m.name))
                .collect(),
            Some(d) => vec![d],
            None => vec![],
        }
    }

    /// The groups an entry is in, nearest first; `None` when they form a circle.
    pub fn ancestors(&self, name: &str) -> Option<Vec<String>> {
        let mut out: Vec<String> = Vec::new();
        let mut cur = self.get(name)?.parent.clone();
        while let Some(p) = cur {
            if p == name || out.contains(&p) {
                return None;
            }
            cur = self.get(&p)?.parent.clone();
            out.push(p);
        }
        Some(out)
    }

    fn outwards(&self, name: &str) -> impl Iterator<Item = &EnvDef> {
        let mut names = vec![name.to_string()];
        names.extend(self.ancestors(name).unwrap_or_default());
        names.into_iter().filter_map(|n| self.get(&n))
    }

    /// Where releases start: nothing is promoted into it, or into a group it is in. A release
    /// stays open there, and is frozen when it goes anywhere else (hard rule 4).
    pub fn is_entry(&self, name: &str) -> bool {
        self.get(name).is_some() && self.outwards(name).all(|d| d.from.is_empty())
    }

    /// The first environment a release starts in.
    pub fn first(&self) -> Option<&EnvDef> {
        self.all.iter().find(|d| !d.group && self.is_entry(&d.name))
    }

    /// The promotion edges a deployment must pass. As a part of its group's deployment: its
    /// own. By itself (a hotfix, a rollback): its groups' too, which it would otherwise avoid.
    pub fn gates(&self, name: &str, part: bool) -> Vec<&Promotion> {
        self.outwards(name)
            .take(if part { 1 } else { usize::MAX })
            .flat_map(|d| d.from.iter())
            .collect()
    }

    pub fn needs_approval(&self, name: &str, part: bool) -> bool {
        self.outwards(name)
            .take(if part { 1 } else { usize::MAX })
            .any(|d| d.requires_human_approval)
            || self
                .gates(name, part)
                .iter()
                .any(|e| e.requires_human_approval)
    }

    /// The script of one step for an environment, and the entry that sets it.
    pub fn script(&self, name: &str, step: &str) -> Option<(&str, &str)> {
        self.outwards(name).find_map(|d| {
            d.scripts
                .get(step)
                .filter(|s| !s.trim().is_empty())
                .map(|s| (s.as_str(), d.name.as_str()))
        })
    }

    pub fn run_on(&self, name: &str) -> &str {
        self.outwards(name)
            .find_map(|d| d.run_on.as_deref())
            .unwrap_or("container")
    }

    /// The members a group's deployment goes to, in order. `last`: when each environment was
    /// last deployed to (none: never), which is what `rotate` orders by.
    pub fn sequence_of(&self, group: &str, last: &BTreeMap<String, String>) -> Vec<String> {
        let Some(g) = self.get(group) else {
            return vec![];
        };
        let mut members = self.members(group);
        if g.sequence.as_deref() == Some("rotate") {
            // stable: those never deployed to, or at the same time, keep the listed order
            members.sort_by_key(|m| {
                self.leaves(&m.name)
                    .iter()
                    .filter_map(|l| last.get(&l.name))
                    .max()
            });
        }
        members
            .iter()
            .take(g.reach.map_or(usize::MAX, |r| r as usize))
            .map(|m| m.name.clone())
            .collect()
    }

    /// Whether a group's deployment has what it requires: yes, no longer possible, or not yet.
    /// `planned`: the members this deployment goes to; `state`: of anything under the group.
    pub fn verdict(&self, group: &str, planned: &[String], state: &BTreeMap<String, Part>) -> Part {
        let of = |n: &String| state.get(n).copied().unwrap_or(Part::Open);
        let every = |names: &[String]| {
            if names.iter().any(|n| of(n) == Part::Failed) {
                Part::Failed
            } else if names.iter().all(|n| of(n) == Part::Succeeded) {
                Part::Succeeded
            } else {
                Part::Open
            }
        };
        match self.get(group).and_then(|g| g.required.as_ref()) {
            None => every(planned),
            Some(Required::Names(l)) => every(l),
            Some(Required::Count(n)) => {
                let (mut ok, mut open) = (0, 0);
                for m in planned {
                    for l in self.leaves(m) {
                        match of(&l.name) {
                            Part::Succeeded => ok += 1,
                            // its group has ended without it: it will not come any more
                            Part::Open if of(m) == Part::Open => open += 1,
                            _ => {}
                        }
                    }
                }
                if ok >= *n {
                    Part::Succeeded
                } else if ok + open < *n {
                    Part::Failed
                } else {
                    Part::Open
                }
            }
        }
    }

    /// The setting, in the current form.
    pub fn to_setting(&self) -> Value {
        json!(self.all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(v: Value) -> EnvPlan {
        EnvPlan::parse(&v).unwrap()
    }
    fn prod(extra: Value) -> Value {
        let mut g = json!({"name": "Live", "group": true, "from": [{"from": "Trial", "checks": ["tests"]}]});
        for (k, v) in extra.as_object().unwrap() {
            g[k] = v.clone();
        }
        json!([{"name": "Trial", "from": []}, g,
               {"name": "P1", "group": true, "in": "Live"}, {"name": "P2", "group": true, "in": "Live"},
               {"name": "a", "in": "P1"}, {"name": "b", "in": "P1"}, {"name": "c", "in": "P2"}])
    }
    fn st(l: &[(&str, Part)]) -> BTreeMap<String, Part> {
        l.iter().map(|(n, p)| (n.to_string(), *p)).collect()
    }

    #[test]
    fn one_environment_of_any_name_is_enough() {
        let p = plan(json!([{"name": "My Laptop Directory"}]));
        assert!(p.is_entry("My Laptop Directory"));
        assert!(p.gates("My Laptop Directory", false).is_empty());
        assert_eq!(env_key("My Laptop Directory"), "my-laptop-directory");
        assert_eq!(env_key("dev"), "dev");
    }

    #[test]
    fn an_older_list_is_one_chain_whatever_its_names() {
        let p = plan(
            json!([{"name": "x"}, {"name": "y"}, {"name": "z", "requires_human_approval": true}]),
        );
        assert_eq!(p.gates("y", false)[0].checks, vec!["build"]);
        assert_eq!(p.gates("z", false)[0].from, "y");
        assert!(p.needs_approval("z", false) && !p.needs_approval("y", false));
        assert_eq!(
            EnvPlan::parse(&p.to_setting()).unwrap().all,
            p.all,
            "it can be saved as it was read"
        );
    }

    #[test]
    fn groups_nest_and_share_rules_with_what_is_in_them() {
        let p = plan(prod(
            json!({"scripts": {"deploy": "shared"}, "run_on": "own_machine", "requires_human_approval": true}),
        ));
        assert_eq!(
            p.all.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["Trial", "Live", "P1", "a", "b", "P2", "c"]
        );
        assert_eq!(p.script("a", "deploy"), Some(("shared", "Live")));
        assert_eq!(p.run_on("c"), "own_machine");
        assert!(!p.is_entry("a"));
        // on its own it still passes the group's gate and sign-off; as a part, the group did
        assert_eq!(p.gates("a", false).len(), 1);
        assert!(p.gates("a", true).is_empty());
        assert!(p.needs_approval("a", false) && !p.needs_approval("a", true));
    }

    #[test]
    fn rotation_flips_and_reach_leaves_the_other_alone() {
        let p = plan(
            json!([{"name": "g", "group": true, "sequence": "rotate", "reach": 1, "required": 1},
                            {"name": "blue", "in": "g"}, {"name": "green", "in": "g"}]),
        );
        let mut last = BTreeMap::new();
        assert_eq!(p.sequence_of("g", &last), ["blue"]);
        last.insert("blue".to_string(), "2026-01-01T00:00:00Z".to_string());
        assert_eq!(p.sequence_of("g", &last), ["green"]);
        last.insert("green".to_string(), "2026-01-02T00:00:00Z".to_string());
        assert_eq!(p.sequence_of("g", &last), ["blue"]);
    }

    #[test]
    fn what_must_succeed_decides() {
        use Part::*;
        let both = vec!["P1".to_string(), "P2".to_string()];
        let p = plan(prod(json!({})));
        assert_eq!(p.verdict("Live", &both, &st(&[("P1", Succeeded)])), Open);
        assert_eq!(p.verdict("Live", &both, &st(&[("P1", Failed)])), Failed);
        let p = plan(prod(json!({"required": 2})));
        assert_eq!(
            p.verdict(
                "Live",
                &both,
                &st(&[("a", Succeeded), ("b", Failed), ("P1", Failed)])
            ),
            Open
        );
        assert_eq!(
            p.verdict(
                "Live",
                &both,
                &st(&[
                    ("a", Succeeded),
                    ("b", Failed),
                    ("P1", Failed),
                    ("c", Succeeded)
                ])
            ),
            Succeeded
        );
        // P1 stopped at its first failure: b will not come
        assert_eq!(
            p.verdict("Live", &both, &st(&[("a", Failed), ("P1", Failed)])),
            Failed
        );
        let p = plan(prod(json!({"required": ["c"]})));
        assert_eq!(
            p.verdict("Live", &both, &st(&[("P1", Failed), ("c", Succeeded)])),
            Succeeded
        );
    }

    #[test]
    fn a_list_that_cannot_work_is_refused_in_words() {
        for (v, why) in [
            (json!([]), "at least one"),
            (json!([{"name": "g", "group": true}]), "at least one"),
            (json!([{"name": "a/b"}]), "cannot be a name"),
            (
                json!([{"name": "a b"}, {"name": "a-b"}]),
                "two environments",
            ),
            (
                json!([{"name": "a", "in": "b"}, {"name": "b"}]),
                "not a group",
            ),
            (
                json!([{"name": "a", "from": [{"from": "b"}]}, {"name": "b", "from": [{"from": "a"}]}]),
                "circle",
            ),
            (
                json!([{"name": "g", "group": true, "in": "h"}, {"name": "h", "group": true, "in": "g"}, {"name": "a"}]),
                "inside itself",
            ),
            (
                json!([{"name": "a", "from": [{"from": "a2", "checks": ["luck"]}]}, {"name": "a2"}]),
                "not a check",
            ),
            (prod(json!({"required": 9})), "fewer than"),
            (prod(json!({"required": ["Trial"]})), "not in it"),
            (prod(json!({"max_releases": 1})), "one environment"),
            (json!([{"name": "a", "colour": 1}]), "unknown field"),
        ] {
            let e = EnvPlan::parse(&v).unwrap_err();
            assert!(e.contains(why), "{v}: {e}");
        }
    }
}
