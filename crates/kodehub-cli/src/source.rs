//! The repository of an imported project, written to a folder on this machine (D-194).

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::Client;

/// Where a path of the archive goes, when it stays inside the folder.
fn place(dir: &Path, rel: &Path) -> Result<PathBuf> {
    let git = rel
        .components()
        .next()
        .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(".git"));
    if git || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("the hub sent an unsafe path: {}", rel.display());
    }
    // a folder on the way that is a link could lead anywhere
    let mut at = dir.to_path_buf();
    for c in rel.parent().into_iter().flat_map(Path::components) {
        at.push(c);
        if at.is_symlink() {
            bail!("{} is a link; nothing is written through it", at.display());
        }
    }
    Ok(dir.join(rel))
}

/// Unpack `tar` into `dir`: files first, links last, so nothing is written through a link.
fn unpack(tar: &[u8], dir: &Path) -> Result<usize> {
    let (mut links, mut n) = (Vec::new(), 0);
    for e in tar::Archive::new(tar).entries()? {
        let mut e = e?;
        let rel = e.path()?.to_path_buf();
        let to = place(dir, &rel)?;
        if e.header().entry_type().is_symlink() {
            let target = e.link_name()?.context("a link without a target")?;
            links.push((to, target.to_path_buf()));
            continue;
        }
        if !e.header().entry_type().is_file() {
            continue;
        }
        let mut bytes = Vec::new();
        e.read_to_end(&mut bytes)?;
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d)?;
        }
        if to.is_symlink() {
            std::fs::remove_file(&to)?;
        }
        std::fs::write(&to, bytes).with_context(|| format!("cannot write {}", to.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if e.header().mode()? & 0o100 != 0 {
                0o755
            } else {
                0o644
            };
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(mode))?;
        }
        n += 1;
    }
    for (to, target) in links {
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d)?;
        }
        if to.is_symlink() || to.is_file() {
            std::fs::remove_file(&to)?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &to)?;
        #[cfg(not(unix))]
        std::fs::write(&to, target.to_string_lossy().as_bytes())?;
        n += 1;
    }
    Ok(n)
}

/// Write the files of a release to `dir`. A folder that holds something is written over only
/// with `over`; files the release does not have stay there.
pub async fn write(c: &Client, release: Option<&str>, dir: &Path, over: bool) -> Result<Value> {
    let used = std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some());
    if used && !over {
        bail!(
            "{} is not empty: name a new folder, or say that its files may be overwritten",
            dir.display()
        );
    }
    let path = format!("/api/releases/{}/source", release.unwrap_or("current"));
    let check = c.call("GET", &format!("{path}?check=true"), None).await?;
    let tar = c.get_bytes(&path).await?;
    std::fs::create_dir_all(dir)?;
    let files = unpack(&tar, dir)?;
    Ok(json!({"folder": dir.canonicalize()?, "files": files, "changed": check["changed"]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_is_unpacked_inside_the_folder_only() {
        let mut tb = tar::Builder::new(Vec::new());
        let mut add = |p: &str, mode: u32| {
            let mut h = tar::Header::new_gnu();
            h.set_size(2);
            h.set_mode(mode);
            tb.append_data(&mut h, p, &b"hi"[..]).unwrap();
        };
        add("a/run.sh", 0o755);
        add("b.txt", 0o644);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        tb.append_link(&mut h, "l", "b.txt").unwrap();
        let tar = tb.into_inner().unwrap();
        let t = tempfile::tempdir().unwrap();
        assert_eq!(unpack(&tar, t.path()).unwrap(), 3);
        assert_eq!(std::fs::read(t.path().join("l")).unwrap(), b"hi");
        for bad in ["../x", "/x", ".git/config"] {
            assert!(place(t.path(), Path::new(bad)).is_err(), "{bad}");
        }
        std::os::unix::fs::symlink("/tmp", t.path().join("out")).unwrap();
        assert!(place(t.path(), Path::new("out/x")).is_err());
    }
}
