//! What `idyllup` installs: Idyll, the tools that come with it, and the
//! runtimes an Idyll runs its programs on, each on its own, and where each
//! one's releases are.
//!
//! Every tool is a row of [`TOOLS`], and that table is the one place a tool
//! is described: where its releases are, what its asset for a target is
//! called, what is in it, which targets it is built for, whether it has
//! been published at all yet, and whether the bundle installs it. The
//! command line, the TUI, `idyllup help` and the bundle all read it, and
//! nothing else lists the tools.
//!
//! A tool kept as toolchains -- a language, a formatter or a runtime -- is
//! installed, updated, made the default and removed each on its own (see
//! [`crate::toolchains`]). `idyllup` itself is not kept as toolchains: it is
//! the one program in `bin`, replaced where it is.
//!
//! **Runtimes.** An Idyll toolchain says in the `requires` file of its
//! archive which runtime builds it runs programs on (see
//! [`crate::requires`]). A runtime is a tool of [`Kind::Runtime`], kept as
//! toolchains as any other, and installed when an Idyll needs one that is
//! not installed; beside the `idyll` is then a link file per runtime,
//! `idyll.<runtime>`, naming the runtime's executable (see
//! [`crate::toolchains`]), which is what `idyll` reads to find it. Each
//! runtime is released from a repository of its own, idyll-org/Glade and
//! idyll-org/Silo, under the same channel tags as Idyll (`nightly`), and an
//! Idyll that names one is not installed without a build of it that meets
//! what it names.

/// A tool `idyllup` knows. The languages came first, and kept the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lang {
    Idyll,
    IdyllFmt,
    Glade,
    Silo,
    Idyllup,
}

/// What kind of tool it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A language: its compiler, build tool and language server.
    Language,
    /// A formatter on its own, beside the language it formats.
    Formatter,
    /// A runtime a language runs its programs on, installed for the
    /// toolchains whose `requires` names it.
    Runtime,
    /// `idyllup`: the program that installs the others.
    Installer,
}

/// What a release holds of a tool for a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packaging {
    /// An archive, `<stem>-<target>.tar.gz`, or `.zip` on Windows.
    Archive(&'static str),
    /// The executable on its own: `<stem>-<target>`, and on Windows
    /// `<stem>-<arch>.exe`, the name a person double-clicks.
    Bare(&'static str),
}

/// Whether releases publish a tool yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Published {
    Yes,
    /// Not yet, as far as this idyllup knows: no release has held its
    /// asset. What does its work meanwhile is said, if anything does. A
    /// release that holds it after all is still installed from.
    NotYet {
        meanwhile: Option<&'static str>,
    },
}

/// Whether a tool is built for a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// Every release has a build for it.
    Built,
    /// A release may have one: the build is experimental, and its job may
    /// fail without holding the release back.
    Experimental,
    /// There is no build for it at all, and this says what the target is
    /// called to a person: `ARM Windows`.
    Missing(&'static str),
}

/// One tool's row.
#[derive(Debug)]
pub struct Tool {
    pub lang: Lang,
    /// As it is written on the command line: `idyll`, `idyll-fmt`, `glade`.
    pub name: &'static str,
    pub kind: Kind,
    /// What it is, in a few words, for `idyllup help` and the TUI.
    pub summary: &'static str,
    /// The GitHub repository its releases are published in.
    pub repo: &'static str,
    /// What a release holds of it for a target.
    pub packaging: Packaging,
    /// The executable that goes on the `PATH`, without `.exe`.
    pub exe: &'static str,
    /// The executables the archive holds, without `.exe`.
    pub binaries: &'static [&'static str],
    /// The file in the archive that says which runtimes it needs, if it
    /// needs any.
    pub requires: Option<&'static str>,
    /// The targets it is built for, experimental ones included.
    pub targets: &'static [(&'static str, Support)],
    pub published: Published,
    /// Whether `idyllup install bundle` installs it.
    pub bundled: bool,
    /// The tool whose release it is published in, and so installed from in
    /// a bundle, so that the two are of one build: `idyll-fmt` is
    /// `idyll`'s. `None` for a language, which picks its own.
    pub with: Option<Lang>,
}

