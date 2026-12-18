//! `hosted-ops`: the hosted service layer (build spec A6, A7, F-1, F-5).
//!
//! Beyond the core, a hosted customer chooses which parts of the work Kodehub also runs.
//! The menu is short and fixed (F-1): the modules Core (always), Testing, Build and release,
//! Agents (by role) and Everything, sold as four standard bundles. Anything else is refused.
//!
//! A module moves work, not rules (F-2). Switching one on changes a single layered setting
//! of the hub, `hub_runs`: which of the queue's work the installation's own worker and
//! agents take. Whatever it does not run stays in the same queue for the customer's own
//! workers and agents, through the same API. This program is itself a client of that API
//! with an administrator's token: it has no database or object-store address.
//!
//! It also reports what each module used (metering) and sets the budget cap (F-5): at the
//! cap the hub stops claiming new work for the project, and running agents finish.

use std::collections::BTreeSet;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

/// The whole menu of modules (F-1).
pub const MODULES: [(&str, &str); 5] = [
    (
        "core",
        "The persistent cluster and the orchestration agent. Always on.",
    ),
    (
        "testing",
        "The test agents and the ephemeral test containers.",
    ),
    ("build_release", "Compile, deploy and release management."),
    ("agents", "Any of Kodehub's agent roles the customer picks."),
    ("everything", "All of the above. The hands-off service."),
];

/// The roles of the Agents module (A6). A customer picks roles, not custom agents.
pub const AGENT_ROLES: [&str; 9] = [
    "planning",
    "architect",
    "coding",
    "test_author",
    "test_review",
    "design",
    "documentation",
    "review",
    "security",
];

/// The agent roles the Testing module brings: the test agents, security testing included.
pub const TESTING_ROLES: [&str; 3] = ["test_author", "test_review", "security"];

/// The standard bundles (A6): name, modules.
pub const BUNDLES: [(&str, &[&str]); 4] = [
    ("core", &["core"]),
    ("core_and_testing", &["core", "testing"]),
    (
        "core_testing_and_build",
        &["core", "testing", "build_release"],
    ),
    ("everything", &["everything"]),
];

/// What a customer has chosen. The core is always part of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    pub testing: bool,
    pub build_release: bool,
    /// Roles picked in the Agents module.
    pub agent_roles: BTreeSet<String>,
}

fn menu() -> String {
    format!(
        "modules: {}; agent roles: {}; bundles: {}",
        MODULES.map(|m| m.0).join(", "),
        AGENT_ROLES.join(", "),
        BUNDLES.map(|b| b.0).join(", ")
    )
}

impl Selection {
    pub fn everything() -> Self {
        Selection {
            testing: true,
            build_release: true,
            agent_roles: AGENT_ROLES.iter().map(|r| r.to_string()).collect(),
        }
    }

    /// Read a choice of modules: `core`, `testing`, `build_release`, `everything`, and
    /// `agents:<role>+<role>…`. Anything that is not on the menu is refused.
    pub fn parse(modules: &str) -> Result<Selection> {
        let mut s = Selection::default();
        let mut any = false;
        for m in modules.split(',').map(str::trim).filter(|m| !m.is_empty()) {
            any = true;
            match m.split_once(':') {
                None => match m {
                    "core" => {}
                    "testing" => s.testing = true,
                    "build_release" => s.build_release = true,
                    "everything" => s = Selection::everything(),
                    "agents" => bail!(
                        "the Agents module is chosen by role: agents:<role>+<role> (roles: {})",
                        AGENT_ROLES.join(", ")
                    ),
                    other => bail!("`{other}` is not a module ({})", menu()),
                },
                Some(("agents", roles)) => {
                    let roles: Vec<&str> = roles.split('+').map(str::trim).collect();
                    if roles.iter().all(|r| r.is_empty()) {
                        bail!(
                            "agents: names at least one role ({})",
                            AGENT_ROLES.join(", ")
                        );
                    }
                    for r in roles {
                        if !AGENT_ROLES.contains(&r) {
                            bail!(
                                "`{r}` is not an agent role: a customer picks roles, not custom agents ({})",
                                AGENT_ROLES.join(", ")
                            );
                        }
                        s.agent_roles.insert(r.to_string());
                    }
                }
                Some((other, _)) => bail!("`{other}` is not a module ({})", menu()),
            }
        }
        if !any {
            bail!("no module named ({})", menu());
        }
        Ok(s)
    }

