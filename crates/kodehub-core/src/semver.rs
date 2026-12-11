//! Release labels (build spec H-17, B4.6): semantic versioning with one ordering function.
//!
//! A label is `major.minor.patch`, an optional pre-release (`-beta.1`) and optional build
//! metadata (`+win`). Ordering follows the semantic versioning rules: numeric segments compare
//! as numbers, other segments alphabetically, a pre-release orders before the plain number and
//! build metadata is ignored. [`ReleaseLabel::precedence`] is the only place that decides it.
//!
//! One leniency on input (D-077): a suffix written straight after the patch number, as in
//! `1.2.3a`, is read as the pre-release `a`. The computed label always writes the hyphen.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The label fields of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseLabel {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_metadata: Option<String>,
}

/// Dot-separated identifiers of ASCII letters, digits and hyphens, none empty.
fn valid_identifiers(s: &str) -> bool {
    !s.is_empty()
        && s.split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

/// Check a pre-release (`beta.1`) or build metadata (`win`) value.
pub fn validate_suffix(what: &str, s: &str) -> Result<(), String> {
    if valid_identifiers(s) {
        Ok(())
    } else {
        Err(format!(
            "{what} `{s}` must be dot-separated identifiers of letters, digits and hyphens"
        ))
    }
}

fn cmp_identifier(a: &str, b: &str) -> Ordering {
    let num = |s: &str| {
        if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse::<u64>().ok()
        } else {
            None
        }
    };
    match (num(a), num(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        // a numeric identifier orders before an alphanumeric one
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

fn cmp_prerelease(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.split('.'), b.split('.'));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            // fewer identifiers order first when all earlier ones are equal
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) => match cmp_identifier(p, q) {
                Ordering::Equal => {}
                o => return o,
            },
        }
    }
}

impl ReleaseLabel {
    pub fn new(major: u64, minor: u64, patch: u64) -> Self {
        ReleaseLabel {
            major,
            minor,
            patch,
            prerelease: None,
            build_metadata: None,
        }
    }

    /// Parse `major.minor.patch[-prerelease][+build_metadata]` (and the lenient `1.2.3a`).
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let bad = || format!("`{s}` is not a release label (major.minor.patch)");
        let (rest, build) = match s.split_once('+') {
            Some((r, b)) => (r, Some(b)),
            None => (s, None),
        };
        let mut parts = rest.splitn(3, '.');
        let (major, minor, tail) = (
            parts.next().ok_or_else(bad)?,
            parts.next().ok_or_else(bad)?,
            parts.next().ok_or_else(bad)?,
        );
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        let (patch, suffix) = tail.split_at(digits);
        let pre = match suffix.strip_prefix('-') {
            Some(p) => Some(p),
            None if suffix.is_empty() => None,
            None => Some(suffix),
        };
        let n = |x: &str| -> Result<u64, String> {
            if x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            x.parse::<u64>().map_err(|_| bad())
        };
        let l = ReleaseLabel {
            major: n(major)?,
            minor: n(minor)?,
            patch: n(patch)?,
            prerelease: pre.map(str::to_string),
            build_metadata: build.map(str::to_string),
        };
        if let Some(p) = &l.prerelease {
            validate_suffix("prerelease", p)?;
        }
        if let Some(b) = &l.build_metadata {
            validate_suffix("build_metadata", b)?;
        }
        Ok(l)
    }

    /// The computed label: `major.minor.patch[-prerelease][+build_metadata]`.
    pub fn label(&self) -> String {
        let mut s = self.core();
        if let Some(b) = &self.build_metadata {
            s.push('+');
            s.push_str(b);
        }
        s
    }

    /// The label without build metadata: what ordering and uniqueness look at.
    pub fn core(&self) -> String {
        let mut s = format!("{}.{}.{}", self.major, self.minor, self.patch);
        if let Some(p) = &self.prerelease {
            s.push('-');
            s.push_str(p);
        }
        s
    }

    /// Semantic-versioning precedence. Build metadata is ignored.
    pub fn precedence(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then(self.minor.cmp(&other.minor))
            .then(self.patch.cmp(&other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                // a pre-release orders before the plain number
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(a), Some(b)) => cmp_prerelease(a, b),
            })
    }
}

impl fmt::Display for ReleaseLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

