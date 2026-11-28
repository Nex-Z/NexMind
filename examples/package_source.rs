//! Build the application source distribution, keeping Cargo's local Unix patch.
use std::{
    collections::BTreeSet,
    error::Error,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

fn main() -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize()?;
    let label = format!("nexmind-{}", env!("CARGO_PKG_VERSION"));
    let dist = root.join("target").join("dist");
    fs::create_dir_all(&dist)?;
    let scratch = tempfile::tempdir_in(&dist)?;
    let stage = scratch.path().join(&label);
    let list = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args([
            "package",
            "--list",
            "--locked",
            "--allow-dirty",
            "--offline",
        ])
        .current_dir(&root)
        .output()?;
    if !list.status.success() {
        return Err(String::from_utf8_lossy(&list.stderr).into_owned().into());
    }
    let listing = String::from_utf8(list.stdout)?;
    let mut files = BTreeSet::new();
    for name in listing.lines() {
        let name = name.replace('\\', "/");
        if matches!(name.as_str(), ".cargo_vcs_info.json" | "Cargo.toml.orig") {
            continue;
        }
        files.insert(name);
    }
    for file in ["compat/xattr/Cargo.toml", "compat/xattr/src/lib.rs"] {
        files.insert(file.to_owned());
    }
    for name in &files {
        let relative = Path::new(name);
        if !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            || name
                .split('/')
                .any(|part| matches!(part, "enterprise" | "reference" | ".git"))
        {
            return Err(format!("unexpected distribution path {name}").into());
        }
        let source = root.join(relative);
        if !source.canonicalize()?.starts_with(&root) || !fs::symlink_metadata(&source)?.is_file() {
            return Err(format!("expected workspace source file {name}").into());
        }
        let copy = stage.join(relative);
        fs::create_dir_all(copy.parent().ok_or("missing file parent")?)?;
        fs::copy(source, copy)?;
    }
    let archive = tempfile::NamedTempFile::new_in(&dist)?.into_temp_path();
    let status = Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(scratch.path())
        .arg(&label)
        .status()?;
    if !status.success() {
        return Err("tar failed to create the source archive".into());
    }
    let entries = Command::new("tar").arg("-tzf").arg(&archive).output()?;
    if !entries.status.success() {
        return Err("tar failed to read the source archive".into());
    }
    let names = String::from_utf8(entries.stdout)?;
    let mut actual = BTreeSet::new();
    for member in names.lines().filter(|m| !m.ends_with('/')) {
        let (prefix, path) = member.split_once('/').ok_or("unscoped tar member")?;
        if prefix != label || !actual.insert(path.to_owned()) {
            return Err("unexpected or duplicate tar member".into());
        }
    }
    if actual != files {
        return Err("source archive does not match the package file list".into());
    }
    let target: PathBuf = dist.join(format!("{label}-source.tar.gz"));
    archive.persist(&target)?;
    println!("{} files in {}", files.len(), target.display());
    Ok(())
}