    /// A standard bundle by name.
    pub fn bundle(name: &str) -> Result<Selection> {
        let (_, modules) = BUNDLES
            .iter()
            .find(|(n, _)| *n == name)
            .ok_or_else(|| anyhow!("`{name}` is not a bundle ({})", menu()))?;
        Selection::parse(&modules.join(","))
    }

    /// The standard bundle this choice is, if it is one. Anything else is the exception
    /// (F-1): allowed, and said out loud.
    pub fn standard_bundle(&self) -> Option<&'static str> {
        BUNDLES
            .iter()
            .find(|(n, _)| Selection::bundle(n).is_ok_and(|b| b == *self))
            .map(|(n, _)| *n)
    }

    /// The modules that are on, as the menu names them.
    pub fn modules(&self) -> Vec<String> {
        if *self == Selection::everything() {
            return vec!["core".into(), "everything".into()];
        }
        let mut out = vec!["core".to_string()];
        if self.testing {
            out.push("testing".into());
        }
        if self.build_release {
            out.push("build_release".into());
        }
        if !self.agent_roles.is_empty() {
            let roles: Vec<&str> = self.agent_roles.iter().map(String::as_str).collect();
            out.push(format!("agents:{}", roles.join("+")));
        }
        out
    }

    /// The hub setting that carries the choice (`hub_runs`): what the installation itself
    /// runs. The Testing module brings its test agents with it.
    pub fn hub_runs(&self) -> Value {
        let mut roles = self.agent_roles.clone();
        if self.testing {
            roles.extend(TESTING_ROLES.iter().map(|r| r.to_string()));
        }
        json!({
            "testing": self.testing,
            "build_release": self.build_release,
            "agent_roles": roles.into_iter().collect::<Vec<_>>(),
        })
    }

    /// The choice a `hub_runs` value stands for.
    pub fn from_hub_runs(v: &Value) -> Selection {
        let testing = v["testing"].as_bool().unwrap_or(true);
        let agent_roles = match v["agent_roles"].as_array() {
            None => AGENT_ROLES.iter().map(|r| r.to_string()).collect(),
            Some(a) => a
                .iter()
                .filter_map(|r| r.as_str())
                // the test agents come with Testing; they are not a separate pick
                .filter(|r| !(testing && TESTING_ROLES.contains(r)))
                .map(str::to_string)
                .collect(),
        };
        let mut s = Selection {
            testing,
            build_release: v["build_release"].as_bool().unwrap_or(true),
            agent_roles,
        };
        // every role picked next to Testing and Build is Everything
        if s.testing
            && s.build_release
            && s.agent_roles.len() + TESTING_ROLES.len() == AGENT_ROLES.len()
        {
            s = Selection::everything();
        }
        s
    }
}

/// The hub, through its gateway, with an administrator's token.
pub struct Hub {
    pub url: String,
    token: String,
    http: reqwest::Client,
}

impl Hub {
    pub fn new(url: &str, token: &str) -> Hub {
        Hub {
            url: url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http: reqwest::Client::new(),
        }
    }

