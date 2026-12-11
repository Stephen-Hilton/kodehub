//! Public agent profiles (build spec C-5): instructions for a kind of agent, such as a
//! security agent, that the CLI fetches from the hub's MCP service so they change without a
//! new CLI release.
//!
//! A downloaded prompt is an attack target, so every profile is versioned and signed. The
//! signature is Ed25519 over the profile's name, version and body. The CLI carries the
//! publisher's public key (`profiles/public.key`) and refuses a profile whose signature does
//! not verify, whatever hub it came from; a customer can pin a version, and the CLI then
//! accepts that version only.
//!
//! The profiles shipped with this build are the Markdown files in `profiles/` and their
//! signatures in `profiles/signed.json`, written by `examples/sign_profiles.rs`.

use base64::Engine as _;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

/// The publisher's public key (base64, 32 bytes), shipped with the CLI.
pub const PUBLIC_KEY: &str = include_str!("../profiles/public.key");

const SIGNED: &str = include_str!("../profiles/signed.json");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    /// Semantic version (major.minor.patch).
    pub version: String,
    pub title: String,
    /// The instructions, in Markdown.
    pub body: String,
    /// Ed25519 signature over `signing_bytes`, base64.
    pub signature: String,
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// The bytes a profile's signature covers. The lengths are part of them, so no two different
/// (name, version, body) triples give the same bytes.
pub fn signing_bytes(name: &str, version: &str, body: &str) -> Vec<u8> {
    format!(
        "kodehub-profile-v1\n{}:{name}\n{}:{version}\n{}:{body}",
        name.len(),
        version.len(),
        body.len()
    )
    .into_bytes()
}

/// Sign a profile with a secret key (base64, 32 bytes). Used by the publisher's tool and by
/// tests; the CLI and the hub never hold a secret key.
pub fn sign(name: &str, version: &str, body: &str, secret_key: &str) -> Result<String, String> {
    let raw = b64()
        .decode(secret_key.trim())
        .map_err(|e| format!("secret key: {e}"))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| "secret key must be 32 bytes".to_string())?;
    let key = SigningKey::from_bytes(&bytes);
    Ok(b64().encode(key.sign(&signing_bytes(name, version, body)).to_bytes()))
}

/// The public key (base64) of a secret key (base64).
pub fn public_key_of(secret_key: &str) -> Result<String, String> {
    let raw = b64()
        .decode(secret_key.trim())
        .map_err(|e| format!("secret key: {e}"))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| "secret key must be 32 bytes".to_string())?;
    Ok(b64().encode(SigningKey::from_bytes(&bytes).verifying_key().to_bytes()))
}

/// Check a profile's signature against a public key (base64).
pub fn verify(p: &Profile, public_key: &str) -> Result<(), String> {
    let raw = b64()
        .decode(public_key.trim())
        .map_err(|e| format!("public key: {e}"))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| "public key must be 32 bytes".to_string())?;
    let key = VerifyingKey::from_bytes(&bytes).map_err(|e| format!("public key: {e}"))?;
    let sig = b64().decode(p.signature.trim()).map_err(|_| {
        format!(
            "profile {}@{}: the signature is not base64",
            p.name, p.version
        )
    })?;
    let sig = Signature::from_slice(&sig)
        .map_err(|_| format!("profile {}@{}: malformed signature", p.name, p.version))?;
    key.verify(&signing_bytes(&p.name, &p.version, &p.body), &sig)
        .map_err(|_| {
            format!(
                "profile {}@{}: the signature does not match the publisher's key; refused",
                p.name, p.version
            )
        })
}

/// The signed profiles shipped with this build, every version of each.
pub fn shipped() -> Vec<Profile> {
    serde_json::from_str(SIGNED).expect("profiles/signed.json is valid")
}

/// One shipped profile: the named version, or the newest by semantic-versioning order.
pub fn shipped_profile(name: &str, version: Option<&str>) -> Option<Profile> {
    let mut all: Vec<Profile> = shipped().into_iter().filter(|p| p.name == name).collect();
    all.sort_by(|a, b| crate::semver::compare_labels(&a.version, &b.version));
    match version {
        Some(v) => all.into_iter().find(|p| p.version == v),
        None => all.pop(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SECRET: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

    #[test]
    fn every_shipped_profile_is_signed_by_the_shipped_key_and_matches_its_source() {
        let all = shipped();
        assert!(all.iter().any(|p| p.name == "security"));
        assert!(all.iter().any(|p| p.name == "documentation"));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("profiles");
        let mut sources = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let path = e.unwrap().path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            sources += 1;
            let stem = path.file_stem().unwrap().to_str().unwrap();
            let (name, version) = stem.split_once('@').expect("<name>@<version>.md");
            let p = all
                .iter()
                .find(|p| p.name == name && p.version == version)
                .unwrap_or_else(|| panic!("{stem} is not in signed.json: run the signing tool"));
            assert_eq!(
                p.body,
                std::fs::read_to_string(&path).unwrap(),
                "{stem} changed after it was signed: run the signing tool"
            );
        }
        assert_eq!(
            sources,
            all.len(),
            "signed.json has a profile with no source"
        );
        for p in &all {
            verify(p, PUBLIC_KEY).unwrap();
        }
    }

    #[test]
    fn a_changed_body_version_or_key_is_refused() {
        let sig = sign("x", "1.0.0", "be careful", TEST_SECRET).unwrap();
        let public = public_key_of(TEST_SECRET).unwrap();
        let good = Profile {
            name: "x".into(),
            version: "1.0.0".into(),
            title: "X".into(),
            body: "be careful".into(),
            signature: sig,
        };
        verify(&good, &public).unwrap();
        let mut body = good.clone();
        body.body = "be careless".into();
        assert!(verify(&body, &public).unwrap_err().contains("refused"));
        let mut version = good.clone();
        version.version = "1.0.1".into();
        assert!(verify(&version, &public).is_err());
        let mut name = good.clone();
        name.name = "y".into();
        assert!(verify(&name, &public).is_err());
        // signed by someone else
        assert!(verify(&good, PUBLIC_KEY).is_err());
        let mut junk = good.clone();
        junk.signature = "not base64!".into();
        assert!(verify(&junk, &public).is_err());
    }

    #[test]
    fn the_newest_version_is_the_default_and_a_named_one_is_exact() {
        let newest = shipped_profile("security", None).unwrap();
        let first = shipped_profile("security", Some("1.0.0")).unwrap();
        assert_eq!(first.version, "1.0.0");
        assert_ne!(newest.version, "1.0.0", "security has a later version");
        assert!(shipped_profile("security", Some("9.9.9")).is_none());
        assert!(shipped_profile("nobody", None).is_none());
    }
}