/// Idyll's targets, some of them experimental. Android (Termux on a phone)
/// is experimental: a release that carries a build for it is installed
/// from, and one that does not says so.
const IDYLL_TARGETS: &[(&str, Support)] = &[
    ("x86_64-unknown-linux-gnu", Support::Built),
    ("x86_64-pc-windows-msvc", Support::Built),
    ("aarch64-apple-darwin", Support::Built),
    ("x86_64-apple-darwin", Support::Experimental),
    ("aarch64-unknown-linux-gnu", Support::Experimental),
    ("aarch64-pc-windows-msvc", Support::Missing("ARM Windows")),
    ("aarch64-linux-android", Support::Experimental),
];

/// The runtimes': the same as Idyll's, which is what Glade's and Silo's
/// releases are built for -- a runtime is no use where there is no Idyll to
/// run on it.
const RUNTIME_TARGETS: &[(&str, Support)] = IDYLL_TARGETS;

/// idyllup's own: it is plain Rust, and built for every target.
const IDYLLUP_TARGETS: &[(&str, Support)] = &[
    ("x86_64-unknown-linux-gnu", Support::Built),
    ("aarch64-unknown-linux-gnu", Support::Built),
    ("x86_64-apple-darwin", Support::Built),
    ("aarch64-apple-darwin", Support::Built),
    ("x86_64-pc-windows-msvc", Support::Built),
    ("aarch64-pc-windows-msvc", Support::Built),
    ("aarch64-linux-android", Support::Built),
];

/// Where Idyll's releases are.
pub const IDYLL_REPO: &str = "idyll-org/Idyll";

/// Every tool, in the order they are listed: Idyll first.
pub const TOOLS: &[Tool] = &[
    Tool {
        lang: Lang::Idyll,
        name: "idyll",
        kind: Kind::Language,
        summary: "the language: compiler, build tool and language server",
        repo: IDYLL_REPO,
        packaging: Packaging::Archive("idyll"),
        exe: "idyll",
        binaries: &["idyll"],
        requires: Some("requires"),
        targets: IDYLL_TARGETS,
        published: Published::Yes,
        bundled: true,
        with: None,
    },
    Tool {
        lang: Lang::IdyllFmt,
        name: "idyll-fmt",
        kind: Kind::Formatter,
        summary: "Idyll's formatter on its own",
        repo: IDYLL_REPO,
        packaging: Packaging::Archive("idyll-fmt"),
        exe: "idyll-fmt",
        binaries: &["idyll-fmt"],
        requires: None,
        targets: IDYLL_TARGETS,
        published: Published::NotYet {
            meanwhile: Some("`idyll fmt`, which comes with idyll,"),
        },
        bundled: true,
        with: Some(Lang::Idyll),
    },
    // The runtimes, each from the releases of its own repository, as
    // `<name>-<target>.tar.gz` (`.zip` on Windows) holding the executable
    // `<name>`, the release named `nightly <day> <commit>` as Idyll's is.
    // Installed for an Idyll whose `requires` names them, and linked beside
    // it as `idyll.<name>` (see `Manager::ensure_runtimes`).
    Tool {
        lang: Lang::Glade,
        name: "glade",
        kind: Kind::Runtime,
        summary: "a runtime Idyll runs programs on",
        repo: "idyll-org/Glade",
        packaging: Packaging::Archive("glade"),
        exe: "glade",
        binaries: &["glade"],
        requires: None,
        targets: RUNTIME_TARGETS,
        published: Published::Yes,
        bundled: false,
        with: None,
    },
    Tool {
        lang: Lang::Silo,
        name: "silo",
        kind: Kind::Runtime,
        summary: "the native runtime Idyll builds release programs with",
        repo: "idyll-org/Silo",
        packaging: Packaging::Archive("silo"),
        exe: "silo",
        binaries: &["silo"],
        requires: None,
        targets: RUNTIME_TARGETS,
        published: Published::Yes,
        bundled: false,
        with: None,
    },
    Tool {
        lang: Lang::Idyllup,
        name: "idyllup",
        kind: Kind::Installer,
        summary: "this installer; updated on its own",
        repo: crate::REPO,
        packaging: Packaging::Bare("idyllup"),
        exe: "idyllup",
        binaries: &["idyllup"],
        requires: None,
        targets: IDYLLUP_TARGETS,
        published: Published::Yes,
        bundled: false,
        with: None,
    },
];

