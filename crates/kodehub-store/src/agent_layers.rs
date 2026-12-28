//! What an agent type inherits (D-188): its start-up prompt, model, backend and login come from
//! Kodehub, then this hub, then the project's owner (a person or an organization), then the
//! project. The model, backend and login are replaced by the most specific layer that sets
//! them. The prompt is built up: each layer keeps what it was given, wraps it, makes exact
//! substitutions in it, or replaces it.

use serde_json::{json, Map, Value};

use crate::agents::BUILTIN;
use crate::identity::Principal;
use crate::settings::parse_scope;
use crate::{Result, Store, StoreError};

/// Longest text one layer may add.
const MAX_TEXT: usize = 60_000;
const MAX_EDITS: usize = 50;
/// What an agent type runs on: the properties a more specific layer overrides.
pub const RUNS_ON: &[&str] = &["model", "backend", "credential"];

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

/// Is `e` a change of a prompt one layer can make?
/// `{mode: "wrap", prefix, suffix}`, `{mode: "adjust", edits: [{find, replace}]}` or
/// `{mode: "replace", text}`. No entry: the prompt is used as it comes.
pub fn check_prompt(e: &Value) -> std::result::Result<(), String> {
    let long = |t: &str| t.len() > MAX_TEXT;
    match text(e, "mode") {
        "wrap" => {
            let (p, s) = (text(e, "prefix"), text(e, "suffix"));
            if p.trim().is_empty() && s.trim().is_empty() {
                return Err("write something before or after the default".into());
            }
            if long(p) || long(s) {
                return Err("the text is too long".into());
            }
            Ok(())
        }
        "adjust" => {
            let edits = e["edits"].as_array().filter(|a| !a.is_empty());
            let Some(edits) = edits else {
                return Err("name at least one text to find".into());
            };
            if edits.len() > MAX_EDITS {
                return Err(format!("at most {MAX_EDITS} substitutions"));
            }
            for x in edits {
                if text(x, "find").is_empty() || !x["replace"].is_string() {
                    return Err("each substitution has a text to find and a replacement".into());
                }
                if long(text(x, "find")) || long(text(x, "replace")) {
                    return Err("the text is too long".into());
                }
            }
            Ok(())
        }
        "replace" => match text(e, "text") {
            t if t.trim().is_empty() => Err("the new prompt is empty".into()),
            t if long(t) => Err("the text is too long".into()),
            _ => Ok(()),
        },
        _ => Err("mode must be wrap, adjust or replace".into()),
    }
}

/// One layer's change applied to the prompt it was given: the new prompt, and how often each
/// text to find was found (`adjust` only). A text that is not found changes nothing.
pub fn apply_prompt(below: &str, e: &Value) -> (String, Vec<usize>) {
    match text(e, "mode") {
        "wrap" => {
            let parts = [text(e, "prefix"), below, text(e, "suffix")];
            let kept: Vec<&str> = parts
                .into_iter()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .collect();
            (kept.join("\n\n"), vec![])
        }
        "adjust" => {
            let mut out = below.to_string();
            let mut found = Vec::new();
            for x in e["edits"].as_array().into_iter().flatten() {
                let find = text(x, "find");
                let n = if find.is_empty() {
                    0
                } else {
                    out.matches(find).count()
                };
                if n > 0 {
                    out = out.replace(find, text(x, "replace"));
                }
                found.push(n);
            }
            (out, found)
        }
        "replace" => (text(e, "text").to_string(), vec![]),
        _ => (below.to_string(), vec![]),
    }
}

/// A prompt after every layer, most general first, with what each layer did.
pub fn compose_prompt(base: &str, layers: &[(String, Value)]) -> (String, Vec<Value>) {
    let mut now = base.to_string();
    let mut said = Vec::new();
    for (scope, e) in layers {
        let (next, found) = apply_prompt(&now, e);
        let missed: Vec<&str> = e["edits"]
            .as_array()
            .into_iter()
            .flatten()
            .zip(&found)
            .filter(|(_, n)| **n == 0)
            .map(|(x, _)| text(x, "find"))
            .collect();
        said.push(
            json!({"scope": scope, "mode": text(e, "mode"), "found": found, "missed": missed}),
        );
        now = next;
    }
    (now, said)
}

