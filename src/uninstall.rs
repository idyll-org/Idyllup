//! What `idyllup uninstall` takes away from a home, and what it leaves.
//!
//! A home is wherever `IDYLL_HOME` says, and it is shared: `idyll` itself
//! keeps its git checkouts, its compiled standard library and a learner's
//! progress there (`git`, `cache`, `std`, `learn`), and the build-from-source
//! install script its clone (`src`). So nothing is taken away for its name
//! alone:
//!
//! * The home must be one idyllup made: it has the mark idyllup writes
//!   when it installs ([`MARKER`]) ([`is_idyll_home`]).
//! * In `bin`, only the files a toolchain puts there go. `bin` itself goes
//!   once it is empty.
//! * idyllup's own -- `toolchains`, `env`, its scratch directory, the kept
//!   editor extensions -- go when they are what idyllup wrote. What `idyll`
//!   keeps in the home is its own, and left.
//! * A link is never followed: the link itself goes, and what it points to
//!   is left as it was.
//!
//! Anything else is left, and named, with the home that holds it.

use crate::lang::{Lang, exe};
use crate::{LOCK, SCRATCH, bin_dir, up_name};
use std::path::{Path, PathBuf};

/// The file idyllup writes in a home it installs into, which says the home
/// is idyllup's to take away.
pub const MARKER: &str = ".idyllup-home";

/// Mark `home` as idyllup's, if it is not already.
pub fn mark(home: &Path) -> std::io::Result<()> {
    let file = home.join(MARKER);
    if file.is_file() {
        return Ok(());
    }
    std::fs::write(
        file,
        "Written by idyllup: this directory is an Idyll home, and\n\
         `idyllup uninstall` takes away what idyllup put in it.\n",
    )
}

/// Whether `home` is one idyllup made: it has [`MARKER`] -- or all that is
/// left of one is what was moved aside in `bin` because it was running when
/// an uninstall took the rest ([`only_aside_left`]).
pub fn is_idyll_home(home: &Path) -> bool {
    home.join(MARKER).is_file() || only_aside_left(home)
}

/// Whether all `home` holds is `bin` -- and the lock file, and idyllup's
/// scratch directory -- and all `bin` holds is a toolchain's files moved
/// aside, `<name>.old`, at least one of them. Anything else, and the home
/// may be anyone's: an `idyll.old` beside a build of one's own is.
fn only_aside_left(home: &Path) -> bool {
    let bin = bin_dir(home);
    let known: Vec<String> = bin_files()
        .into_iter()
        .map(|f| format!("{f}.old"))
        .collect();
    let real_dir =
        std::fs::symlink_metadata(&bin).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
    real_dir
        && !names_in(&bin).is_empty()
        && only(&bin, |n, t| t.is_file() && known.iter().any(|k| k == n))
        && names_in(home)
            .iter()
            .all(|n| n == "bin" || n == LOCK || n == SCRATCH)
}

/// The files of a toolchain in `home`'s `bin` that were moved aside to be
/// deleted, `<name>.old`, and are still there: on Windows, the image of a
/// program that was running, `idyllup` above all when an uninstall is run
/// from it. Not through a link.
pub fn aside_in_bin(home: &Path) -> Vec<PathBuf> {
    let bin = bin_dir(home);
    let real_dir =
        std::fs::symlink_metadata(&bin).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
    if !real_dir {
        return Vec::new();
    }
    bin_files()
        .into_iter()
        .map(|f| bin.join(format!("{f}.old")))
        .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
        .collect()
}

/// What [`clear`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Cleared {
    /// What was taken away, as a path in the home: `bin/idyll`, `toolchains`.
    pub removed: Vec<String>,
    /// What of idyllup's names was left, or only unlinked, and why.
    pub kept: Vec<String>,
    /// Everything still in the home but the lock file, by name: if this is
    /// empty, the home itself can go.
    pub left: Vec<String>,
    /// What of a toolchain's is still in `bin` because it is running, moved
    /// aside to be deleted once it has stopped ([`aside_in_bin`]). While
    /// anything is, the home keeps its mark.
    pub running: Vec<PathBuf>,
}

