//! Putting a toolchain's files in place: copied whole beside where they
//! go and renamed into place, moved aside where a running program holds
//! them, and taken away again.
//!
//! A toolchain is kept under `~/.idyll/toolchains/<tool>/<name>`, and the
//! one made the default is copied into `bin` (see [`crate::toolchains`]).

use std::path::{Path, PathBuf};

/// One component as it was put in place: its name and its size.
pub type Placed = (String, u64);

/// Copy `from` to `dest`, and mark it runnable. Its size.
///
/// The copy is made beside `dest` first and renamed into place only once it
/// is whole, so that a copy that fails part way -- a full disk, a process
/// stopped -- leaves what was at `dest` where it was: replacing idyllup,
/// a broken copy would leave no idyllup to put it right with. On Windows,
/// where a running program's image, or a library one has loaded, cannot be
/// replaced but can be renamed, what was there is moved aside first, and put
/// back if the rename fails ([`swap_in`]).
pub fn place(from: &Path, dest: &Path) -> Result<u64, String> {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staged = dest.with_file_name(format!(".{name}.new"));
    let _ = std::fs::remove_file(&staged);
    if let Err(e) = std::fs::copy(from, &staged) {
        let _ = std::fs::remove_file(&staged);
        return Err(format!("could not write {}: {e}", dest.display()));
    }
    make_runnable(&staged);
    swap_in(&staged, dest).map_err(|e| {
        let _ = std::fs::remove_file(&staged);
        format!("could not write {}: {e}", dest.display())
    })?;
    Ok(std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0))
}

/// Rename `staged` over `dest`. On Unix that one rename is the whole of it,
/// and atomic: a running program keeps the file it was started from.
#[cfg(unix)]
fn swap_in(staged: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::rename(staged, dest)
}

/// Rename `staged` over `dest`. Windows will not replace a running
/// program's image, but will rename it: what is at `dest` is moved aside
/// first, and put back if the rename fails.
#[cfg(not(unix))]
fn swap_in(staged: &Path, dest: &Path) -> std::io::Result<()> {
    let backup = crate::displace(dest);
    if let Err(e) = std::fs::rename(staged, dest) {
        if let Some(backup) = &backup {
            let _ = std::fs::rename(backup, dest);
        }
        return Err(e);
    }
    // The displaced image may still be locked by a running process, in
    // which case leaving it is right and the next install clears it.
    if let Some(backup) = backup {
        let _ = std::fs::remove_file(backup);
    }
    Ok(())
}

/// Take `file` away, or move it aside where it is in use.
///
/// Moving it aside fails where what was moved aside before is still there
/// and cannot be replaced -- on Windows, the image of a program still
/// running from it. Then `file` itself is not that program, and is deleted
/// where it is. What cannot be taken away either way is the error.
pub fn remove(file: &Path) -> Result<(), String> {
    match crate::displace(file) {
        Some(backup) => {
            let _ = std::fs::remove_file(backup);
        }
        None if std::fs::symlink_metadata(file).is_ok() => {
            std::fs::remove_file(file)
                .map_err(|e| format!("could not remove {}: {e}", file.display()))?;
        }
        None => {}
    }
    Ok(())
}

/// What the name of a directory moved aside to be removed has in it, after
/// a leading `.` and the name it had.
const ASIDE: &str = ".old-";

/// Where a directory being taken away is moved first: beside it, under a
/// name of its own that no toolchain can have -- it starts with a `.`, which
/// [`crate::toolchains::valid_name`] refuses -- so that what is left of it
/// is never listed as a toolchain, nor taken for one.
fn aside(dir: &Path) -> PathBuf {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    dir.with_file_name(format!(".{name}{ASIDE}{}", crate::unique()))
}