pub(crate) fn check_agent_prompts(v: &Value) -> std::result::Result<(), String> {
    let m = v.as_object().ok_or("must map agent types to a change")?;
    for (t, e) in m {
        known(t)?;
        check_prompt(e).map_err(|x| format!("{t}: {x}"))?;
    }
    Ok(())
}

pub(crate) fn check_agent_defaults(v: &Value) -> std::result::Result<(), String> {
    let m = v
        .as_object()
        .ok_or("must map agent types to {model, backend, credential}")?;
    for (t, e) in m {
        known(t)?;
        let e = e.as_object().ok_or(format!("{t}: must be an object"))?;
        for (k, x) in e {
            if !RUNS_ON.contains(&k.as_str()) {
                return Err(format!("{t}: unknown property `{k}`"));
            }
            let ok = x.as_str().is_some_and(|s| {
                !s.trim().is_empty()
                    && (k != "backend" || matches!(s, "claude_code" | "api" | "recorded"))
            });
            if !ok {
                return Err(format!("{t}: `{k}` has no such value"));
            }
        }
    }
    Ok(())
}

fn known(t: &str) -> std::result::Result<(), String> {
    if BUILTIN.iter().any(|b| b.name == t) {
        Ok(())
    } else {
        Err(format!("`{t}` is not a built-in agent type"))
    }
}

/// What the layers say, most general first: (scope, `agent_prompts`, `agent_defaults`).
pub struct AgentLayers {
    rows: Vec<(String, Value, Value)>,
}

impl AgentLayers {
    /// The changes of one agent type's prompt. `doc`: the type as its project has it. Text a
    /// project added before D-188 is a `wrap`: it goes after what the project inherits.
    pub fn prompt(&self, doc: &Value) -> Vec<(String, Value)> {
        // a custom type is its project's alone: nothing above says anything about it
        if doc["builtin"] != true {
            return vec![];
        }
        let name = text(doc, "name");
        let old = text(doc, "prompt").trim();
        self.rows
            .iter()
            .filter_map(|(s, prompts, _)| {
                if prompts[name].is_object() {
                    return Some((s.clone(), prompts[name].clone()));
                }
                (s.starts_with("project:") && !old.is_empty()).then(|| {
                    let suffix = format!("## Project instructions\n{old}");
                    (
                        s.clone(),
                        json!({"mode": "wrap", "prefix": "", "suffix": suffix}),
                    )
                })
            })
            .collect()
    }

    /// What an agent type runs on: `{model|backend|credential: {value, source}}`, for each
    /// that some layer sets for this type; the most specific wins.
    pub fn runs_on(&self, doc: &Value) -> Value {
        let mut out = Map::new();
        for (s, _, defaults) in &self.rows {
            for k in RUNS_ON {
                let mine = text(doc, k).trim();
                let v = if s.starts_with("project:") && !mine.is_empty() {
                    mine
                } else {
                    text(&defaults[text(doc, "name")], k).trim()
                };
                if !v.is_empty() {
                    out.insert((*k).into(), json!({"value": v, "source": s}));
                }
            }
        }
        Value::Object(out)
    }
}

impl Store {
    /// The scopes a value at `scope` is built from, most general first, `scope` last.
    async fn layers_to(&self, scope: &str) -> Result<Vec<String>> {
        Ok(match parse_scope(scope)? {
            ("project", p) => self.project_scope_chain(p).await?,
            ("app", _) => vec!["app".into()],
            _ => vec!["app".into(), scope.to_string()],
        })
    }

    /// What every layer from this hub down to `scope` says about agent types, read once.
    pub async fn agent_layers(&self, scope: &str) -> Result<AgentLayers> {
        let mut rows = Vec::new();
        for s in self.layers_to(scope).await? {
            let mut set = self.scope_settings(&s).await?;
            let mut take = |k: &str| set.remove(k).unwrap_or(Value::Null);
            rows.push((s, take("agent_prompts"), take("agent_defaults")));
        }
        Ok(AgentLayers { rows })
    }