/// One of idyllup's names at the top of a home, and whether what is there
/// is what idyllup put there.
type Entry = (&'static str, fn(&Path) -> bool);

/// Everything at the top of a home but `bin` that idyllup makes, and how
/// what it makes there is told from anything else.
const ENTRIES: &[Entry] = &[
    ("toolchains", is_toolchains),
    ("env", is_env),
    (SCRATCH, is_scratch),
    (crate::vscode::KEPT, is_kept_extensions),
];

/// Take away what idyllup put in `home`, which must be one
/// [`is_idyll_home`] says is. The lock file is the caller's, as it holds
/// the lock; and so is `home` itself, when nothing is left in it.
pub fn clear(home: &Path) -> Result<Cleared, String> {
    clear_except(home, &[])
}

/// [`clear`], leaving the entries named in `keep` as they are: `env`, where
/// a shell profile that could not be changed still sources it.
pub fn clear_except(home: &Path, keep: &[&str]) -> Result<Cleared, String> {
    let mut out = Cleared::default();
    clear_bin(home, &mut out)?;
    // Something of idyllup's kept on purpose: the next uninstall must still
    // know the home for idyllup's, to take it once it can.
    let mut kept_ours = false;
    for (name, ours) in ENTRIES {
        let path = home.join(name);
        if keep.contains(name) {
            if std::fs::symlink_metadata(&path).is_ok() {
                kept_ours = true;
                out.kept.push(format!(
                    "{name} is left: a shell profile that could not be changed still sources it"
                ));
            }
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            unlink(&path, name, &mut out)?;
        } else if ours(&path) {
            remove(&path, meta.is_dir())?;
            out.removed.push(name.to_string());
        } else {
            out.kept.push(format!(
                "{name} is left: it holds what idyllup does not put there"
            ));
        }
    }
    // The mark goes last, and only when nothing of idyllup's is left: with
    // a program of it still running, the next uninstall must still know the
    // home for idyllup's.
    out.running = aside_in_bin(home);
    let marker = home.join(MARKER);
    if marker.is_file() && out.running.is_empty() && !kept_ours {
        remove(&marker, false)?;
        out.removed.push(MARKER.to_string());
    }
    out.left = names_in(home).into_iter().filter(|n| n != LOCK).collect();
    Ok(out)
}

/// The files a toolchain puts in `bin`, by name: each tool's, the link
/// files naming an Idyll's runtimes, and idyllup.
fn bin_files() -> Vec<String> {
    let mut all = vec![up_name().to_string()];
    for lang in Lang::all() {
        all.extend(lang.info().binaries.iter().map(|b| exe(b)));
        for runtime in Lang::runtimes() {
            all.extend(crate::toolchains::link_file(lang, runtime));
        }
    }
    all
}

/// Take away from `bin` what a toolchain put there, and `bin` itself when
/// nothing else is in it.
fn clear_bin(home: &Path, out: &mut Cleared) -> Result<(), String> {
    let bin = bin_dir(home);
    let Ok(meta) = std::fs::symlink_metadata(&bin) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        return unlink(&bin, "bin", out);
    }
    if !meta.is_dir() {
        out.kept
            .push("bin is left: it is not a directory".to_string());
        return Ok(());
    }
    for name in bin_files() {
        // What an earlier install moved aside, `<name>.old`, is deleted
        // first. Then the file itself: a running program's image on Windows
        // cannot be deleted, but can be moved aside, and is deleted from
        // there if it can be -- or left, as `<name>.old`, and named.
        for (name, aside) in [(format!("{name}.old"), false), (name, true)] {
            let path = bin.join(&name);
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let shown = format!("bin/{name}");
            if meta.file_type().is_symlink() {
                unlink(&path, &shown, out)?;
            } else if meta.is_file() {
                if aside {
                    // What could not be taken away is still in `bin`, and
                    // named with what the home is left holding.
                    let _ = crate::toolchain::remove(&path);
                } else {
                    let _ = std::fs::remove_file(&path);
                }
                if std::fs::symlink_metadata(&path).is_err() {
                    out.removed.push(shown);
                }
            }
        }
    }
    let rest = names_in(&bin);
    if rest.is_empty() {
        remove(&bin, true)?;
        out.removed.push("bin".to_string());
    } else {
        out.kept.push(format!(
            "bin is left, holding what is not idyllup's, or is in use: {}",
            rest.join(", ")
        ));
    }
    Ok(())
}

