//! The publisher's tool: sign the public agent profiles (build spec C-5).
//!
//! Reads every `profiles/<name>@<version>.md`, signs it and writes `profiles/signed.json`
//! and `profiles/public.key`. The secret key is read from the file named by
//! `KODEHUB_PROFILE_SIGNING_KEY_FILE` (default `$KODEHUB_HOME/profile-signing.key`, which is
//! git-ignored); when the file does not exist a new key is made and saved there with mode
//! 0600. The secret key is never printed and never written into the repository.
//!
//!     cargo run -p kodehub-core --example sign_profiles

use std::io::Read;
use std::path::PathBuf;

use base64::Engine as _;
use kodehub_core::profiles::{public_key_of, sign, Profile};

fn main() {
    let key_file = std::env::var("KODEHUB_PROFILE_SIGNING_KEY_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| kodehub_core::config::kodehub_home().join("profile-signing.key"));
    let secret = match std::fs::read_to_string(&key_file) {
        Ok(s) => s.trim().to_string(),
        Err(_) => {
            let mut bytes = [0u8; 32];
            std::fs::File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut bytes))
                .expect("random bytes");
            let s = base64::engine::general_purpose::STANDARD.encode(bytes);
            if let Some(d) = key_file.parent() {
                std::fs::create_dir_all(d).expect("key directory");
            }
            std::fs::write(&key_file, &s).expect("write key");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600))
                    .expect("chmod");
            }
            eprintln!("made a new signing key at {}", key_file.display());
            s
        }
    };
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("profiles");
    let mut out: Vec<Profile> = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("profiles directory")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("md"))
        .collect();
    entries.sort();
    for path in entries {
        let stem = path.file_stem().unwrap().to_str().unwrap().to_string();
        let (name, version) = stem.split_once('@').expect("<name>@<version>.md");
        kodehub_core::semver::ReleaseLabel::parse(version).expect("semantic version");
        let body = std::fs::read_to_string(&path).expect("profile");
        let title = body
            .lines()
            .find_map(|l| l.strip_prefix("# "))
            .unwrap_or(name)
            .trim()
            .to_string();
        out.push(Profile {
            name: name.to_string(),
            version: version.to_string(),
            title,
            signature: sign(name, version, &body, &secret).expect("sign"),
            body,
        });
    }
    std::fs::write(
        dir.join("signed.json"),
        serde_json::to_string_pretty(&out).expect("json") + "\n",
    )
    .expect("write signed.json");
    std::fs::write(
        dir.join("public.key"),
        public_key_of(&secret).expect("key") + "\n",
    )
    .expect("write public.key");
    println!("signed {} profiles", out.len());
}