/// Compare two labels given as text (unparseable text orders first, then alphabetically).
pub fn compare_labels(a: &str, b: &str) -> Ordering {
    match (ReleaseLabel::parse(a), ReleaseLabel::parse(b)) {
        (Ok(x), Ok(y)) => x.precedence(&y),
        (Ok(_), Err(_)) => Ordering::Greater,
        (Err(_), Ok(_)) => Ordering::Less,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> ReleaseLabel {
        ReleaseLabel::parse(s).unwrap()
    }

    #[test]
    fn numeric_segments_compare_as_numbers() {
        assert_eq!(p("1.2.9").precedence(&p("1.2.10")), Ordering::Less);
        assert_eq!(p("1.9.0").precedence(&p("1.10.0")), Ordering::Less);
        assert_eq!(p("9.0.0").precedence(&p("10.0.0")), Ordering::Less);
        assert_eq!(compare_labels("1.2.9", "1.2.10"), Ordering::Less);
    }

    #[test]
    fn other_segments_compare_alphabetically() {
        assert_eq!(p("1.2.3a").precedence(&p("1.2.3b")), Ordering::Less);
        assert_eq!(p("1.2.3-a").precedence(&p("1.2.3-b")), Ordering::Less);
        assert_eq!(
            p("1.2.3-alpha").precedence(&p("1.2.3-beta")),
            Ordering::Less
        );
        // the lenient form is the pre-release `a`, and the label writes the hyphen
        assert_eq!(p("1.2.3a"), p("1.2.3-a"));
        assert_eq!(p("1.2.3a").label(), "1.2.3-a");
    }

    #[test]
    fn a_prerelease_orders_before_the_plain_number() {
        assert_eq!(p("1.2.3-beta.1").precedence(&p("1.2.3")), Ordering::Less);
        assert_eq!(p("1.2.3").precedence(&p("1.2.3-beta.1")), Ordering::Greater);
        assert_eq!(p("1.2.2").precedence(&p("1.2.3-beta.1")), Ordering::Less);
        // numeric identifiers compare as numbers and before text; fewer fields first
        assert_eq!(
            p("1.0.0-beta.2").precedence(&p("1.0.0-beta.11")),
            Ordering::Less
        );
        assert_eq!(p("1.0.0-1").precedence(&p("1.0.0-alpha")), Ordering::Less);
        assert_eq!(
            p("1.0.0-alpha").precedence(&p("1.0.0-alpha.1")),
            Ordering::Less
        );
    }

    #[test]
    fn build_metadata_is_ignored_when_ordering() {
        assert_eq!(p("1.2.3+win").precedence(&p("1.2.3")), Ordering::Equal);
        assert_eq!(
            p("1.2.3+win").precedence(&p("1.2.3+linux")),
            Ordering::Equal
        );
        assert_eq!(
            p("1.2.3-rc.1+win").precedence(&p("1.2.3-rc.1")),
            Ordering::Equal
        );
        assert_eq!(compare_labels("1.2.3+win", "1.2.3"), Ordering::Equal);
        // … but it is part of the label
        assert_eq!(p("1.2.3+win").label(), "1.2.3+win");
        assert_eq!(p("1.2.3+win").core(), "1.2.3");
    }

    #[test]
    fn a_sorted_list_is_in_release_order() {
        let mut v = vec![
            "1.2.10",
            "1.2.3",
            "1.2.3-beta.1",
            "1.2.9",
            "0.9.0",
            "1.2.3b",
            "1.2.3a",
            "2.0.0",
        ];
        v.sort_by(|a, b| compare_labels(a, b));
        assert_eq!(
            v,
            vec![
                "0.9.0",
                "1.2.3a",
                "1.2.3b",
                "1.2.3-beta.1",
                "1.2.3",
                "1.2.9",
                "1.2.10",
                "2.0.0"
            ]
        );
    }

    #[test]
    fn label_round_trips_and_rejects_bad_input() {
        for s in ["0.1.0", "1.2.3-beta.1", "1.2.3+win", "1.2.3-rc.1+linux.x64"] {
            assert_eq!(p(s).label(), s);
        }
        for s in [
            "",
            "1",
            "1.2",
            "a.b.c",
            "1.2.x",
            "1.2.3-",
            "1.2.3+",
            "1.2.3-a..b",
            "1.2.3-ä",
            "-1.2.3",
        ] {
            assert!(ReleaseLabel::parse(s).is_err(), "{s}");
        }
        assert!(validate_suffix("prerelease", "beta.1").is_ok());
        assert!(validate_suffix("prerelease", "beta 1").is_err());
    }
}