/// Take away the link `path`, and not what it points to.
fn unlink(path: &Path, shown: &str, out: &mut Cleared) -> Result<(), String> {
    remove_link(path).map_err(|e| format!("could not remove the link {}: {e}", path.display()))?;
    out.kept.push(format!(
        "{shown} was a link: the link is removed, and what it points to is left as it was"
    ));
    Ok(())
}

/// Remove the link `path` itself: a file's, a directory's, or on Windows a
/// junction.
pub fn remove_link(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        // A link to a directory, or a junction, is removed on Windows as a
        // directory is -- which removes the link, not what it points to.
        Err(_) if cfg!(windows) => std::fs::remove_dir(path),
        Err(e) => Err(e),
    }
}

/// Remove `path`, a directory and what is in it or a file.
fn remove(path: &Path, dir: bool) -> Result<(), String> {
    let done = if dir {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    done.map_err(|e| {
        let hint = if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied {
            ": a program in it may be running; close it, and uninstall again"
        } else {
            ""
        };
        format!("could not remove {} ({e}){hint}", path.display())
    })
}

/// The names in the directory `dir`, sorted; none if it cannot be read.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// The entries of the directory `dir` with their kinds, not following
/// links: `None` if it cannot be read.
fn entries(dir: &Path) -> Option<Vec<(String, std::fs::FileType)>> {
    let mut all = Vec::new();
    for e in std::fs::read_dir(dir).ok()? {
        let e = e.ok()?;
        all.push((e.file_name().to_str()?.to_string(), e.file_type().ok()?));
    }
    Some(all)
}

/// Whether every entry of `dir` is a plain file or directory that `ok` says
/// is one of idyllup's.
fn only(dir: &Path, ok: impl Fn(&str, &std::fs::FileType) -> bool) -> bool {
    entries(dir).is_some_and(|all| {
        all.iter()
            .all(|(n, t)| (t.is_dir() || t.is_file()) && ok(n, t))
    })
}

/// `toolchains`: a directory for each language.
fn is_toolchains(dir: &Path) -> bool {
    only(dir, |n, t| t.is_dir() && Lang::named(n).is_some())
}

/// `env`: the file idyllup writes for a Unix shell profile to source.
fn is_env(file: &Path) -> bool {
    crate::is_env_file(file)
}

/// idyllup's scratch directory: what is left of downloads, each in a
/// directory named `idyllup-<what>-<32 hexadecimal digits>`.
fn is_scratch(dir: &Path) -> bool {
    only(dir, |n, t| t.is_dir() && crate::is_scratch_name(n))
}

/// `extensions`: the VS Code extensions `idyllup vscode` downloaded and
/// kept, where there was no editor command to hand them to.
fn is_kept_extensions(dir: &Path) -> bool {
    only(dir, |n, t| {
        t.is_file() && n.ends_with(".vsix") && crate::valid_tag(n)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A home as an install and some use of idyll leave it.
    fn idyll_home(home: &Path) {
        mark(home).unwrap();
        let bin = bin_dir(home);
        write(&bin.join(up_name()), "idyllup");
        write(&bin.join(exe("idyll")), "idyll");
        write(&bin.join(exe("glade")), "glade");
        write(&bin.join("idyll.glade"), "/x/glade\n");
        write(
            &home
                .join("toolchains/idyll/stable-0.1.0")
                .join(exe("idyll")),
            "x",
        );
        write(&home.join("toolchains/idyll/default"), "stable-0.1.0\n");
        write(&home.join("toolchains/idyll/channel"), "stable\n");
        std::fs::create_dir_all(
            home.join(SCRATCH)
                .join(format!("idyllup-install-{}", crate::unique())),
        )
        .unwrap();
    }

    #[test]
    fn a_home_idyllup_made_is_taken_away_whole() {
        let home = crate::scratch_dir("idyllup-clear-all").unwrap();
        idyll_home(&home);
        assert!(is_idyll_home(&home));
        let cleared = clear(&home).unwrap();
        assert!(cleared.left.is_empty(), "{cleared:?}");
        assert!(cleared.kept.is_empty(), "{cleared:?}");
    }

    #[test]
    fn a_directory_idyllup_did_not_make_is_not_a_home_to_take_away() {
        let home = crate::scratch_dir("idyllup-not-home").unwrap();
        write(&home.join("git/myrepo/README"), "mine");
        write(&home.join("bin/myscript.sh"), "mine");
        write(&home.join("notes.txt"), "mine");
        assert!(!is_idyll_home(&home));
        // idyllup alone is not enough: the mark is.
        write(&home.join("bin").join(up_name()), "idyllup");
        assert!(!is_idyll_home(&home));
        mark(&home).unwrap();
        assert!(is_idyll_home(&home));
    }

    #[test]
    fn what_idyll_keeps_in_the_home_is_left() {
        // idyll's own caches, a learner's progress and the install script's
        // clone are idyll's, not idyllup's.
        let home = crate::scratch_dir("idyllup-shared").unwrap();
        idyll_home(&home);
        write(&home.join("bin/other-tool"), "mine");
        write(&home.join("git/db/json-0123456789abcdef/HEAD"), "x");
        write(&home.join("cache/std/f00d"), "x");
        write(&home.join("learn/progress"), "x");
        write(&home.join("src/README.md"), "x");
        write(&home.join("env"), "export SOMETHING=1\n");
        let cleared = clear(&home).unwrap();
        for kept in [
            "bin/other-tool",
            "git/db/json-0123456789abcdef/HEAD",
            "cache/std/f00d",
            "learn/progress",
            "src/README.md",
            "env",
        ] {
            assert!(home.join(kept).is_file(), "{kept} was taken away");
        }
        let bin = bin_dir(&home);
        for gone in [
            bin.join(up_name()),
            bin.join(exe("idyll")),
            bin.join(exe("glade")),
            bin.join("idyll.glade"),
            home.join("toolchains"),
            home.join(SCRATCH),
            home.join(MARKER),
        ] {
            assert!(!gone.exists(), "{} was left", gone.display());
        }
        assert_eq!(cleared.left, ["bin", "cache", "env", "git", "learn", "src"]);
        let said = cleared.kept.join("\n");
        assert!(said.contains("bin is left"), "{said}");
        assert!(said.contains("other-tool"), "{said}");
        assert!(said.contains("env is left"), "{said}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_a_home_is_unlinked_and_what_it_points_to_left() {
        let home = crate::scratch_dir("idyllup-links").unwrap();
        let elsewhere = crate::scratch_dir("idyllup-links-target").unwrap();
        write(&elsewhere.join("repo/README"), "mine");
        write(&elsewhere.join(exe("idyll")), "mine");
        mark(&home).unwrap();
        for name in ["env", "toolchains", "bin"] {
            std::os::unix::fs::symlink(&*elsewhere, home.join(name)).unwrap();
        }
        let cleared = clear(&home).unwrap();
        for name in ["env", "toolchains", "bin"] {
            assert!(std::fs::symlink_metadata(home.join(name)).is_err());
            assert!(
                cleared
                    .kept
                    .iter()
                    .any(|k| k.starts_with(&format!("{name} was a link")))
            );
        }
        assert!(elsewhere.join("repo/README").is_file());
        assert!(elsewhere.join(exe("idyll")).is_file());
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_in_a_home_is_unlinked_and_what_it_points_to_left() {
        let home = crate::scratch_dir("idyllup-junction").unwrap();
        let elsewhere = crate::scratch_dir("idyllup-junction-target").unwrap();
        write(&elsewhere.join("repo/README"), "mine");
        write(&elsewhere.join(exe("idyll")), "mine");
        mark(&home).unwrap();
        for name in ["toolchains", "bin"] {
            let made = std::process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(home.join(name))
                .arg(&*elsewhere)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        let cleared = clear(&home).unwrap();
        for name in ["toolchains", "bin"] {
            assert!(std::fs::symlink_metadata(home.join(name)).is_err());
            assert!(
                cleared
                    .kept
                    .iter()
                    .any(|k| k.starts_with(&format!("{name} was a link")))
            );
        }
        assert!(elsewhere.join("repo/README").is_file());
        assert!(elsewhere.join(exe("idyll")).is_file());
    }

    #[cfg(windows)]
    #[test]
    fn a_idyllup_running_from_bin_is_put_aside_and_named() {
        let home = crate::scratch_dir("idyllup-running").unwrap();
        mark(&home).unwrap();
        let bin = bin_dir(&home);
        std::fs::create_dir_all(&bin).unwrap();
        // A program running from bin, as `idyllup uninstall` run from the
        // installed copy is.
        let system = crate::release::tool("curl").unwrap();
        let ping = system.with_file_name("PING.EXE");
        std::fs::copy(&ping, bin.join(up_name())).unwrap();
        let mut running = std::process::Command::new(bin.join(up_name()))
            .args(["-n", "30", "127.0.0.1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let cleared = clear(&home);
        let _ = running.kill();
        let _ = running.wait();
        let cleared = cleared.unwrap();
        let said = cleared.kept.join("\n");
        assert!(said.contains(&format!("{}.old", up_name())), "{said}");
        assert!(!said.contains(".old.old"), "{said}");
        // The mark stays while anything of idyllup's does, so that the next
        // uninstall still knows the home for idyllup's.
        assert_eq!(cleared.left, [MARKER, "bin"]);
        assert!(is_idyll_home(&home));
        // Once it has stopped, the next uninstall takes it.
        let cleared = clear(&home).unwrap();
        assert!(cleared.left.is_empty(), "{cleared:?}");
    }
    #[test]
    fn a_home_left_holding_only_a_idyllup_put_aside_is_idyllups() {
        let home = crate::scratch_dir("idyllup-aside-home").unwrap();
        let bin = bin_dir(&home);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join(format!("{}.old", up_name())), "old").unwrap();
        std::fs::write(home.join(LOCK), "").unwrap();
        std::fs::create_dir_all(home.join(SCRATCH)).unwrap();
        assert!(is_idyll_home(&home));
        // Anything else in bin, or in the home, and it is someone's.
        std::fs::write(bin.join("myscript.old"), "mine").unwrap();
        assert!(!is_idyll_home(&home));
        std::fs::remove_file(bin.join("myscript.old")).unwrap();
        std::fs::write(home.join("notes.txt"), "mine").unwrap();
        assert!(!is_idyll_home(&home));
    }

    #[test]
    fn a_users_own_build_beside_its_old_copy_is_not_a_idyll_home() {
        // A directory of the user's own: their build of idyll in bin, the
        // copy before it, a tool, and a project.
        let home = crate::scratch_dir("idyllup-userbin").unwrap();
        let bin = bin_dir(&home);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join(exe("idyll")), "mine").unwrap();
        std::fs::write(bin.join(format!("{}.old", exe("idyll"))), "mine").unwrap();
        std::fs::write(bin.join(exe("tool")), "mine").unwrap();
        std::fs::create_dir_all(home.join("projects")).unwrap();
        std::fs::write(home.join("projects/a.txt"), "mine").unwrap();
        assert!(!is_idyll_home(&home));
    }
}