/// Whether `name` is one [`aside`] gave a directory called `of`, or with
/// `None`, a directory of any name: `.<name>.old-<32 hexadecimal digits>`,
/// exactly. Nothing else is ever taken for one.
fn is_aside_name(name: &str, of: Option<&str>) -> bool {
    let Some((before, suffix)) = name.rsplit_once(ASIDE) else {
        return false;
    };
    let Some(was) = before.strip_prefix('.') else {
        return false;
    };
    !was.is_empty()
        && of.is_none_or(|of| of == was)
        && suffix.len() == 32
        && suffix
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Whether `name` is that of the directory `of`, moved aside to be removed
/// by [`remove_dir`].
pub fn is_aside_of(name: &str, of: &str) -> bool {
    is_aside_name(name, Some(of))
}

/// Remove the directories in `parent` that were moved aside to be removed
/// and could not be then -- on Windows, because a program in one was
/// running -- where they can be now. What still cannot be is left for
/// another time.
///
/// Only [`aside`]'s names are taken for them, and what `legacy` says a
/// idyllup before this one left there: `bin/lib.old`, or a toolchain's
/// `<name>.old`. `parent` is not looked in when it is a link, nor is
/// anything in it that is one: what a link points to is not idyllup's.
pub fn sweep(parent: &Path, legacy: impl Fn(&str) -> bool) {
    let is_real_dir = |p: &Path| {
        std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
    };
    if !is_real_dir(parent) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for e in entries.flatten() {
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink());
        let ours = e
            .file_name()
            .to_str()
            .is_some_and(|n| is_aside_name(n, None) || legacy(n));
        if is_dir && ours {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Take the directory `dir` away: moved aside, then removed. Answers where
/// what could not be removed was left, if anything was: on Windows the files
/// of a program that is running cannot be deleted until it stops, and then
/// a later run removes them (see [`sweep`]).
pub fn remove_dir(dir: &Path) -> Result<Option<PathBuf>, String> {
    if let Some(parent) = dir.parent() {
        sweep(parent, |_| false);
    }
    if std::fs::symlink_metadata(dir).is_err() {
        return Ok(None);
    }
    let old = aside(dir);
    std::fs::rename(dir, &old).map_err(|e| {
        format!(
            "could not move {} aside ({e}): close any program of it that is running, \
             and try again",
            dir.display()
        )
    })?;
    match std::fs::remove_dir_all(&old) {
        Ok(()) => Ok(None),
        Err(_) => Ok(Some(old)),
    }
}

/// Copy the directory `from` to `dest`, which is made if need be. Its size.
pub fn copy_dir(from: &Path, dest: &Path) -> Result<u64, String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("could not make {}: {e}", dest.display()))?;
    let entries =
        std::fs::read_dir(from).map_err(|e| format!("could not read {}: {e}", from.display()))?;
    let mut size = 0;
    for entry in entries {
        let entry = entry.map_err(|e| format!("could not read {}: {e}", from.display()))?;
        let path = entry.path();
        let to = dest.join(entry.file_name());
        // A pipe or a device is not copied: reading one would block, or read
        // what is not a file. (An archive has no links either, which
        // `crate::release::contained` sees to; binaries handed over with
        // `--from` are the person's own, and a link among them is followed.)
        let kind = std::fs::metadata(&path)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?
            .file_type();
        if kind.is_dir() {
            size += copy_dir(&path, &to)?;
        } else if kind.is_file() {
            size += std::fs::copy(&path, &to)
                .map_err(|e| format!("could not write {}: {e}", to.display()))?;
        } else {
            return Err(format!(
                "{} is neither a file nor a directory, and is not copied",
                path.display()
            ));
        }
    }
    Ok(size)
}

/// Mark a freshly written binary executable, which matters everywhere but
/// Windows.
#[cfg(unix)]
pub fn make_runnable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(perms.mode() | 0o755);
        let _ = std::fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
pub fn make_runnable(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch_dir;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn a_file_placed_replaces_what_was_there_whole() {
        let dir = scratch_dir("idyllup-place").unwrap();
        write(&dir.join("from/idyll"), "new");
        write(&dir.join("bin/idyll"), "old");
        let len = place(&dir.join("from/idyll"), &dir.join("bin/idyll")).unwrap();
        assert_eq!(len, 3);
        assert_eq!(read(&dir.join("bin/idyll")), "new");
        // Nothing of the copy is left beside it.
        let left: Vec<_> = std::fs::read_dir(dir.join("bin")).unwrap().collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn a_directory_is_copied_and_taken_away_whole() {
        let dir = scratch_dir("idyllup-copy-dir").unwrap();
        write(&dir.join("a/idyll"), "idyll");
        write(&dir.join("a/sub/requires"), "glade nightly 2026-12-21");
        copy_dir(&dir.join("a"), &dir.join("b")).unwrap();
        assert_eq!(
            read(&dir.join("b/sub/requires")),
            "glade nightly 2026-12-21"
        );
        assert_eq!(remove_dir(&dir.join("b")).unwrap(), None);
        assert!(!dir.join("b").exists());
        // Taking away what is not there is nothing to do.
        assert_eq!(remove_dir(&dir.join("b")).unwrap(), None);
    }
}