    /// Sign in as the operator's account on the customer's core (`POST /api/auth/login`).
    pub async fn sign_in(url: &str, username: &str, password: &str) -> Result<Hub> {
        let url = url.trim_end_matches('/');
        let resp = reqwest::Client::new()
            .post(format!("{url}/api/auth/login"))
            .json(&json!({"username": username, "password": password}))
            .send()
            .await
            .context("sign in")?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        match v["token"].as_str() {
            Some(t) if status.is_success() => Ok(Hub::new(url, t)),
            _ => bail!("sign in as `{username}`: {status}"),
        }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        project: Option<&str>,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut r = self
            .http
            .request(method.clone(), format!("{}{path}", self.url))
            .bearer_auth(&self.token);
        if let Some(p) = project {
            r = r.header("x-kodehub-project", p);
        }
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r.send().await.with_context(|| format!("{method} {path}"))?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            bail!(
                "{method} {path}: {status}: {}",
                v["error"].as_str().unwrap_or("refused")
            );
        }
        Ok(v)
    }

    /// Switch modules for a scope (`app`, `org:<id>`, `user:<id>` or `project:<id>`).
    pub async fn apply(&self, scope: &str, s: &Selection) -> Result<Value> {
        self.call(
            reqwest::Method::PUT,
            &format!("/api/scopes/{scope}/settings/hub_runs"),
            None,
            Some(json!({"value": s.hub_runs()})),
        )
        .await
    }

    /// What is chosen at a scope (the stored value; none = inherited).
    pub async fn chosen(&self, scope: &str) -> Result<Option<Selection>> {
        let v = self
            .call(
                reqwest::Method::GET,
                &format!("/api/scopes/{scope}/settings"),
                None,
                None,
            )
            .await?;
        let stored = &v["stored"]["hub_runs"];
        Ok((!stored.is_null()).then(|| Selection::from_hub_runs(stored)))
    }

    /// The budget cap of a scope in USD (F-5); `None` removes it.
    pub async fn set_budget(&self, scope: &str, usd: Option<f64>) -> Result<()> {
        let path = format!("/api/scopes/{scope}/settings/budget_usd");
        match usd {
            Some(u) if u >= 0.0 => {
                self.call(reqwest::Method::PUT, &path, None, Some(json!({"value": u})))
                    .await?;
            }
            Some(_) => bail!("a budget is not negative"),
            None => {
                self.call(reqwest::Method::DELETE, &path, None, None)
                    .await?;
            }
        }
        Ok(())
    }

    /// The model the customer chose for a role in a project (F-3).
    pub async fn set_model(&self, project: &str, role: &str, model: &str) -> Result<()> {
        if !AGENT_ROLES.contains(&role) {
            bail!("`{role}` is not an agent role ({})", AGENT_ROLES.join(", "));
        }
        if model.trim().is_empty() {
            bail!("a model has a name");
        }
        self.call(
            reqwest::Method::PUT,
            &format!("/api/agent-types/{role}"),
            Some(project),
            Some(json!({"model": model.trim()})),
        )
        .await?;
        Ok(())
    }

    /// The compute level the customer chose for a role in a project (F-3): a named level
    /// (small, medium, large, xlarge), exact amounts (`{"cpu": "2", "memory": "4Gi"}`), or
    /// `None` to go back to the default. `role` may be `default`: every role with no level
    /// of its own. The other roles' levels are kept.
    pub async fn set_compute(
        &self,
        project: &str,
        role: &str,
        level: Option<Value>,
    ) -> Result<Value> {
        if role != "default" && !AGENT_ROLES.contains(&role) {
            bail!(
                "`{role}` is not an agent role ({}, or default)",
                AGENT_ROLES.join(", ")
            );
        }
        let scope = format!("project:{project}");
        let now = self
            .call(
                reqwest::Method::GET,
                &format!("/api/scopes/{scope}/settings"),
                None,
                None,
            )
            .await?;
        let mut all = now["stored"]["agent_compute"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        match level {
            Some(l) => {
                all.insert(role.to_string(), l);
            }
            None => {
                all.remove(role);
            }
        }
        let path = format!("/api/scopes/{scope}/settings/agent_compute");
        if all.is_empty() {
            self.call(reqwest::Method::DELETE, &path, None, None)
                .await?;
        } else {
            self.call(
                reqwest::Method::PUT,
                &path,
                None,
                Some(json!({"value": all})),
            )
            .await?;
        }
        Ok(Value::Object(all))
    }

    /// What a project used, by module, with its budget.
    pub async fn usage(&self, project: &str) -> Result<Value> {
        self.call(reqwest::Method::GET, "/api/usage", Some(project), None)
            .await
    }
}

