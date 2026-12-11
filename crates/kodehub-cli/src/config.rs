//! The CLI's configuration (build spec C-22, C-25): the hub address, the credential and the
//! project. It is the same in every offering; moving between Local and Hosted changes the
//! address here and nothing else.
//!
//! The file is `$KODEHUB_HOME/cli.toml`, readable by its owner only (mode 0600), because it
//! holds a credential.
//!
//! On startup the CLI checks whether it runs inside a Kubernetes cluster (the service-account
//! files are there). If so it uses the gateway's address inside the cluster and the cluster's
//! own service identity, so its traffic never leaves the cluster. Otherwise it uses the
//! address and token of its configuration. A flag or an environment variable overrides both.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where Kubernetes puts a pod's service-account files.
pub const SERVICE_ACCOUNT_DIR: &str = "var/run/secrets/kubernetes.io/serviceaccount";
/// The gateway's service inside the cluster (deploy/k8s/core/50-core-gateway.yaml).
pub const GATEWAY_SERVICE: &str = "core-gateway";
pub const GATEWAY_PORT: u16 = 7878;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliConfig {
    /// The hub's address (its gateway), such as `http://127.0.0.1:17878`.
    pub hub: Option<String>,
    /// The credential: a personal access token.
    pub token: Option<String>,
    /// The project to work in.
    pub project: Option<String>,
    /// Pinned versions of public agent profiles (profile name to exact version).
    pub pins: BTreeMap<String, String>,
}

impl CliConfig {
    pub fn path() -> PathBuf {
        kodehub_core::config::kodehub_home().join("cli.toml")
    }

    pub fn load() -> CliConfig {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> CliConfig {
        match std::fs::read_to_string(path) {
            Err(_) => CliConfig::default(),
            Ok(t) => toml::from_str(&t).unwrap_or_else(|e| {
                eprintln!("warning: {} is invalid ({e}); ignoring it", path.display());
                CliConfig::default()
            }),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::path())
    }

    /// Write the file so that only its owner can read it, from the first byte on.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = toml::to_string_pretty(self).expect("config serialises");
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(path)?;
        #[cfg(unix)]
        {
            // a file that already existed keeps its old mode: tighten it
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(text.as_bytes())
    }

    /// What `kodehub config show` prints: everything but the credential itself.
    pub fn shown(&self) -> serde_json::Value {
        serde_json::json!({
            "hub": self.hub,
            "token": self.token.as_ref().map(|t| mask(t)),
            "project": self.project,
            "pins": self.pins,
            "file": Self::path().display().to_string(),
        })
    }
}

/// A credential as it may be shown: its kind and length, never its value.
pub fn mask(token: &str) -> String {
    let prefix: String = token.chars().take(4).collect();
    if token.starts_with("kh") && token.len() > 8 {
        format!("{prefix}… ({} characters)", token.len())
    } else {
        format!("set ({} characters)", token.len())
    }
}

/// A CLI inside a cluster: where the gateway is and the pod's service identity.
#[derive(Debug, Clone, PartialEq)]
pub struct InCluster {
    pub url: String,
    pub token: String,
    pub namespace: String,
}

/// Detect the cluster from the service-account files under `root` (`/` in real use) and the
/// `KUBERNETES_SERVICE_HOST` variable Kubernetes sets in every pod. `gateway_url` overrides
/// the address (`KODEHUB_GATEWAY_INTERNAL_URL`), for a gateway in another namespace.
pub fn in_cluster_at(
    root: &Path,
    kubernetes_host: Option<&str>,
    gateway_url: Option<&str>,
) -> Option<InCluster> {
    kubernetes_host.filter(|h| !h.is_empty())?;
    let dir = root.join(SERVICE_ACCOUNT_DIR);
    let token = std::fs::read_to_string(dir.join("token")).ok()?;
    let token = token.trim().to_string();
    if token.is_empty() {
        return None;
    }
    let namespace = std::fs::read_to_string(dir.join("namespace"))
        .map(|n| n.trim().to_string())
        .ok()
        .filter(|n| !n.is_empty())?;
    let url = match gateway_url.filter(|u| !u.is_empty()) {
        Some(u) => u.trim_end_matches('/').to_string(),
        None => format!("http://{GATEWAY_SERVICE}.{namespace}.svc.cluster.local:{GATEWAY_PORT}"),
    };
    Some(InCluster {
        url,
        token,
        namespace,
    })
}

pub fn in_cluster() -> Option<InCluster> {
    in_cluster_at(
        Path::new("/"),
        std::env::var("KUBERNETES_SERVICE_HOST").ok().as_deref(),
        std::env::var("KODEHUB_GATEWAY_INTERNAL_URL")
            .ok()
            .as_deref(),
    )
}

/// What the CLI will use, and where each part came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub url: String,
    pub token: Option<String>,
    pub project: Option<String>,
    /// `flag`, `environment`, `cluster`, `configuration` or `default`.
    pub url_from: &'static str,
    pub token_from: &'static str,
}