    /// Change what `scope` itself says about an agent type: `prompt` (a change, or null to
    /// use what it inherits) and `model`, `backend`, `credential` (null or empty: inherit).
    pub async fn set_agent_layer(
        &self,
        by: &Principal,
        scope: &str,
        agent: &str,
        patch: &Value,
    ) -> Result<()> {
        if !self.can_manage_scope(by, scope).await? {
            return Err(StoreError::Invalid(format!(
                "you may not change agents at {scope}"
            )));
        }
        known(agent).map_err(StoreError::Invalid)?;
        let project = scope.strip_prefix("project:");
        if let Some(e) = patch.get("prompt") {
            if !e.is_null() {
                check_prompt(e).map_err(StoreError::Invalid)?;
            }
            self.set_agent_entry(by, scope, "agent_prompts", agent, e.clone())
                .await?;
            // the text from before D-188 is now part of the change just saved, or gone
            if let Some(p) = project {
                self.for_project(p)
                    .put_agent(agent, &json!({"prompt": null}), &by.id())
                    .await?;
            }
        }
        let runs: Map<String, Value> = RUNS_ON
            .iter()
            .filter_map(|k| Some((k.to_string(), patch.get(*k)?.clone())))
            .collect();
        if runs.is_empty() {
            return Ok(());
        }
        if let Some(p) = project {
            self.for_project(p)
                .put_agent(agent, &Value::Object(runs), &by.id())
                .await?;
            return Ok(());
        }
        let mut own = self
            .scope_settings(scope)
            .await?
            .remove("agent_defaults")
            .map(|m| m[agent].clone())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        for (k, v) in runs {
            match v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                Some(s) => own[&k] = json!(s),
                None => {
                    own.as_object_mut().map(|m| m.remove(&k));
                }
            }
        }
        let own = if own == json!({}) { Value::Null } else { own };
        self.set_agent_entry(by, scope, "agent_defaults", agent, own)
            .await
    }

    /// One agent type's entry of a setting that maps agent types; the others are kept.
    async fn set_agent_entry(
        &self,
        by: &Principal,
        scope: &str,
        key: &str,
        agent: &str,
        entry: Value,
    ) -> Result<()> {
        let mut all = self
            .scope_settings(scope)
            .await?
            .remove(key)
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        if entry.is_null() {
            all.remove(agent);
        } else {
            all.insert(agent.into(), entry);
        }
        let v = (!all.is_empty()).then_some(Value::Object(all));
        self.set_setting(by, scope, key, v).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_build_a_prompt_up() {
        let layer = |s: &str, e: Value| (s.to_string(), e);
        let (t, said) = compose_prompt(
            "Role: coder. Use tabs.",
            &[
                layer(
                    "app",
                    json!({"mode": "wrap", "prefix": "Be kind.", "suffix": ""}),
                ),
                layer(
                    "org:acme",
                    json!({"mode": "adjust", "edits": [
                        {"find": "tabs", "replace": "spaces"}, {"find": "gone", "replace": "x"}]}),
                ),
                layer("project:p", json!({"mode": "wrap", "suffix": "No unwrap."})),
            ],
        );
        assert_eq!(t, "Be kind.\n\nRole: coder. Use spaces.\n\nNo unwrap.");
        assert_eq!(said[1]["found"], json!([1, 0]));
        assert_eq!(said[1]["missed"], json!(["gone"]));
        // a replacement starts over; what comes after it still applies
        let (t, _) = compose_prompt(
            "old",
            &[
                layer("org:acme", json!({"mode": "replace", "text": "new"})),
                layer("project:p", json!({"mode": "wrap", "suffix": "more"})),
            ],
        );
        assert_eq!(t, "new\n\nmore");
        assert_eq!(compose_prompt("as it is", &[]).0, "as it is");
    }

    #[test]
    fn a_change_that_does_nothing_is_refused() {
        for bad in [
            json!({"mode": "wrap", "prefix": " "}),
            json!({"mode": "adjust", "edits": []}),
            json!({"mode": "adjust", "edits": [{"find": "", "replace": "x"}]}),
            json!({"mode": "replace", "text": ""}),
            json!({"mode": "other"}),
        ] {
            assert!(check_prompt(&bad).is_err(), "{bad}");
        }
        assert!(check_agent_prompts(&json!({"nobody": {"mode": "replace", "text": "x"}})).is_err());
        assert!(check_agent_defaults(&json!({"coding": {"backend": "gpt"}})).is_err());
        assert!(check_agent_defaults(&json!({"coding": {"model": "m"}})).is_ok());
    }
}