/// One line per module of a metering report.
pub fn usage_lines(m: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (module, _) in MODULES.iter().filter(|(m, _)| *m != "everything") {
        let u = &m["by_module"][module];
        out.push(format!(
            "{module:<14} {:>8} model calls {:>12} tokens in {:>12} tokens out {:>6} runs {:>10.1} s compute {:>10.4} USD",
            u["calls"].as_u64().unwrap_or(0),
            u["input_tokens"].as_u64().unwrap_or(0),
            u["output_tokens"].as_u64().unwrap_or(0),
            u["runs"].as_u64().unwrap_or(0),
            u["compute_secs"].as_f64().unwrap_or(0.0),
            u["cost_usd"].as_f64().unwrap_or(0.0),
        ));
    }
    let budget = match m["budget_usd"].as_f64() {
        Some(b) => format!("{b:.2} USD"),
        None => "none".into(),
    };
    out.push(format!(
        "total {:.4} USD; budget {budget}{}",
        m["cost_usd"].as_f64().unwrap_or(0.0),
        if m["at_budget"] == true {
            " (reached: no new work is claimed; running work finishes)"
        } else {
            ""
        }
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_is_the_whole_menu() {
        assert_eq!(
            MODULES.map(|m| m.0),
            ["core", "testing", "build_release", "agents", "everything"]
        );
        assert_eq!(
            BUNDLES.map(|b| b.0),
            [
                "core",
                "core_and_testing",
                "core_testing_and_build",
                "everything"
            ]
        );
        for wrong in [
            "marketplace",
            "core,gpu",
            "agents:sysadmin",
            "agents:custom:policy",
            "agents",
            "agents:",
            "",
            "billing:x",
            "Testing",
        ] {
            let e = Selection::parse(wrong).expect_err(wrong).to_string();
            assert!(
                e.contains("not")
                    || e.contains("no module")
                    || e.contains("by role")
                    || e.contains("at least"),
                "{wrong}: {e}"
            );
        }
        assert!(Selection::bundle("enterprise").is_err());
    }

    #[test]
    fn modules_switch_what_the_installation_runs() {
        let core = Selection::parse("core").unwrap();
        assert_eq!(
            core.hub_runs(),
            json!({"testing": false, "build_release": false, "agent_roles": []})
        );
        let testing = Selection::parse("core,testing").unwrap();
        assert_eq!(
            testing.hub_runs(),
            json!({"testing": true, "build_release": false, "agent_roles": ["security", "test_author", "test_review"]}),
            "the test agents come with the test containers"
        );
        let build = Selection::parse("build_release").unwrap();
        assert_eq!(
            build.hub_runs(),
            json!({"testing": false, "build_release": true, "agent_roles": []})
        );
        let agents = Selection::parse("core, agents:coding+review").unwrap();
        assert_eq!(
            agents.hub_runs()["agent_roles"],
            json!(["coding", "review"])
        );
        assert_eq!(agents.modules(), ["core", "agents:coding+review"]);
        let all = Selection::parse("everything").unwrap();
        assert_eq!(all, Selection::everything());
        assert_eq!(
            all.hub_runs()["agent_roles"].as_array().unwrap().len(),
            AGENT_ROLES.len()
        );
        assert_eq!(all.modules(), ["core", "everything"]);
    }

    #[test]
    fn the_standard_bundles() {
        assert_eq!(Selection::bundle("core").unwrap(), Selection::default());
        assert_eq!(
            Selection::bundle("core_and_testing").unwrap(),
            Selection::parse("core,testing").unwrap()
        );
        assert_eq!(
            Selection::bundle("core_testing_and_build").unwrap(),
            Selection::parse("testing,build_release").unwrap()
        );
        assert_eq!(
            Selection::bundle("everything").unwrap(),
            Selection::everything()
        );
        for (name, _) in BUNDLES {
            let s = Selection::bundle(name).unwrap();
            assert_eq!(s.standard_bundle(), Some(name));
            // and back from the hub's setting
            assert_eq!(Selection::from_hub_runs(&s.hub_runs()), s, "{name}");
        }
        let odd = Selection::parse("core,agents:coding").unwrap();
        assert_eq!(
            odd.standard_bundle(),
            None,
            "outside the bundles: the exception"
        );
        assert_eq!(Selection::from_hub_runs(&odd.hub_runs()), odd);
        // a hub that was never switched runs everything (Local)
        assert_eq!(
            Selection::from_hub_runs(&Value::Null),
            Selection::everything()
        );
    }

    #[test]
    fn usage_is_reported_per_module() {
        let m = json!({"by_module": {"testing": {"runs": 3, "compute_secs": 12.5, "cost_usd": 0.0},
                                      "agents": {"calls": 4, "input_tokens": 1000, "output_tokens": 50, "cost_usd": 0.5}},
                       "cost_usd": 0.5, "budget_usd": 0.4, "at_budget": true});
        let lines = usage_lines(&m);
        assert_eq!(lines.len(), 5);
        assert!(
            lines[1].starts_with("testing") && lines[1].contains("3 runs"),
            "{}",
            lines[1]
        );
        assert!(
            lines[3].starts_with("agents") && lines[3].contains("4 model calls"),
            "{}",
            lines[3]
        );
        assert!(
            lines[4].contains("budget 0.40 USD (reached"),
            "{}",
            lines[4]
        );
    }
}