impl Lang {
    /// Every tool kept as toolchains, in the order they are listed: every
    /// tool but idyllup.
    pub fn all() -> impl Iterator<Item = Lang> {
        TOOLS
            .iter()
            .filter(|t| t.kind != Kind::Installer)
            .map(|t| t.lang)
    }

    /// Every runtime, in the order they are listed.
    pub fn runtimes() -> impl Iterator<Item = Lang> {
        TOOLS
            .iter()
            .filter(|t| t.kind == Kind::Runtime)
            .map(|t| t.lang)
    }

    /// Every tool, idyllup too, in the order they are listed.
    pub fn tools() -> impl Iterator<Item = Lang> {
        TOOLS.iter().map(|t| t.lang)
    }

    /// The tool called `name` on the command line.
    pub fn named(name: &str) -> Option<Lang> {
        TOOLS.iter().find(|t| t.name == name).map(|t| t.lang)
    }

    /// Its row.
    pub fn info(self) -> &'static Tool {
        TOOLS
            .iter()
            .find(|t| t.lang == self)
            .expect("every tool has a row")
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn repo(self) -> &'static str {
        self.info().repo
    }

    pub fn kind(self) -> Kind {
        self.info().kind
    }

    /// Whether it is kept as toolchains: everything but idyllup.
    pub fn has_toolchains(self) -> bool {
        self.kind() != Kind::Installer
    }

    /// What its asset for `target` is called.
    pub fn asset(self, target: &str) -> String {
        match self.info().packaging {
            Packaging::Archive(stem) => format!("{stem}-{target}.{}", crate::archive_ext()),
            Packaging::Bare(stem) if target.contains("-windows-") => {
                let arch = target.split('-').next().unwrap_or(target);
                format!("{stem}-{arch}.exe")
            }
            Packaging::Bare(stem) => format!("{stem}-{target}"),
        }
    }

    /// The file name of the executable that goes on the `PATH`.
    pub fn exe(self) -> String {
        exe(self.info().exe)
    }

    /// Whether it is built for `target`.
    pub fn support(self, target: &str) -> Support {
        self.info()
            .targets
            .iter()
            .find(|(t, _)| *t == target)
            .map(|(_, s)| *s)
            .unwrap_or(Support::Missing("this machine"))
    }

    /// The error for a target it has no build for at all, or `None`.
    pub fn unsupported(self, target: &str) -> Option<String> {
        let Support::Missing(what) = self.support(target) else {
            return None;
        };
        let built: Vec<&str> = self
            .info()
            .targets
            .iter()
            .filter(|(_, s)| !matches!(s, Support::Missing(_)))
            .map(|(t, _)| *t)
            .collect();
        Some(format!(
            "{} is not built for {what} ({target}), so there is nothing to install. \
             It is built for {}",
            self.name(),
            built.join(", ")
        ))
    }

    /// What is said of a tool no release publishes yet: `None` for one
    /// that is published.
    pub fn not_yet(self) -> Option<String> {
        let Published::NotYet { meanwhile } = self.info().published else {
            return None;
        };
        let mut said = format!(
            "{} is not yet available: no release of {} publishes it",
            self.name(),
            self.repo()
        );
        if let Some(m) = meanwhile {
            said.push_str(&format!("; {m} does its work meanwhile"));
        }
        Some(said)
    }

    /// Whether a release that holds `assets` has it for `target`; `None`
    /// where what the release holds is not known.
    pub fn in_release(self, assets: Option<&[String]>, target: &str) -> Option<bool> {
        let asset = self.asset(target);
        assets.map(|all| all.contains(&asset))
    }
}

