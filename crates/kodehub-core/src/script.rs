//! Running a deploy script (D-190): in a throwaway container of Kodehub's (`kodehub-worker`) and
//! on a machine of the customer's (the `kodehub` CLI), the same way in both.

/// What a script printed, and what it reported: lines `kodehub: name=value` (a share of
/// traffic, an error rate, an address) are kept as values on the deployment.
pub fn reported(output: &str) -> serde_json::Map<String, serde_json::Value> {
    output
        .lines()
        .filter_map(|l| l.trim().strip_prefix("kodehub:")?.trim().split_once('='))
        .take(50)
        .map(|(k, v)| {
            let short = |s: &str| s.trim().chars().take(500).collect::<String>();
            (short(k), short(v).into())
        })
        .collect()
}

/// The end of an output, without a secret that was printed by mistake.
pub fn kept(output: &str, secret: Option<&str>) -> String {
    let clean = match secret.filter(|s| !s.is_empty()) {
        Some(s) => output.replace(s, "[hidden]"),
        None => output.to_string(),
    };
    let skip = clean.chars().count().saturating_sub(20_000);
    clean.chars().skip(skip).collect()
}

/// The variables a script starts with besides its own: enough to find programs, and nothing
/// of the process that starts it.
pub fn base_env() -> Vec<(String, String)> {
    ["PATH", "HOME", "LANG", "TMPDIR", "USER"]
        .iter()
        .filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?)))
        .collect()
}

/// What a script did.
pub struct Ran {
    pub exit_code: Option<i32>,
    pub output: String,
}

/// Run a script in `dir` with these variables only, and wait for it. A script that starts with
/// `#!` runs with the program it names, any other with `sh`. `echo`: also print it as it comes.
pub fn run(
    dir: &std::path::Path,
    script: &str,
    vars: &[(String, String)],
    echo: bool,
) -> std::io::Result<Ran> {
    use std::io::{BufRead, Write};
    use std::process::{Command, Stdio};
    // beside the release's files, never among them
    let file = dir.with_file_name(format!("kodehub-script-{}", std::process::id()));
    std::fs::write(&file, script)?;
    let mut c = match script.strip_prefix("#!") {
        Some(rest) => {
            let line = rest.lines().next().unwrap_or_default();
            let mut words = line.split_whitespace();
            let mut c = Command::new(words.next().unwrap_or("sh"));
            c.args(words);
            c
        }
        None => Command::new("sh"),
    };
    let (read, write) = std::io::pipe()?;
    c.arg(&file)
        .current_dir(dir)
        .env_clear()
        .envs(base_env())
        .envs(vars.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(write.try_clone()?)
        .stderr(write);
    let mut child = c.spawn();
    drop(c); // it holds the writing end: without this the read below never ends
    let mut output = String::new();
    if child.is_ok() {
        let mut r = std::io::BufReader::new(read);
        let mut line = Vec::new();
        while r.read_until(b'\n', &mut line)? > 0 {
            let text = String::from_utf8_lossy(&line);
            if echo {
                print!("{text}");
                let _ = std::io::stdout().flush();
            }
            output.push_str(&text);
            line.clear();
        }
    }
    let status = child.as_mut().map(|c| c.wait());
    let _ = std::fs::remove_file(&file);
    match status {
        Ok(s) => Ok(Ran {
            exit_code: s?.code(),
            output,
        }),
        Err(e) => Err(std::io::Error::new(
            e.kind(),
            format!("cannot start the script: {e}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_script_gets_its_own_variables_and_nothing_else() {
        let d = std::env::temp_dir().join(format!("kh-script-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let v = [("KODEHUB_STEP".to_string(), "deploy".to_string())];
        let r = super::run(
            &d,
            "echo $KODEHUB_STEP; echo err >&2; echo \"[$CARGO_MANIFEST_DIR]\"; exit 3",
            &v,
            false,
        )
        .unwrap();
        assert_eq!(
            (r.exit_code, r.output.as_str()),
            (Some(3), "deploy\nerr\n[]\n")
        );
        let r = super::run(&d, "#!/usr/bin/env bash\n[[ a == a ]] && pwd", &v, false).unwrap();
        assert!(r.output.contains("kh-script-"));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn values_are_read_and_secrets_hidden() {
        let r = super::reported(
            "hello\nkodehub: traffic = 20%\n kodehub:url=http://x/?a=b\nkodehub: nothing",
        );
        assert_eq!(r["traffic"], "20%");
        assert_eq!(r["url"], "http://x/?a=b");
        assert_eq!(r.len(), 2);
        assert_eq!(
            super::kept("key is s3cret!", Some("s3cret")),
            "key is [hidden]!"
        );
        assert_eq!(
            super::kept(&"é".repeat(30_000), None).chars().count(),
            20_000
        );
    }
}