/// The inputs of `resolve`, so the rule can be tested without touching the process.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub flag_url: Option<String>,
    pub env_url: Option<String>,
    pub env_token: Option<String>,
    pub env_project: Option<String>,
    pub cluster: Option<InCluster>,
    pub config: CliConfig,
    pub default_url: String,
}

fn some(s: Option<String>) -> Option<String> {
    s.filter(|x| !x.is_empty())
}

/// Address: flag, then environment, then the cluster, then the configuration, then the
/// default. Credential: environment, then the cluster's service identity, then the
/// configuration. A credential from the configuration is sent only to the address it was
/// saved for, never to an address taken from somewhere else by the cluster rule.
pub fn resolve_from(s: Sources) -> Resolved {
    let (url, url_from) = if let Some(u) = some(s.flag_url) {
        (u, "flag")
    } else if let Some(u) = some(s.env_url) {
        (u, "environment")
    } else if let Some(c) = &s.cluster {
        (c.url.clone(), "cluster")
    } else if let Some(u) = some(s.config.hub.clone()) {
        (u, "configuration")
    } else {
        (s.default_url, "default")
    };
    let (token, token_from) = if let Some(t) = some(s.env_token) {
        (Some(t), "environment")
    } else if let (Some(c), "cluster") = (&s.cluster, url_from) {
        (Some(c.token.clone()), "cluster")
    } else if let Some(t) = some(s.config.token.clone()) {
        (Some(t), "configuration")
    } else {
        (None, "default")
    };
    Resolved {
        url: url.trim_end_matches('/').to_string(),
        token,
        project: some(s.env_project).or(some(s.config.project)),
        url_from,
        token_from,
    }
}