/// What `idyllup install bundle` installs, in the order it installs them:
/// each language, and after it the tools of its release.
pub fn bundle() -> Vec<Lang> {
    let mut out = Vec::new();
    for lang in Lang::tools().filter(|l| l.info().bundled && l.info().with.is_none()) {
        out.push(lang);
        out.extend(Lang::tools().filter(|t| t.info().bundled && t.info().with == Some(lang)));
    }
    out
}

/// The bundle's tools by name, as help says them: `idyll, idyll-fmt`.
pub fn bundle_names() -> String {
    bundle()
        .iter()
        .map(|l| l.name())
        .collect::<Vec<_>>()
        .join(", ")
}

/// An executable's file name on this system.
pub fn exe(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_found_by_its_name() {
        for lang in Lang::tools() {
            assert_eq!(Lang::named(lang.name()), Some(lang));
        }
        assert_eq!(Lang::named("nightly"), None);
        assert_eq!(Lang::named("stable"), None);
        assert_eq!(Lang::named("bundle"), None);
    }

    #[test]
    fn every_tool_shipped_is_listed_with_where_it_comes_from() {
        let rows: Vec<(&str, &str)> = TOOLS.iter().map(|t| (t.name, t.repo)).collect();
        assert_eq!(
            rows,
            [
                ("idyll", "idyll-org/Idyll"),
                ("idyll-fmt", "idyll-org/Idyll"),
                ("glade", "idyll-org/Glade"),
                ("silo", "idyll-org/Silo"),
                ("idyllup", "idyll-org/Idyllup"),
            ]
        );
        // Names are unique, and each tool's binaries hold its executable.
        for t in TOOLS {
            assert_eq!(TOOLS.iter().filter(|o| o.name == t.name).count(), 1);
            assert!(t.binaries.contains(&t.exe), "{}", t.name);
        }
        // idyllup is the one tool not kept as toolchains.
        let kept: Vec<Lang> = Lang::all().collect();
        assert!(!kept.contains(&Lang::Idyllup));
        assert_eq!(kept.len(), TOOLS.len() - 1);
    }

    #[test]
    fn the_runtimes_are_kept_as_toolchains_and_named_by_requires() {
        assert_eq!(
            Lang::runtimes().collect::<Vec<_>>(),
            [Lang::Glade, Lang::Silo]
        );
        for rt in Lang::runtimes() {
            assert!(rt.has_toolchains());
            assert_eq!(rt.info().requires, None);
            assert!(!rt.info().bundled);
            assert_eq!(rt.exe(), exe(rt.name()));
        }
        assert_eq!(Lang::Idyll.info().requires, Some("requires"));
        assert_eq!(
            Lang::Glade.asset("x86_64-unknown-linux-gnu"),
            format!("glade-x86_64-unknown-linux-gnu.{}", crate::archive_ext())
        );
        assert_eq!(
            Lang::Silo.asset("aarch64-linux-android"),
            format!("silo-aarch64-linux-android.{}", crate::archive_ext())
        );
    }

    #[test]
    fn idyll_is_the_language_of_the_build_tool() {
        assert_eq!(Lang::Idyll.repo(), IDYLL_REPO);
        assert_eq!(Lang::Idyll.exe(), crate::exe_name());
        assert_eq!(
            Lang::Idyll.asset("x86_64-unknown-linux-gnu"),
            format!("idyll-x86_64-unknown-linux-gnu.{}", crate::archive_ext())
        );
    }

    #[test]
    fn each_asset_is_named_as_its_release_names_it() {
        assert_eq!(
            Lang::IdyllFmt.asset("x86_64-unknown-linux-gnu"),
            format!(
                "idyll-fmt-x86_64-unknown-linux-gnu.{}",
                crate::archive_ext()
            )
        );
        // idyllup on its own, as `release.yml` publishes it.
        assert_eq!(
            Lang::Idyllup.asset("x86_64-unknown-linux-gnu"),
            "idyllup-x86_64-unknown-linux-gnu"
        );
        assert_eq!(
            Lang::Idyllup.asset("aarch64-linux-android"),
            "idyllup-aarch64-linux-android"
        );
        assert_eq!(
            Lang::Idyllup.asset("x86_64-pc-windows-msvc"),
            "idyllup-x86_64.exe"
        );
        assert_eq!(
            Lang::Idyllup.asset("aarch64-pc-windows-msvc"),
            "idyllup-aarch64.exe"
        );
    }

    #[test]
    fn a_tool_no_release_publishes_yet_says_so_and_what_does_its_work() {
        let said = Lang::IdyllFmt.not_yet().unwrap();
        assert!(said.contains("not yet available"), "{said}");
        assert!(said.contains(Lang::IdyllFmt.repo()), "{said}");
        assert!(said.contains("`idyll fmt`"));
        // The runtimes are published, each from its own repository.
        for lang in [Lang::Idyll, Lang::Glade, Lang::Silo, Lang::Idyllup] {
            assert_eq!(lang.not_yet(), None);
        }
        let assets = vec![Lang::Idyll.asset("x86_64-unknown-linux-gnu")];
        assert_eq!(
            Lang::IdyllFmt.in_release(Some(&assets), "x86_64-unknown-linux-gnu"),
            Some(false)
        );
        assert_eq!(
            Lang::Idyll.in_release(Some(&assets), "x86_64-unknown-linux-gnu"),
            Some(true)
        );
        assert_eq!(Lang::Idyll.in_release(None, "x"), None);
    }

    #[test]
    fn the_bundle_is_every_language_each_followed_by_the_tools_of_its_release() {
        assert_eq!(bundle(), [Lang::Idyll, Lang::IdyllFmt]);
        assert_eq!(bundle_names(), "idyll, idyll-fmt");
        // A tool comes from its language's repository, so a bundle can take
        // both from one release.
        for lang in bundle() {
            if let Some(with) = lang.info().with {
                assert_eq!(lang.repo(), with.repo(), "{}", lang.name());
            }
        }
    }

    #[test]
    fn idyll_has_no_build_for_arm_windows_and_android_is_experimental() {
        assert_eq!(
            Lang::Idyll.asset("aarch64-apple-darwin"),
            format!("idyll-aarch64-apple-darwin.{}", crate::archive_ext())
        );
        assert_eq!(
            Lang::Idyll.support("x86_64-pc-windows-msvc"),
            Support::Built
        );
        assert_eq!(
            Lang::Idyll.support("x86_64-apple-darwin"),
            Support::Experimental
        );
        let said = Lang::Idyll.unsupported("aarch64-pc-windows-msvc").unwrap();
        assert!(said.contains("ARM Windows"), "{said}");
        // On a phone: installed from a release that has a build for it,
        // rather than refused before a release is looked at.
        assert_eq!(
            Lang::Idyll.support("aarch64-linux-android"),
            Support::Experimental
        );
        assert_eq!(Lang::Idyll.unsupported("aarch64-linux-android"), None);
        assert_eq!(Lang::IdyllFmt.unsupported("aarch64-linux-android"), None);
        assert_eq!(Lang::Idyll.unsupported("x86_64-unknown-linux-gnu"), None);
        assert_eq!(Lang::Idyllup.unsupported("aarch64-linux-android"), None);
        assert_eq!(Lang::Idyllup.unsupported("aarch64-pc-windows-msvc"), None);
    }
}