pub fn resolve(flag_url: Option<String>) -> Resolved {
    resolve_from(Sources {
        flag_url,
        env_url: std::env::var("KODEHUB_SERVER_URL").ok(),
        env_token: std::env::var("KODEHUB_TOKEN").ok(),
        env_project: std::env::var("KODEHUB_PROJECT").ok(),
        cluster: in_cluster(),
        config: CliConfig::load(),
        default_url: kodehub_core::config::Config::load().server.url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cluster_root(token: &str, namespace: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let sa = d.path().join(SERVICE_ACCOUNT_DIR);
        std::fs::create_dir_all(&sa).unwrap();
        std::fs::write(sa.join("token"), token).unwrap();
        std::fs::write(sa.join("namespace"), namespace).unwrap();
        d
    }

    #[test]
    fn inside_a_cluster_the_internal_address_and_service_identity_are_used() {
        let root = cluster_root("aaa.bbb.ccc\n", "kodehub\n");
        let c = in_cluster_at(root.path(), Some("10.96.0.1"), None).expect("detected");
        assert_eq!(c.url, "http://core-gateway.kodehub.svc.cluster.local:7878");
        assert_eq!(c.token, "aaa.bbb.ccc");
        assert_eq!(c.namespace, "kodehub");
        // a gateway elsewhere is named explicitly
        let c = in_cluster_at(root.path(), Some("10.96.0.1"), Some("http://gw.core:80/")).unwrap();
        assert_eq!(c.url, "http://gw.core:80");
        // the configured address and token are not used inside the cluster
        let r = resolve_from(Sources {
            cluster: Some(c.clone()),
            config: CliConfig {
                hub: Some("https://hub.example".into()),
                token: Some("khp_configured".into()),
                project: Some("shop".into()),
                ..Default::default()
            },
            default_url: "http://127.0.0.1:7878".into(),
            ..Default::default()
        });
        assert_eq!(
            (r.url.as_str(), r.url_from),
            ("http://gw.core:80", "cluster")
        );
        assert_eq!(
            (r.token.as_deref(), r.token_from),
            (Some("aaa.bbb.ccc"), "cluster")
        );
        assert_eq!(r.project.as_deref(), Some("shop"));
    }

    #[test]
    fn outside_a_cluster_the_configuration_is_used() {
        // the files without the Kubernetes variable, or the variable without the files, are
        // not a cluster
        let root = cluster_root("aaa.bbb.ccc", "kodehub");
        assert!(in_cluster_at(root.path(), None, None).is_none());
        assert!(in_cluster_at(root.path(), Some(""), None).is_none());
        let empty = tempfile::tempdir().unwrap();
        assert!(in_cluster_at(empty.path(), Some("10.96.0.1"), None).is_none());
        let no_token = cluster_root("  \n", "kodehub");
        assert!(in_cluster_at(no_token.path(), Some("10.96.0.1"), None).is_none());

        let config = CliConfig {
            hub: Some("https://hub.example/".into()),
            token: Some("khp_configured".into()),
            ..Default::default()
        };
        let r = resolve_from(Sources {
            config: config.clone(),
            default_url: "http://127.0.0.1:7878".into(),
            ..Default::default()
        });
        assert_eq!(
            (r.url.as_str(), r.url_from),
            ("https://hub.example", "configuration")
        );
        assert_eq!(
            (r.token.as_deref(), r.token_from),
            (Some("khp_configured"), "configuration")
        );
        // a flag and the environment come first
        let r = resolve_from(Sources {
            flag_url: Some("http://flag".into()),
            env_url: Some("http://env".into()),
            env_token: Some("khp_env".into()),
            env_project: Some("other".into()),
            config,
            default_url: "http://127.0.0.1:7878".into(),
            ..Default::default()
        });
        assert_eq!((r.url.as_str(), r.url_from), ("http://flag", "flag"));
        assert_eq!(
            (r.token.as_deref(), r.token_from),
            (Some("khp_env"), "environment")
        );
        assert_eq!(r.project.as_deref(), Some("other"));
        // nothing configured: the default address, no credential
        let r = resolve_from(Sources {
            default_url: "http://127.0.0.1:7878".into(),
            ..Default::default()
        });
        assert_eq!(
            (r.url.as_str(), r.url_from, r.token),
            ("http://127.0.0.1:7878", "default", None)
        );
    }

    #[test]
    fn inside_a_cluster_an_explicit_address_does_not_get_the_service_token() {
        let root = cluster_root("aaa.bbb.ccc", "kodehub");
        let c = in_cluster_at(root.path(), Some("10.96.0.1"), None);
        let r = resolve_from(Sources {
            flag_url: Some("https://somewhere.else".into()),
            cluster: c,
            default_url: "http://127.0.0.1:7878".into(),
            ..Default::default()
        });
        assert_eq!(r.url, "https://somewhere.else");
        assert_eq!(
            r.token, None,
            "the pod's identity is for the cluster's own gateway only"
        );
    }

    #[test]
    fn the_file_is_private_and_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("nested/cli.toml");
        let mut c = CliConfig {
            hub: Some("http://127.0.0.1:17878".into()),
            token: Some("khp_0123456789abcdef".into()),
            project: Some("kodehub".into()),
            ..Default::default()
        };
        c.pins.insert("security".into(), "1.0.0".into());
        c.save_to(&path).unwrap();
        assert_eq!(CliConfig::load_from(&path), c);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            // a file that was open to others is closed when it is written again
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            c.save_to(&path).unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // what is shown never contains the credential
        let shown = c.shown().to_string();
        assert!(!shown.contains("0123456789abcdef"), "{shown}");
        assert!(shown.contains("khp_"));
        assert!(!mask("aaa.bbb.ccc").contains("aaa"));
    }
}
