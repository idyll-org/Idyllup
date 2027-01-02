//! Toolchains side by side, against releases faked from directories: a
//! scratch home each, and no network.

use super::*;
use crate::release::Release;
use crate::{NIGHTLY_TAG, Scratch, bin_dir, scratch_dir};
use std::cell::RefCell;

pub(crate) const TARGET: &str = "x86_64-unknown-linux-gnu";

/// What a fake idyllup prints as its version follows the last of these in
/// its own file.
const SAYS: &str = "\n#IDYLLUP-FAKE-SAYS#";

/// A program that runs here and answers `--version` with the line after the
/// last [`SAYS`] in its own file, compiled once for every test: a copy with
/// `SAYS` and a version written on its end is a idyllup that runs and says
/// that version, as a release's would. Executables run with bytes added to
/// their end, on every system. Its bytes are kept, and the directory it was
/// built in taken away.
fn runnable() -> &'static [u8] {
    static EXE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    EXE.get_or_init(|| {
        let dir = scratch_dir("idyllup-runnable").unwrap();
        let source = dir.join("says.rs");
        let program = [
            "fn main() {",
            "    let me = std::fs::read(std::env::current_exe().unwrap()).unwrap();",
            "    let says: &[u8] = &[10, 35, 73, 68, 89, 76, 76, 85, 80, 45, 70, 65, 75, 69,",
            "        45, 83, 65, 89, 83, 35];",
            "    if std::env::args().nth(1).as_deref() != Some(\"--version\") { return; }",
            "    let at = (0..me.len().saturating_sub(says.len()))",
            "        .rev()",
            "        .find(|&i| &me[i..i + says.len()] == says);",
            "    let Some(at) = at else { std::process::exit(1) };",
            "    let rest = &me[at + says.len()..];",
            "    let line = rest.split(|b| *b == 10).next().unwrap_or(&[]);",
            "    println!(\"{}\", String::from_utf8_lossy(line));",
            "}",
        ]
        .join("\n");
        assert_eq!(
            SAYS.as_bytes(),
            [
                10, 35, 73, 68, 89, 76, 76, 85, 80, 45, 70, 65, 75, 69, 45, 83, 65, 89, 83, 35
            ]
        );
        std::fs::write(&source, program).unwrap();
        let exe = dir.join(exe("says"));
        let out = std::process::Command::new(std::env::var("RUSTC").unwrap_or("rustc".into()))
            .arg("--edition=2021")
            .arg("-Cdebuginfo=0")
            .arg("-o")
            .arg(&exe)
            .arg(&source)
            .output()
            .expect("rustc runs, to build a fake idyllup");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::read(&exe).unwrap()
    })
}

/// A idyllup that runs and says `said` of its version, at `path`; `build`
/// makes its bytes its own, as two nightlies of one version differ.
pub(crate) fn fake_idyllup(path: &Path, said: &str, build: &str) {
    let mut bytes = runnable().to_vec();
    bytes.extend_from_slice(format!("{SAYS}{said}\n{build}").as_bytes());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    toolchain::make_runnable(path);
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Releases that are directories, as a release's archive would unpack.
#[derive(Default)]
pub(crate) struct Fake {
    dir: Option<Scratch>,
    /// (repo, release, whether it is `/releases/latest`, its files)
    releases: RefCell<Vec<(String, Release, bool, PathBuf)>>,
    fetched: RefCell<Vec<String>>,
    /// Files a release holds beside its language's archive: (repo, tag,
    /// asset, its files), the asset a tool's archive or a file on its own.
    attached: RefCell<Vec<(String, String, String, PathBuf)>>,
    /// What every lookup of a tag answers instead, while it is set: GitHub
    /// refusing, or a release that is not there.
    failing: RefCell<Option<LookupError>>,
}

impl Fake {
    pub(crate) fn new() -> Fake {
        Fake {
            dir: Some(scratch_dir("idyllup-fake").unwrap()),
            ..Fake::default()
        }
    }

    /// Publish a release of `lang`, replacing one with the same tag, as a
    /// moving tag is: its files are made by `make` in a directory of their
    /// own.
    fn publish(
        &self,
        lang: Lang,
        tag: &str,
        name: Option<&str>,
        latest: bool,
        make: impl FnOnce(&Path),
    ) {
        let n = self.releases.borrow().len();
        let files = self.dir.as_ref().unwrap().join(format!("r{n}"));
        std::fs::create_dir_all(&files).unwrap();
        make(&files);
        let mut all = self.releases.borrow_mut();
        all.retain(|(repo, r, _, _)| !(repo == lang.repo() && r.tag == tag));
        self.attached
            .borrow_mut()
            .retain(|(repo, t, _, _)| !(repo == lang.repo() && t == tag));
        if latest {
            for r in all.iter_mut().filter(|r| r.0 == lang.repo()) {
                r.2 = false;
            }
        }
        all.push((
            lang.repo().to_string(),
            Release {
                tag: tag.to_string(),
                name: name.map(str::to_string),
                assets: Some(vec![lang.asset(TARGET)]),
            },
            latest,
            files,
        ));
    }

    pub(crate) fn glade(&self, tag: &str, name: Option<&str>, latest: bool) {
        let said = name.unwrap_or(tag).to_string();
        self.publish(Lang::Glade, tag, name, latest, |d| glade_archive(d, &said));
    }

    /// Have the release `tag` of `lang` hold no build of it for this target:
    /// one published before that build was made.
    pub(crate) fn lacks_build(&self, lang: Lang, tag: &str) {
        let asset = lang.asset(TARGET);
        let mut all = self.releases.borrow_mut();
        let (_, release, _, _) = all
            .iter_mut()
            .find(|(repo, r, _, _)| repo == lang.repo() && r.tag == tag)
            .expect("the release is published already");
        release.assets.as_mut().unwrap().retain(|a| *a != asset);
    }

    /// Publish a release of the runtime `lang`, its executable saying which
    /// release it is.
    pub(crate) fn runtime(&self, lang: Lang, tag: &str, name: Option<&str>, latest: bool) {
        let said = name.unwrap_or(tag).to_string();
        self.publish(lang, tag, name, latest, |d| {
            write(
                &d.join(format!("{}-bundle", lang.name())).join(lang.exe()),
                &format!("{} {said}", lang.name()),
            )
        });
    }

    /// Give the release `tag` of `lang`'s repository `lang`'s asset too,
    /// its files made by `make`: a tool published beside its language.
    pub(crate) fn attach(&self, lang: Lang, tag: &str, make: impl FnOnce(&Path)) {
        self.attach_as(lang, tag, &lang.asset(TARGET), make);
    }

    /// Give the release `tag` of `lang`'s repository the file `asset`, its
    /// files made by `make`: a build for another machine, say. A tool
    /// published in its own repository, as idyllup is, has the release
    /// made for it, where there is none of that tag.
    pub(crate) fn attach_as(&self, lang: Lang, tag: &str, asset: &str, make: impl FnOnce(&Path)) {
        let there = self
            .releases
            .borrow()
            .iter()
            .any(|(repo, r, _, _)| repo == lang.repo() && r.tag == tag);
        if !there && lang.info().with.is_none() {
            let latest = Channel::of_tag(tag).is_none();
            // A moving tag's release is named for its day and commit.
            let name = if latest {
                tag.to_string()
            } else {
                format!(
                    "nightly 2026-11-28 {:07x}",
                    0x1000000 + self.releases.borrow().len()
                )
            };
            if latest {
                for r in self
                    .releases
                    .borrow_mut()
                    .iter_mut()
                    .filter(|r| r.0 == lang.repo())
                {
                    r.2 = false;
                }
            }
            let n = self.releases.borrow().len();
            let files = self.dir.as_ref().unwrap().join(format!("r{n}"));
            std::fs::create_dir_all(&files).unwrap();
            self.releases.borrow_mut().push((
                lang.repo().to_string(),
                Release {
                    tag: tag.to_string(),
                    name: Some(name),
                    assets: Some(Vec::new()),
                },
                latest,
                files,
            ));
        }
        let n = self.attached.borrow().len();
        let files = self.dir.as_ref().unwrap().join(format!("a{n}"));
        std::fs::create_dir_all(&files).unwrap();
        make(&files);
        let asset = asset.to_string();
        let mut all = self.releases.borrow_mut();
        let (_, release, _, _) = all
            .iter_mut()
            .find(|(repo, r, _, _)| repo == lang.repo() && r.tag == tag)
            .expect("a tool is attached to a release published already");
        release
            .assets
            .get_or_insert_with(Vec::new)
            .push(asset.clone());
        self.attached
            .borrow_mut()
            .push((lang.repo().to_string(), tag.to_string(), asset, files));
    }

    /// The release `tag` of idyll holds idyll-fmt, saying `said`.
    pub(crate) fn idyll_fmt(&self, tag: &str, said: &str) {
        let said = said.to_string();
        self.attach(Lang::IdyllFmt, tag, |d| {
            write(&d.join(exe("idyll-fmt")), &format!("idyll-fmt {said}"))
        });
    }

    /// The release `tag` of idyllup holds idyllup on its own: one that runs
    /// and says it is `idyllup <version>`, its bytes its release's own.
    pub(crate) fn idyllup(&self, tag: &str, version: &str) {
        let n = self.attached.borrow().len();
        self.idyllup_saying(tag, &format!("idyllup {version}"), &format!("{tag} {n}"));
    }

    /// The release `tag` of idyllup holds, as its idyllup on its own, a
    /// program that says `said` of its version, its bytes made its own by
    /// `build`.
    pub(crate) fn idyllup_saying(&self, tag: &str, said: &str, build: &str) {
        self.attach(Lang::Idyllup, tag, |d| {
            fake_idyllup(&d.join("idyllup"), said, build)
        });
    }

    /// What was fetched or downloaded, as `<repo> <tag>`.
    pub(crate) fn fetched(&self) -> Vec<String> {
        self.fetched.borrow().clone()
    }

    /// A release of Idyll that is not `/releases/latest`: a prerelease.
    pub(crate) fn idyll_beside_latest(&self, tag: &str, name: &str) {
        let said = name.to_string();
        self.publish(Lang::Idyll, tag, Some(name), false, |d| {
            write(&d.join(exe("idyll")), &format!("idyll {said}"));
        });
    }

    pub(crate) fn idyll(&self, tag: &str, name: &str, requires: Option<&str>) {
        let said = name.to_string();
        let requires = requires.map(str::to_string);
        self.publish(
            Lang::Idyll,
            tag,
            Some(name),
            Channel::of_tag(tag).is_none(),
            |d| {
                write(&d.join(exe("idyll")), &format!("idyll {said}"));
                if let Some(r) = requires {
                    write(&d.join("requires"), &r);
                }
            },
        );
    }
}

impl Releases for Fake {
    fn lookup(&self, repo: &str, tag: Option<&str>) -> Result<Release, LookupError> {
        if let Some(e) = self.failing.borrow().clone() {
            return Err(e);
        }
        self.releases
            .borrow()
            .iter()
            .find(|(r, rel, latest, _)| {
                r == repo
                    && match tag {
                        Some(t) => rel.tag == t,
                        None => *latest,
                    }
            })
            .map(|(_, rel, _, _)| rel.clone())
            .ok_or_else(|| LookupError::Missing(format!("no release {tag:?} of {repo}")))
    }

    fn fetch(
        &self,
        repo: &str,
        tag: &str,
        asset: &str,
        progress: &mut dyn FnMut(Download),
    ) -> Result<Scratch, String> {
        let all = self.releases.borrow();
        let (_, release, _, files) = all
            .iter()
            .find(|(r, rel, _, _)| r == repo && rel.tag == tag)
            .ok_or_else(|| format!("no release {tag} of {repo}"))?;
        // The language's own archive, or a tool's attached beside it.
        let attached = self.attached.borrow();
        let files = if asset
            == Lang::all()
                .find(|l| l.repo() == repo)
                .unwrap()
                .asset(TARGET)
        {
            files
        } else {
            &attached
                .iter()
                .find(|(r, t, a, _)| r == repo && t == tag && a == asset)
                .ok_or_else(|| format!("the {tag} release of {repo} holds no {asset}"))?
                .3
        };
        assert!(release.may_have(asset), "{asset} fetched, not listed");
        self.fetched.borrow_mut().push(format!("{repo} {tag}"));
        progress(Download::Started(Some(100)));
        progress(Download::Got(50));
        let into = scratch_dir("idyllup-fetched").unwrap();
        toolchain::copy_dir(files, &into)?;
        progress(Download::Finished(100));
        Ok(into)
    }

    fn download(
        &self,
        repo: &str,
        tag: &str,
        asset: &str,
        progress: &mut dyn FnMut(Download),
    ) -> Result<(Scratch, PathBuf), String> {
        self.download_attached(repo, tag, asset, progress)
    }
}

impl Fake {
    /// A file on its own attached to a release, as `Releases::download`
    /// answers it.
    fn download_attached(
        &self,
        repo: &str,
        tag: &str,
        asset: &str,
        progress: &mut dyn FnMut(Download),
    ) -> Result<(Scratch, PathBuf), String> {
        let attached = self.attached.borrow();
        let (_, _, _, files) = attached
            .iter()
            .find(|(r, t, a, _)| r == repo && t == tag && a == asset)
            .ok_or_else(|| format!("the {tag} release of {repo} holds no {asset}"))?;
        self.fetched.borrow_mut().push(format!("{repo} {tag}"));
        progress(Download::Started(Some(10)));
        let into = scratch_dir("idyllup-downloaded").unwrap();
        let file = into.join(asset);
        let only = std::fs::read_dir(files).unwrap().next().unwrap().unwrap();
        std::fs::copy(only.path(), &file).unwrap();
        progress(Download::Finished(10));
        Ok((into, file))
    }
}

/// A runtime release's archive, its executable saying which release it is.
fn glade_archive(dir: &Path, said: &str) {
    write(
        &dir.join("glade-bundle").join(exe("glade")),
        &format!("glade {said}"),
    );
}

/// A home, and a manager of it whose notes are kept.
struct Home {
    home: Scratch,
    notes: Vec<Note>,
}

impl Home {
    fn new(which: &str) -> Home {
        Home {
            home: scratch_dir(&format!("idyllup-home-{which}")).unwrap(),
            notes: Vec::new(),
        }
    }

    fn run<T>(&mut self, fake: &Fake, f: impl FnOnce(&mut Manager) -> T) -> T {
        let home = self.home.to_path_buf();
        let notes = &mut self.notes;
        let mut say = |n: Note| notes.push(n);
        let mut m = Manager::new(home, TARGET, fake, &mut say);
        f(&mut m)
    }

    fn install(
        &mut self,
        fake: &Fake,
        lang: Lang,
        wanted: Option<&str>,
    ) -> Result<Outcome, String> {
        let req = Request {
            wanted: wanted.map(str::to_string),
            ..Request::new(lang)
        };
        self.run(fake, |m| m.install(&req))
    }

    fn update(&mut self, fake: &Fake, lang: Lang) -> Result<Outcome, String> {
        let req = Request {
            updating: true,
            ..Request::new(lang)
        };
        self.run(fake, |m| m.install(&req))
    }

    fn bin(&self) -> PathBuf {
        bin_dir(&self.home)
    }

    fn names(&self, lang: Lang) -> Vec<String> {
        installed(&self.home, lang)
            .into_iter()
            .map(|b| b.name)
            .collect()
    }

    fn default_name(&self, lang: Lang) -> Option<String> {
        default_build(&self.home, lang).map(|b| b.name)
    }

    fn said(&self) -> String {
        self.notes
            .iter()
            .filter_map(|n| match n {
                Note::Info(s) | Note::Warn(s) => Some(s.as_str()),
                Note::Download(..) | Note::Installed { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

const NIGHTLY_A: &str = "nightly 2026-11-28 84c9bd8";
const NIGHTLY_B: &str = "nightly 2026-11-29 0adc4ed";
const EDGE_A: &str = "nightly 2026-12-12 8e4f814";
const EDGE_B: &str = "nightly 2026-12-14 9fc9b24";

#[test]
fn toolchains_are_named_for_what_they_were_built_from() {
    assert_eq!(toolchain_name("v0.4.0", Some("v0.4.0")), "stable-0.4.0");
    assert_eq!(toolchain_name("v0.4.0", None), "stable-0.4.0");
    assert_eq!(
        toolchain_name("nightly", Some(NIGHTLY_A)),
        "nightly-2026-11-28-84c9bd8"
    );
    assert_eq!(
        toolchain_name(
            "v0.1.0-alpha",
            Some("stable 0.1.0-alpha 2026-11-30 0adc4ed")
        ),
        "stable-0.1.0-alpha-2026-11-30-0adc4ed"
    );
    assert_eq!(
        toolchain_name("gladeboot-v0.1.0-pre.4", Some("GladeBoot 0.1.0-pre.4")),
        "gladeboot-v0.1.0-pre.4"
    );
    let d = dated("stable 0.1.0-alpha 2026-11-30 0adc4ed").unwrap();
    assert_eq!(
        (d.channel, d.version, d.date, d.commit),
        ("stable", Some("0.1.0-alpha"), "2026-11-30", "0adc4ed")
    );
    assert_eq!(dated("Glade 0.4.0"), None);
    assert_eq!(dated("nightly someday 84c9bd8"), None);
    // An edge build's release is named as a nightly's is; its tag says it
    // is the edge.
    assert_eq!(
        toolchain_name("edge", Some(EDGE_A)),
        "edge-2026-12-12-8e4f814"
    );
    assert_eq!(shown_name("edge", EDGE_A), "edge 2026-12-12 8e4f814");
    assert_eq!(shown_name("nightly", NIGHTLY_A), NIGHTLY_A);
    for bad in [
        "", "..", "a/b", ".hidden", "default", "channel", "a b", "edge", "Edge",
    ] {
        assert!(!valid_name(bad), "{bad:?}");
    }
}

#[test]
fn installing_another_keeps_the_first_beside_it_and_default_goes_back() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    let mut h = Home::new("side");
    h.install(&fake, Lang::Glade, None).unwrap();
    let out = h.install(&fake, Lang::Glade, Some("nightly")).unwrap();
    assert_eq!(out.build.name, "nightly-2026-11-28-84c9bd8");
    assert_eq!(
        h.names(Lang::Glade),
        ["nightly-2026-11-28-84c9bd8", "stable-0.4.0"]
    );
    assert_eq!(
        h.default_name(Lang::Glade).unwrap(),
        "nightly-2026-11-28-84c9bd8"
    );
    assert_eq!(
        read(&h.bin().join(exe("glade"))),
        format!("glade {NIGHTLY_A}")
    );
    // As before, installing a channel follows it.
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Nightly);

    // A channel as the default: the newest of it installed, with nothing
    // downloaded.
    let before = fake.fetched.borrow().len();
    let made = h
        .run(&fake, |m| m.set_default(Lang::Glade, "stable"))
        .unwrap();
    assert_eq!(made.unwrap().name, "stable-0.4.0");
    assert_eq!(fake.fetched.borrow().len(), before);
    assert_eq!(read(&h.bin().join(exe("glade"))), "glade v0.4.0");
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Stable);

    // And by name.
    h.run(&fake, |m| {
        m.set_default(Lang::Glade, "nightly-2026-11-28-84c9bd8")
    })
    .unwrap();
    assert_eq!(
        read(&h.bin().join(exe("glade"))),
        format!("glade {NIGHTLY_A}")
    );
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Nightly);
    let err = h
        .run(&fake, |m| m.set_default(Lang::Glade, "stable-9.9.9"))
        .unwrap_err();
    assert!(
        err.contains("there are nightly-2026-11-28-84c9bd8, stable-0.4.0"),
        "{err}"
    );
}

#[test]
fn a_channel_with_nothing_installed_is_followed_as_before() {
    let fake = Fake::new();
    let mut h = Home::new("follow");
    let made = h
        .run(&fake, |m| m.set_default(Lang::Idyll, "nightly"))
        .unwrap();
    assert_eq!(made, None);
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
    assert!(
        h.said()
            .contains("`idyllup update` installs its newest build")
    );
}

#[test]
fn a_nightly_is_unchanged_by_its_commit_and_an_update_replaces_it() {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    let mut h = Home::new("nightly");
    h.install(&fake, Lang::Glade, Some("nightly")).unwrap();

    let again = h.update(&fake, Lang::Glade).unwrap();
    assert!(!again.changed, "the same commit was installed again");
    assert_eq!(fake.fetched.borrow().len(), 1);

    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_B), false);
    let out = h.update(&fake, Lang::Glade).unwrap();
    assert!(out.changed);
    assert_eq!(out.removed, ["nightly-2026-11-28-84c9bd8"]);
    assert_eq!(h.names(Lang::Glade), ["nightly-2026-11-29-0adc4ed"]);
    assert_eq!(
        read(&h.bin().join(exe("glade"))),
        format!("glade {NIGHTLY_B}")
    );
}

#[test]
fn an_edge_build_is_named_shown_and_followed_as_the_edge_and_not_a_nightly() {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.glade(crate::EDGE_TAG, Some(EDGE_A), false);
    let mut h = Home::new("edge");
    let out = h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    assert!(out.changed && out.build.default);
    assert_eq!(out.build.name, "edge-2026-12-12-8e4f814");
    assert_eq!(out.build.channel(), Some(Channel::Edge));
    assert_eq!(out.build.describe(), "edge 2026-12-12 8e4f814");
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Edge);
    assert!(h.said().contains("latest edge build is"), "{}", h.said());

    // An update follows the edge: not the nightly, newer or not.
    fake.glade(NIGHTLY_TAG, Some("nightly 2026-12-13 39d7f43"), false);
    let again = h.update(&fake, Lang::Glade).unwrap();
    assert!(!again.changed, "the same edge build was installed again");
    assert_eq!(fake.fetched(), ["idyll-org/Glade edge"]);

    // And brings the next edge build when the tag moves.
    fake.glade(crate::EDGE_TAG, Some(EDGE_B), false);
    let out = h.update(&fake, Lang::Glade).unwrap();
    assert!(out.changed);
    assert_eq!(out.removed, ["edge-2026-12-12-8e4f814"]);
    assert_eq!(h.names(Lang::Glade), ["edge-2026-12-14-9fc9b24"]);
    assert_eq!(read(&h.bin().join(exe("glade"))), format!("glade {EDGE_B}"));

    // `install nightly` goes back, keeping the edge build beside it.
    let out = h.install(&fake, Lang::Glade, Some("nightly")).unwrap();
    assert_eq!(out.build.name, "nightly-2026-12-13-39d7f43");
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Nightly);
    assert_eq!(
        h.names(Lang::Glade),
        ["edge-2026-12-14-9fc9b24", "nightly-2026-12-13-39d7f43"]
    );

    // `default edge` makes the edge build installed the default again.
    let made = h
        .run(&fake, |m| m.set_default(Lang::Glade, "edge"))
        .unwrap()
        .unwrap();
    assert_eq!(made.name, "edge-2026-12-14-9fc9b24");
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Edge);
}

/// The tag the newest edge build for this target is kept under.
fn edge_here() -> String {
    Channel::Edge.target_tag(TARGET).unwrap()
}

#[test]
fn an_edge_with_no_build_here_yet_gives_the_newest_edge_that_has_one() {
    let fake = Fake::new();
    fake.glade(crate::EDGE_TAG, Some(EDGE_B), false);
    fake.lacks_build(Lang::Glade, crate::EDGE_TAG);
    fake.glade(&edge_here(), Some(EDGE_A), false);
    let mut h = Home::new("edge-kept");
    let out = h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    // It is an edge build as any other, but for where it was fetched from.
    assert_eq!(out.build.name, "edge-2026-12-12-8e4f814");
    assert_eq!(out.build.channel(), Some(Channel::Edge));
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Edge);
    assert_eq!(fake.fetched(), [format!("idyll-org/Glade {}", edge_here())]);
    let said = h.said();
    assert!(
        said.contains(&format!("it has no build for {TARGET} yet")),
        "{said}"
    );

    // Nothing newer for this target: unchanged, and nothing fetched.
    let out = h.update(&fake, Lang::Glade).unwrap();
    assert!(!out.changed);
    assert_eq!(fake.fetched().len(), 1);

    // The build comes, to both: the edge's own release is what is used.
    fake.glade(&edge_here(), Some(EDGE_B), false);
    fake.glade(crate::EDGE_TAG, Some(EDGE_B), false);
    let out = h.update(&fake, Lang::Glade).unwrap();
    assert!(out.changed);
    assert_eq!(h.names(Lang::Glade), ["edge-2026-12-14-9fc9b24"]);
    assert_eq!(fake.fetched()[1], "idyll-org/Glade edge");
}

#[test]
fn a_build_kept_for_here_is_the_edges_own_once_that_has_it() {
    let fake = Fake::new();
    fake.glade(crate::EDGE_TAG, Some(EDGE_A), false);
    fake.lacks_build(Lang::Glade, crate::EDGE_TAG);
    fake.glade(&edge_here(), Some(EDGE_A), false);
    let mut h = Home::new("edge-kept-same");
    h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    // The same commit, now in the edge release too: not installed again.
    fake.glade(crate::EDGE_TAG, Some(EDGE_A), false);
    assert!(!h.update(&fake, Lang::Glade).unwrap().changed);
    assert_eq!(fake.fetched().len(), 1);
}

#[test]
fn an_update_never_goes_back_to_an_older_build_kept_for_here() {
    let fake = Fake::new();
    fake.glade(crate::EDGE_TAG, Some(EDGE_B), false);
    let mut h = Home::new("edge-kept-older");
    h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    fake.glade(crate::EDGE_TAG, Some("nightly 2026-12-15 1234abc"), false);
    fake.lacks_build(Lang::Glade, crate::EDGE_TAG);
    fake.glade(&edge_here(), Some(EDGE_A), false);
    let out = h.update(&fake, Lang::Glade).unwrap();
    assert!(!out.changed);
    assert_eq!(h.names(Lang::Glade), ["edge-2026-12-14-9fc9b24"]);
    assert_eq!(fake.fetched().len(), 1);
    assert!(h.said().contains("is kept"), "{}", h.said());

    // Asked for in so many words, the edge is installed all the same.
    let out = h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    assert_eq!(out.build.name, "edge-2026-12-12-8e4f814");
}

#[test]
fn an_update_to_an_edge_with_no_build_here_keeps_what_is_installed() {
    let fake = Fake::new();
    fake.glade(crate::EDGE_TAG, Some(EDGE_A), false);
    let mut h = Home::new("edge-none-kept");
    h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    fake.glade(crate::EDGE_TAG, Some(EDGE_B), false);
    fake.lacks_build(Lang::Glade, crate::EDGE_TAG);
    let out = h.update(&fake, Lang::Glade).unwrap();
    assert!(!out.changed);
    assert_eq!(h.names(Lang::Glade), ["edge-2026-12-12-8e4f814"]);
    let said = h.said();
    assert!(
        said.contains("glade edge-2026-12-12-8e4f814 is kept"),
        "{said}"
    );

    // With no edge build installed there is nothing to keep, and it says so.
    let mut h = Home::new("edge-none-at-all");
    let e = h.install(&fake, Lang::Glade, Some("edge")).unwrap_err();
    assert!(e.contains("has no build for"), "{e}");
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    h.install(&fake, Lang::Glade, Some("nightly")).unwrap();
    set_channel(&h.home, Lang::Glade, Channel::Edge).unwrap();
    assert!(!h.update(&fake, Lang::Glade).unwrap().changed);
    assert_eq!(h.names(Lang::Glade), ["nightly-2026-11-28-84c9bd8"]);
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Edge);
}

#[test]
fn an_edge_build_an_earlier_idyllup_named_a_nightly_is_renamed() {
    let fake = Fake::new();
    fake.glade(crate::EDGE_TAG, Some(EDGE_A), false);
    let mut h = Home::new("edge-misnamed");
    h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    // A idyllup that knew no edge named it for its release's name alone.
    let lang = lang_dir(&h.home, Lang::Glade);
    std::fs::rename(
        lang.join("edge-2026-12-12-8e4f814"),
        lang.join("nightly-2026-12-12-8e4f814"),
    )
    .unwrap();
    std::fs::write(lang.join("default"), "nightly-2026-12-12-8e4f814\n").unwrap();
    assert_eq!(h.names(Lang::Glade), ["nightly-2026-12-12-8e4f814"]);

    // Anything that changes the home renames it first.
    let made = h
        .run(&fake, |m| m.set_default(Lang::Glade, "edge"))
        .unwrap();
    assert_eq!(made.unwrap().name, "edge-2026-12-12-8e4f814");
    assert!(!lang.join("nightly-2026-12-12-8e4f814").exists());
    assert!(
        h.said().contains(
            "renamed glade toolchain `nightly-2026-12-12-8e4f814` edge-2026-12-12-8e4f814, \
             as it is an edge build"
        ),
        "{}",
        h.said()
    );
    assert_eq!(
        h.default_name(Lang::Glade).unwrap(),
        "edge-2026-12-12-8e4f814"
    );
    // And an update finds it unchanged, rather than installing it again.
    let again = h.update(&fake, Lang::Glade).unwrap();
    assert!(!again.changed);
    assert_eq!(fake.fetched().len(), 1);
}

#[test]
fn an_idyll_edge_build_runs_on_a_glade_edge_build() {
    let fake = Fake::new();
    fake.glade(crate::EDGE_TAG, Some(EDGE_A), false);
    fake.idyll(crate::EDGE_TAG, EDGE_B, Some("glade nightly 2026-11-27\n"));
    let mut h = Home::new("idyll-edge");
    h.install(&fake, Lang::Glade, Some("edge")).unwrap();
    let out = h.install(&fake, Lang::Idyll, Some("edge")).unwrap();
    assert_eq!(out.build.name, "edge-2026-12-14-9fc9b24");
    assert!(out.also.is_empty(), "no other glade was needed");
    assert_eq!(h.names(Lang::Glade), ["edge-2026-12-12-8e4f814"]);
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Edge);
    assert_eq!(read(&h.bin().join(exe("idyll"))), format!("idyll {EDGE_B}"));
}

#[test]
fn idyll_with_no_glade_at_all_brings_a_nightly_one_as_the_default() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27\n"),
    );
    let mut h = Home::new("idyll-bare");
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    assert_eq!(out.build.name, "nightly-2026-11-30-1234abc");
    assert_eq!(out.also.len(), 1);
    assert_eq!(out.also[0].name, "nightly-2026-11-28-84c9bd8");
    assert_eq!(
        h.default_name(Lang::Glade).unwrap(),
        "nightly-2026-11-28-84c9bd8"
    );
    // There was no glade, so this one follows the channel that met it.
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Nightly);
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);

    let bin = h.bin();
    assert_eq!(
        read(&bin.join(exe("idyll"))),
        "idyll nightly 2026-11-30 1234abc"
    );
    let link = read(&bin.join("idyll.glade"));
    let first = link.lines().next().unwrap();
    assert_eq!(Path::new(first), absolute(&bin.join(exe("glade"))));
    assert!(Path::new(first).is_absolute());
    assert!(link.lines().nth(1).unwrap().starts_with('#'), "{link}");
    let kept = toolchain_dir(&h.home, Lang::Idyll, "nightly-2026-11-30-1234abc");
    assert_eq!(read(&kept.join("idyll.glade")), link);
    assert_eq!(read(&kept.join("requires")), "glade nightly 2026-11-27\n");
    assert!(!bin.join("requires").exists());
}

#[test]
fn idyll_does_not_take_the_place_of_the_glade_a_person_chose() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade 0.5.0\nglade nightly 2026-11-27\n"),
    );
    let mut h = Home::new("idyll-beside");
    h.install(&fake, Lang::Glade, None).unwrap();
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();

    // The stable 0.4.0 the person had stays the default, and on stable.
    assert_eq!(h.default_name(Lang::Glade).unwrap(), "stable-0.4.0");
    assert_eq!(read(&h.bin().join(exe("glade"))), "glade v0.4.0");
    assert_eq!(channel(&h.home, Lang::Glade), Channel::Stable);
    assert!(h.said().contains("which stays the default"), "{}", h.said());
    // And Idyll is pointed at the nightly installed for it.
    let nightly = toolchain_dir(&h.home, Lang::Glade, "nightly-2026-11-28-84c9bd8");
    assert_eq!(
        linked_runtime(&h.bin(), Lang::Idyll, Lang::Glade).unwrap(),
        absolute(&nightly.join(exe("glade")))
    );

    // Until the default meets it: then the one in bin.
    h.run(&fake, |m| m.set_default(Lang::Glade, "nightly"))
        .unwrap();
    assert_eq!(
        linked_runtime(&h.bin(), Lang::Idyll, Lang::Glade).unwrap(),
        absolute(&h.bin().join(exe("glade")))
    );

    // A second idyll install finds the glade it needs already here.
    let fetched = fake.fetched.borrow().len();
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    assert!(!out.changed);
    assert_eq!(fake.fetched.borrow().len(), fetched);
}

#[test]
fn idyll_that_no_glade_release_meets_installs_nothing() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        Some("glade 0.5.0\n"),
    );
    let mut h = Home::new("idyll-unmet");
    let err = h.install(&fake, Lang::Idyll, None).unwrap_err();
    assert!(err.contains("needs glade 0.5.0"), "{err}");
    assert!(err.contains("the newest stable glade is 0.4.0"), "{err}");
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(h.names(Lang::Glade).is_empty());
    let left: Vec<_> = std::fs::read_dir(lang_dir(&h.home, Lang::Idyll))
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "left behind: {left:?}");
    assert!(!h.bin().join(exe("idyll")).exists());
}

#[test]
fn idyll_stable_is_unchanged_by_its_commit_not_its_version() {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27"),
    );
    let mut h = Home::new("idyll-stable");
    h.install(&fake, Lang::Idyll, None).unwrap();
    assert!(!h.update(&fake, Lang::Idyll).unwrap().changed);
    // The tag moves to another commit, the version the same.
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-12-02 5678def",
        Some("glade nightly 2026-11-27"),
    );
    let out = h.update(&fake, Lang::Idyll).unwrap();
    assert!(out.changed);
    assert_eq!(out.build.name, "stable-0.1.0-alpha-2026-12-02-5678def");
    assert_eq!(out.removed, ["stable-0.1.0-alpha-2026-11-30-1234abc"]);
}

#[test]
fn idyll_is_not_built_for_arm_windows_or_android_and_an_experimental_gap_is_explained() {
    let fake = Fake::new();
    let home = scratch_dir("idyllup-home-targets").unwrap();
    let mut say = |_: Note| {};
    let mut m = Manager::new(
        home.to_path_buf(),
        "aarch64-pc-windows-msvc",
        &fake,
        &mut say,
    );
    let err = m.install(&Request::new(Lang::Idyll)).unwrap_err();
    assert!(err.contains("ARM Windows"), "{err}");

    // A release without the experimental build.
    fake.publish(
        Lang::Idyll,
        NIGHTLY_TAG,
        Some("nightly 2026-11-30 1234abc"),
        false,
        |_| {},
    );
    let mut say = |_: Note| {};
    let mut m = Manager::new(home.to_path_buf(), "x86_64-apple-darwin", &fake, &mut say);
    let err = m
        .install(&Request {
            wanted: Some("nightly".into()),
            ..Request::new(Lang::Idyll)
        })
        .unwrap_err();
    assert!(
        err.contains("has no build for x86_64-apple-darwin"),
        "{err}"
    );
    assert!(err.contains("experimental"), "{err}");
}

#[test]
fn remove_takes_away_what_is_not_needed_and_refuses_what_is() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27"),
    );
    let mut h = Home::new("remove");
    h.install(&fake, Lang::Glade, None).unwrap();
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();

    let err = h
        .run(&fake, |m| {
            m.remove(Lang::Glade, "nightly-2026-11-28-84c9bd8", false)
        })
        .unwrap_err();
    assert!(
        err.contains("idyll nightly-2026-11-30-1234abc needs"),
        "{err}"
    );
    let err = h
        .run(&fake, |m| m.remove(Lang::Glade, "../bin", false))
        .unwrap_err();
    assert!(err.contains("no glade toolchain called"), "{err}");
    assert!(h.bin().join(exe("glade")).exists());

    // Forced, Idyll is told there is no glade for it.
    h.run(&fake, |m| {
        m.remove(Lang::Glade, "nightly-2026-11-28-84c9bd8", true)
    })
    .unwrap();
    assert_eq!(h.names(Lang::Glade), ["stable-0.4.0"]);
    assert!(
        h.said().contains("which no installed glade is"),
        "{}",
        h.said()
    );

    // Idyll's default goes, and out of bin with it.
    h.run(&fake, |m| {
        m.remove(Lang::Idyll, "nightly-2026-11-30-1234abc", false)
    })
    .unwrap();
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(!h.bin().join(exe("idyll")).exists());
    assert!(!h.bin().join("idyll.glade").exists());
    assert!(h.bin().join(exe("glade")).exists());
}

#[test]
fn a_local_install_is_local_and_the_default() {
    let fake = Fake::new();
    let mut h = Home::new("local");
    let from = scratch_dir("idyllup-from").unwrap();
    write(&from.join(exe("glade")), "glade local");
    write(&from.join(crate::up_name()), "idyllup local");
    let req = Request {
        from: Some(from.to_path_buf()),
        ..Request::new(Lang::Glade)
    };
    let out = h.run(&fake, |m| m.install(&req)).unwrap();
    assert_eq!(out.build.name, "local");
    // A toolchain's directory holds no idyllup, which is not put in bin.
    assert!(!out.idyllup);
    let record = default_build(&h.home, Lang::Glade).unwrap().record;
    assert_eq!(record.unwrap().provenance, Provenance::Local);
    assert_eq!(read(&h.bin().join(exe("glade"))), "glade local");
    assert!(!h.bin().join(crate::up_name()).exists());
    assert!(fake.fetched.borrow().is_empty());
    // The caller's directory is left as it was.
    assert!(from.join(exe("glade")).is_file());
}

#[test]
fn a_name_a_file_system_takes_for_something_else_is_no_toolchains() {
    for good in [
        "stable-0.4.0",
        "nightly-2026-11-28-84c9bd8",
        "local",
        "legacy-nightly",
        "console",
        "com10",
        "auxiliary-1",
    ] {
        assert!(valid_name(good), "{good:?}");
    }
    for bad in [
        "CON",
        "con",
        "nul.txt",
        "Aux.tar.gz",
        "PRN",
        "COM1",
        "com9.x",
        "LPT3",
        "lpt1.old",
        "trailing.",
        "Default",
        "CHANNEL",
        "Toolchain",
        "nightly",
        "Stable",
        "stable-0.4.0.old",
        ".stable-0.4.0.old-0123",
        ".hidden",
    ] {
        assert!(!valid_name(bad), "{bad:?}");
    }
}

#[test]
fn what_was_put_aside_to_be_removed_is_never_a_toolchain_and_goes_later() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("aside");
    h.install(&fake, Lang::Glade, None).unwrap();
    let dir = lang_dir(&h.home, Lang::Glade);
    // What a delete that failed leaves: a idyllup before this one's
    // `<name>.old`, and this one's hidden name.
    let hidden = ".stable-0.3.0.old-0123456789abcdef0123456789abcdef";
    for left in ["stable-0.4.0.old", hidden] {
        write(&dir.join(left).join(exe("glade")), "glade left");
        write(&dir.join(left).join(crate::RECORD), "release v0.4.0\n");
    }
    // And what is only like it, which is not idyllup's to take.
    for mine in [".stable-0.3.0.old-mine", ".notes.old", "CON.old"] {
        write(&dir.join(mine).join("data"), "mine");
    }
    assert_eq!(h.names(Lang::Glade), ["stable-0.4.0"]);
    // Nor picked as a channel's newest.
    let made = h
        .run(&fake, |m| m.set_default(Lang::Glade, "stable"))
        .unwrap();
    assert_eq!(made.unwrap().name, "stable-0.4.0");
    // The next run that changes anything removes them, as nothing holds
    // them now.
    assert!(!dir.join("stable-0.4.0.old").exists());
    assert!(!dir.join(hidden).exists());
    for mine in [".stable-0.3.0.old-mine", ".notes.old", "CON.old"] {
        assert!(dir.join(mine).join("data").is_file(), "{mine} was taken");
    }

    // Taking a toolchain away leaves nothing of it that could be taken for
    // a toolchain.
    let mut h = Home::new("aside-remove");
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    h.install(&fake, Lang::Glade, Some("nightly")).unwrap();
    h.install(&fake, Lang::Glade, Some("0.4.0")).unwrap();
    h.run(&fake, |m| {
        m.remove(Lang::Glade, "nightly-2026-11-28-84c9bd8", false)
    })
    .unwrap();
    let left: Vec<String> = std::fs::read_dir(lang_dir(&h.home, Lang::Glade))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        left.iter()
            .all(|n| n == "stable-0.4.0" || n == "default" || n == "channel"),
        "{left:?}"
    );
}

#[test]
fn the_newest_of_builds_alike_is_the_same_whatever_order_they_come_in() {
    let build = |name: &str| Build {
        lang: Lang::Glade,
        name: name.to_string(),
        record: Some(Record {
            provenance: Provenance::Release("v0.4.0".into()),
            name: None,
        }),
        dir: None,
        default: false,
    };
    let a = build("stable-0.4.0");
    let b = build("stable-0.4.0-copy");
    assert_eq!(newest([&a, &b].into_iter()).unwrap().name, b.name);
    assert_eq!(newest([&b, &a].into_iter()).unwrap().name, b.name);
}

#[cfg(unix)]
#[test]
fn a_toolchain_whose_files_cannot_all_be_deleted_is_said_to_be_left() {
    use std::os::unix::fs::PermissionsExt;
    let fake = Fake::new();
    fake.idyll(NIGHTLY_TAG, "nightly 2026-11-30 1234abc", None);
    let mut h = Home::new("busy");
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    // A directory whose entries cannot be deleted stands for a program that
    // is running on Windows.
    let dir = toolchain_dir(&h.home, Lang::Idyll, "nightly-2026-11-30-1234abc");
    write(&dir.join("held/file"), "x");
    std::fs::set_permissions(dir.join("held"), std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::remove_file(dir.join("held/file")).is_ok() {
        crate::skipped("no permission stops what runs as root");
        return;
    }
    h.run(&fake, |m| {
        m.remove(Lang::Idyll, "nightly-2026-11-30-1234abc", false)
    })
    .unwrap();
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(h.said().contains("still running"), "{}", h.said());
    assert!(!h.said().contains("removed idyll"), "{}", h.said());
    // What is left is hidden, and goes once it can.
    let lang = lang_dir(&h.home, Lang::Idyll);
    let aside: Vec<PathBuf> = std::fs::read_dir(&lang)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with('.'))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    std::fs::set_permissions(
        aside[0].join("held"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    h.run(&fake, |m| m.set_default(Lang::Idyll, "nightly"))
        .unwrap();
    assert!(!aside[0].exists());
}

#[test]
fn making_an_installed_glade_the_default_writes_idylls_link_again() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27\n"),
    );
    let mut h = Home::new("relink-installed");
    h.install(&fake, Lang::Glade, None).unwrap();
    h.install(&fake, Lang::Glade, Some("nightly")).unwrap();
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    // The default is the nightly, which meets Idyll: the one in bin.
    assert_eq!(
        linked_runtime(&h.bin(), Lang::Idyll, Lang::Glade).unwrap(),
        absolute(&h.bin().join(exe("glade")))
    );
    // `install 0.4.0` finds it installed already, and makes it the
    // default -- which does not meet Idyll, so Idyll is pointed at the
    // nightly kept under toolchains/.
    let out = h.install(&fake, Lang::Glade, Some("0.4.0")).unwrap();
    assert!(out.changed && out.build.default);
    assert_eq!(read(&h.bin().join(exe("glade"))), "glade v0.4.0");
    let nightly = toolchain_dir(&h.home, Lang::Glade, "nightly-2026-11-28-84c9bd8");
    let want = absolute(&nightly.join(exe("glade")));
    assert_eq!(
        linked_runtime(&h.bin(), Lang::Idyll, Lang::Glade).unwrap(),
        want
    );
    let kept = toolchain_dir(&h.home, Lang::Idyll, "nightly-2026-11-30-1234abc");
    assert_eq!(
        linked_runtime(&kept, Lang::Idyll, Lang::Glade).unwrap(),
        want
    );
}

#[test]
fn an_update_still_replaces_a_glade_only_in_bin_that_nothing_needs() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("legacy-unneeded");
    write(&h.bin().join(exe("glade")), "glade old");
    h.update(&fake, Lang::Glade).unwrap();
    assert_eq!(h.names(Lang::Glade), ["stable-0.4.0"]);
}

#[test]
fn a_moving_tag_github_will_not_say_is_not_unchanged() {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27"),
    );
    let mut h = Home::new("lookup-failed");
    h.install(&fake, Lang::Idyll, Some("0.1.0-alpha")).unwrap();
    h.install(&fake, Lang::Glade, Some("0.4.0")).unwrap();
    let fetched = fake.fetched.borrow().len();

    // GitHub's rate limit: whether the tag moved is not known.
    let limit = "GitHub refused to say (403): most likely its rate limit; set GITHUB_TOKEN";
    *fake.failing.borrow_mut() = Some(LookupError::Failed(limit.into()));
    let err = h
        .install(&fake, Lang::Idyll, Some("0.1.0-alpha"))
        .unwrap_err();
    assert!(err.contains("could not tell whether"), "{err}");
    assert!(err.contains(limit), "{err}");
    assert_eq!(fake.fetched.borrow().len(), fetched);
    // A tag that does not move is the same build all the same.
    let out = h.install(&fake, Lang::Glade, Some("0.4.0")).unwrap();
    assert!(!out.changed);

    // A tag GitHub says is not there is said to be not there.
    *fake.failing.borrow_mut() = Some(LookupError::Missing(
        "idyll-org/Idyll has published no release tagged v9.9.9".into(),
    ));
    let err = h.install(&fake, Lang::Idyll, Some("9.9.9")).unwrap_err();
    assert!(
        err.contains("has published no release tagged v9.9.9"),
        "{err}"
    );
    assert_eq!(fake.fetched.borrow().len(), fetched);

    // A lookup stopped part way (`idyllup tui`) stops the install: it is
    // not a reason to go on and download the tag regardless.
    *fake.failing.borrow_mut() = Some(LookupError::Stopped);
    let err = h.install(&fake, Lang::Glade, Some("0.3.0")).unwrap_err();
    assert_eq!(err, "stopped");
    assert_eq!(fake.fetched.borrow().len(), fetched);
}

#[test]
fn a_release_with_no_name_is_not_the_same_as_a_build_installed_by_its_commit() {
    let have = Build::of_release(
        Lang::Idyll,
        &Release {
            tag: "v0.1.0-alpha".into(),
            name: Some("stable 0.1.0-alpha 2026-11-30 1234abc".into()),
            assets: None,
        },
    );
    assert!(!have.is(&Release::tagged("v0.1.0-alpha")));
    let nightly = Build::of_release(Lang::Idyll, &Release::tagged(NIGHTLY_TAG));
    assert!(!nightly.is(&Release::tagged(NIGHTLY_TAG)));
    let fixed = Build::of_release(Lang::Idyll, &Release::tagged("v0.1.0"));
    assert!(fixed.is(&Release::tagged("v0.1.0")));
}

#[test]
fn a_requires_file_in_utf16_is_refused_and_one_with_a_mark_read() {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    let utf16: Vec<u8> = "\u{feff}glade nightly 2026-11-27\r\n"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    fake.publish(
        Lang::Idyll,
        NIGHTLY_TAG,
        Some("nightly 2026-11-30 1234abc"),
        false,
        |d| {
            write(&d.join(exe("idyll")), "idyll");
            std::fs::write(d.join("requires"), &utf16).unwrap();
        },
    );
    let mut h = Home::new("requires-utf16");
    let err = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap_err();
    assert!(err.contains("UTF-16"), "{err}");
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(!h.bin().join(exe("idyll")).exists());

    // With a UTF-8 mark, and the language in capitals, it is read.
    fake.publish(
        Lang::Idyll,
        NIGHTLY_TAG,
        Some("nightly 2026-11-30 1234abc"),
        false,
        |d| {
            write(&d.join(exe("idyll")), "idyll");
            write(&d.join("requires"), "\u{feff}Glade nightly 2026-11-27\r\n");
        },
    );
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    assert_eq!(out.also.len(), 1, "the glade it asks for was not installed");
    assert!(!h.said().contains("not understood"), "{}", h.said());
}

#[test]
fn a_requires_file_not_one_line_of_which_is_understood_is_refused() {
    let fake = Fake::new();
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade >= 0.6\nglade nightly 2026-13-01\n"),
    );
    let mut h = Home::new("requires-ignored");
    let err = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap_err();
    assert!(err.contains("not one line"), "{err}");
    assert!(err.contains("`glade nightly 2026-13-01`"), "{err}");
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(!h.bin().join(exe("idyll")).exists());
}

#[test]
fn a_requires_file_in_latin1_is_read_for_its_ascii() {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.publish(
        Lang::Idyll,
        NIGHTLY_TAG,
        Some("nightly 2026-11-30 1234abc"),
        false,
        |d| {
            write(&d.join(exe("idyll")), "idyll");
            std::fs::write(
                d.join("requires"),
                b"# Id\xe9e: what idyll needs\nglade nightly 2026-11-27 # caf\xe9\n",
            )
            .unwrap();
        },
    );
    let mut h = Home::new("requires-latin1");
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    assert_eq!(out.also.len(), 1, "what it asks was not read");
    assert!(!h.said().contains("not understood"), "{}", h.said());
}

/// Releases that are archives made here, unpacked as a downloaded one is.
struct Archived {
    dir: Scratch,
    /// (repo, release, archive)
    releases: Vec<(String, Release, PathBuf)>,
}

impl Archived {
    fn new() -> Archived {
        Archived {
            dir: scratch_dir("idyllup-archived").unwrap(),
            releases: Vec::new(),
        }
    }

    /// Make the archive of a release of `lang` from what `make` puts in a
    /// directory, with the `tar` that will unpack it.
    fn publish(&mut self, lang: Lang, tag: &str, name: &str, make: impl FnOnce(&Path)) {
        let n = self.releases.len();
        let src = self.dir.join(format!("src{n}"));
        std::fs::create_dir_all(&src).unwrap();
        make(&src);
        let archive = self.dir.join(format!("r{n}.tar.gz"));
        let made = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&src)
            .arg(".")
            .status()
            .unwrap();
        assert!(made.success());
        self.releases.push((
            lang.repo().to_string(),
            Release {
                tag: tag.to_string(),
                name: Some(name.to_string()),
                assets: None,
            },
            archive,
        ));
    }
}

impl Releases for Archived {
    fn lookup(&self, repo: &str, tag: Option<&str>) -> Result<Release, LookupError> {
        self.releases
            .iter()
            .find(|(r, rel, _)| r == repo && Some(rel.tag.as_str()) == tag)
            .map(|(_, rel, _)| rel.clone())
            .ok_or_else(|| LookupError::Missing(format!("no release {tag:?} of {repo}")))
    }

    fn fetch(
        &self,
        repo: &str,
        tag: &str,
        _asset: &str,
        _progress: &mut dyn FnMut(Download),
    ) -> Result<Scratch, String> {
        let (_, _, archive) = self
            .releases
            .iter()
            .find(|(r, rel, _)| r == repo && rel.tag == tag)
            .ok_or_else(|| format!("no release {tag} of {repo}"))?;
        let into = scratch_dir("idyllup-unpacked")?;
        crate::release::open(archive, &into)?;
        Ok(into)
    }
}

#[test]
fn an_idyll_and_its_glade_are_installed_from_real_archives() {
    let mut rel = Archived::new();
    rel.publish(Lang::Glade, NIGHTLY_TAG, NIGHTLY_A, |d| {
        glade_archive(d, NIGHTLY_A)
    });
    rel.publish(
        Lang::Idyll,
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        |d| {
            write(&d.join(exe("idyll")), "idyll from an archive");
            write(&d.join("requires"), "glade nightly 2026-11-27\n");
        },
    );
    let home = scratch_dir("idyllup-home-archived").unwrap();
    let mut say = |_: Note| {};
    let mut m = Manager::new(home.to_path_buf(), TARGET, &rel, &mut say);
    let out = m
        .install(&Request {
            wanted: Some("nightly".into()),
            ..Request::new(Lang::Idyll)
        })
        .unwrap();
    assert_eq!(out.also.len(), 1);
    let bin = bin_dir(&home);
    assert_eq!(read(&bin.join(exe("idyll"))), "idyll from an archive");
    assert_eq!(read(&bin.join(exe("glade"))), format!("glade {NIGHTLY_A}"));
    assert!(bin.join("idyll.glade").is_file());
}

/// Whether the `tar` here unpacks a link (`make` is `link`) or a named pipe
/// (`fifo`) as one: some sandboxes put a tar in front of the system's that
/// saves each as a plain file, or leaves it out, instead.
#[cfg(unix)]
fn tar_keeps(make: &str) -> bool {
    let dir = scratch_dir("idyllup-tar-probe").unwrap();
    let (src, out) = (dir.join("src"), dir.join("out"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    if make == "link" {
        std::os::unix::fs::symlink("/etc/passwd", src.join("l")).unwrap();
    } else {
        let made = std::process::Command::new("mkfifo")
            .arg(src.join("l"))
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            return false;
        }
    }
    let archive = dir.join("a.tar.gz");
    let made = std::process::Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&src)
        .arg(".")
        .status()
        .is_ok_and(|s| s.success());
    made && crate::release::open(&archive, &out).is_err()
}

#[cfg(unix)]
#[test]
fn a_real_archive_with_a_link_or_a_pipe_in_it_installs_nothing() {
    for (what, make) in [
        ("a link", "link"),
        ("neither a file nor a directory", "fifo"),
    ] {
        if !tar_keeps(make) {
            eprintln!("skipped: this machine's tar does not unpack {what} as it is");
            continue;
        }
        let mut rel = Archived::new();
        rel.publish(
            Lang::Idyll,
            NIGHTLY_TAG,
            "nightly 2026-11-30 1234abc",
            |d| {
                write(&d.join(exe("idyll")), "idyll");
                let at = d.join("requires");
                if make == "link" {
                    std::os::unix::fs::symlink("/etc/passwd", &at).unwrap();
                } else {
                    let made = std::process::Command::new("mkfifo")
                        .arg(&at)
                        .status()
                        .unwrap();
                    assert!(made.success());
                }
            },
        );
        let home = scratch_dir("idyllup-home-archived-bad").unwrap();
        let mut say = |_: Note| {};
        let mut m = Manager::new(home.to_path_buf(), TARGET, &rel, &mut say);
        let err = m
            .install(&Request {
                wanted: Some("nightly".into()),
                ..Request::new(Lang::Idyll)
            })
            .unwrap_err();
        assert!(err.contains(what), "{err}");
        assert!(!bin_dir(&home).join(exe("idyll")).exists());
    }
}

#[test]
fn a_toolchain_an_earlier_idyllup_called_nightly_is_renamed_and_kept() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("orphan-nightly");
    h.install(&fake, Lang::Glade, None).unwrap();
    // What #117 made of a nightly whose release's name said no day: a
    // toolchain called `nightly`, which no name may be now.
    let lang = lang_dir(&h.home, Lang::Glade);
    write(
        &lang.join("nightly").join(exe("glade")),
        "glade old nightly",
    );
    write(
        &lang.join("nightly").join(crate::RECORD),
        "release nightly\nwhole\n",
    );
    assert_eq!(h.names(Lang::Glade), ["stable-0.4.0"]);
    h.run(&fake, |m| m.set_default(Lang::Glade, "stable"))
        .unwrap();
    assert_eq!(h.names(Lang::Glade), ["legacy-nightly", "stable-0.4.0"]);
    assert!(!lang.join("nightly").exists());
    assert!(
        h.said()
            .contains("renamed glade toolchain `nightly` legacy-nightly"),
        "{}",
        h.said()
    );
    // And it can be taken away now.
    h.run(&fake, |m| m.remove(Lang::Glade, "legacy-nightly", false))
        .unwrap();
    assert_eq!(h.names(Lang::Glade), ["stable-0.4.0"]);

    // One that is the default is renamed in the default file too.
    let mut h = Home::new("orphan-default");
    h.install(&fake, Lang::Glade, None).unwrap();
    let lang = lang_dir(&h.home, Lang::Glade);
    std::fs::rename(lang.join("stable-0.4.0"), lang.join("nightly")).unwrap();
    std::fs::write(lang.join("default"), "nightly\n").unwrap();
    h.run(&fake, |m| m.set_default(Lang::Glade, "stable"))
        .unwrap();
    assert!(lang.join("stable-0.4.0").is_dir(), "renamed by its record");
    assert_eq!(h.default_name(Lang::Glade).unwrap(), "stable-0.4.0");
}

#[test]
fn a_build_recorded_without_its_name_is_not_unchanged_when_github_will_not_say() {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27"),
    );
    let mut h = Home::new("lookup-failed-unnamed");
    // Installed during an earlier 403: by its tag alone, with no name.
    let limit = "GitHub refused to say (403): most likely its rate limit";
    *fake.failing.borrow_mut() = Some(LookupError::Failed(limit.into()));
    h.install(&fake, Lang::Idyll, Some("0.1.0-alpha"))
        .unwrap_err();
    *fake.failing.borrow_mut() = None;
    h.install(&fake, Lang::Glade, Some("nightly")).unwrap();
    *fake.failing.borrow_mut() = Some(LookupError::Failed(limit.into()));
    let out = h.install(&fake, Lang::Idyll, Some("0.1.0-alpha"));
    assert!(out.is_ok(), "{out:?}");
    let have = default_build(&h.home, Lang::Idyll).unwrap();
    assert_eq!(have.record.as_ref().unwrap().name, None);
    // Asked for again, still during the 403.
    let err = h
        .install(&fake, Lang::Idyll, Some("0.1.0-alpha"))
        .unwrap_err();
    assert!(err.contains("could not tell whether"), "{err}");
}

#[test]
fn the_sweep_takes_only_what_idyllup_put_aside() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("sweep-bin");
    let bin = h.bin();
    // A home shared with other programs, whose own `.old` directories are
    // in bin.
    write(&bin.join("project.old/data"), "mine");
    write(&bin.join(".cache.old-mine/data"), "mine");
    write(&bin.join("lib.old/Std/x.toml"), "mine");
    write(
        &bin.join(".lib.old-0123456789abcdef0123456789abcdef/Std/x.toml"),
        "x",
    );
    h.install(&fake, Lang::Glade, None).unwrap();
    assert!(bin.join("project.old/data").is_file());
    assert!(bin.join(".cache.old-mine/data").is_file());
    // A `lib.old` is no toolchain's: none puts a `lib` in bin.
    assert!(bin.join("lib.old/Std/x.toml").is_file());
    assert!(
        !bin.join(".lib.old-0123456789abcdef0123456789abcdef")
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn a_bin_that_is_a_link_is_not_swept() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("sweep-linked-bin");
    let elsewhere = scratch_dir("idyllup-sweep-elsewhere").unwrap();
    write(&elsewhere.join("lib.old/data"), "mine");
    write(
        &elsewhere.join(".x.old-0123456789abcdef0123456789abcdef/data"),
        "mine",
    );
    std::os::unix::fs::symlink(&*elsewhere, h.bin()).unwrap();
    h.install(&fake, Lang::Glade, None).unwrap();
    assert!(elsewhere.join("lib.old/data").is_file());
    assert!(
        elsewhere
            .join(".x.old-0123456789abcdef0123456789abcdef/data")
            .is_file()
    );
}

#[test]
fn com0_and_lpt0_are_devices_too() {
    for bad in ["COM0", "lpt0", "com0.txt"] {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[cfg(windows)]
#[test]
fn an_install_that_cannot_replace_a_toolchain_in_use_leaves_no_staging_behind() {
    use std::os::windows::fs::OpenOptionsExt;
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("staging-leak");
    h.install(&fake, Lang::Glade, None).unwrap();
    // A file of it held open, sharing nothing: the directory cannot be
    // moved aside, as a toolchain whose program is running may not be.
    let dir = toolchain_dir(&h.home, Lang::Glade, "stable-0.4.0");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join(exe("glade")))
        .unwrap();
    let req = Request {
        wanted: Some("0.4.0".into()),
        force: true,
        ..Request::new(Lang::Glade)
    };
    let err = h.run(&fake, |m| m.install(&req)).unwrap_err();
    drop(held);
    assert!(err.contains("could not move"), "{err}");
    let left: Vec<String> = std::fs::read_dir(lang_dir(&h.home, Lang::Glade))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        left.iter()
            .all(|n| !n.ends_with(".new") && !n.contains(".new.old-")),
        "{left:?}"
    );
    assert!(dir.join(exe("glade")).is_file());
}

#[test]
fn an_install_marks_its_home_as_glades() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("marked");
    assert!(!h.home.join(crate::uninstall::MARKER).exists());
    h.install(&fake, Lang::Glade, None).unwrap();
    assert!(h.home.join(crate::uninstall::MARKER).is_file());
    assert!(crate::uninstall::is_idyll_home(&h.home));
}

#[test]
fn a_download_an_interrupted_run_left_is_removed_by_the_next_install() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("stale-scratch");
    let scratch = h.home.join(crate::SCRATCH);
    let stale = scratch.join("idyllup-install-0123456789abcdef0123456789abcdef");
    write(&stale.join("glade.tar.gz"), "half a download");
    for mine in [
        "idyllup-install-mine",
        "notes",
        "idyllup-x-0123456789ABCDEF0123456789ABCDEF",
    ] {
        write(&scratch.join(mine).join("data"), "mine");
    }
    h.install(&fake, Lang::Glade, None).unwrap();
    assert!(!stale.exists(), "the interrupted download was left");
    for mine in [
        "idyllup-install-mine",
        "notes",
        "idyllup-x-0123456789ABCDEF0123456789ABCDEF",
    ] {
        assert!(
            scratch.join(mine).join("data").is_file(),
            "{mine} was taken"
        );
    }
}

#[cfg(unix)]
#[test]
fn stale_downloads_are_not_looked_for_through_a_link() {
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let mut h = Home::new("stale-scratch-link");
    let elsewhere = scratch_dir("idyllup-stale-elsewhere").unwrap();
    let theirs = elsewhere.join("idyllup-install-0123456789abcdef0123456789abcdef");
    write(&theirs.join("data"), "mine");
    std::os::unix::fs::symlink(&*elsewhere, h.home.join(crate::SCRATCH)).unwrap();
    // The scratch directory is refused, being a link; and nothing through
    // it is touched.
    let _ = h.install(&fake, Lang::Glade, None);
    assert!(theirs.join("data").is_file());
}

#[test]
fn removing_the_default_idyll_makes_the_newest_of_its_channel_the_default() {
    let fake = Fake::new();
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-12-03 1234abc",
        None,
    );
    fake.idyll(NIGHTLY_TAG, "nightly 2026-12-01 5678def", None);
    let mut h = Home::new("idyll-successor");
    h.install(&fake, Lang::Idyll, None).unwrap();
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    fake.idyll(NIGHTLY_TAG, "nightly 2026-12-02 9abcdef", None);
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    let in_bin = |h: &Home| read(&h.bin().join(exe("idyll")));
    assert_eq!(in_bin(&h), "idyll nightly 2026-12-02 9abcdef");
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);

    // The newest other nightly, as nightly is followed -- not the stable,
    // which is newer still.
    h.run(&fake, |m| {
        m.remove(Lang::Idyll, "nightly-2026-12-02-9abcdef", false)
    })
    .unwrap();
    assert_eq!(
        h.default_name(Lang::Idyll).as_deref(),
        Some("nightly-2026-12-01-5678def")
    );
    assert_eq!(in_bin(&h), "idyll nightly 2026-12-01 5678def");
    assert!(
        h.said()
            .contains("the default idyll is nightly-2026-12-01-5678def now"),
        "{}",
        h.said()
    );
    assert!(!h.said().contains("following the"), "{}", h.said());

    // With no nightly left, the stable, which is followed from then on.
    h.run(&fake, |m| {
        m.remove(Lang::Idyll, "nightly-2026-12-01-5678def", false)
    })
    .unwrap();
    assert_eq!(
        h.default_name(Lang::Idyll).as_deref(),
        Some("stable-0.1.0-alpha-2026-12-03-1234abc")
    );
    assert_eq!(in_bin(&h), "idyll stable 0.1.0-alpha 2026-12-03 1234abc");
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Stable);
    let said = h.said();
    assert!(
        said.contains("following the") && said.contains("stable") && said.contains("channel now"),
        "{said}"
    );

    // Updating replaces what is in bin with the newest of the channel.
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-12-04 0fedcba",
        None,
    );
    let out = h.update(&fake, Lang::Idyll).unwrap();
    assert_eq!(out.removed, ["stable-0.1.0-alpha-2026-12-03-1234abc"]);
    assert_eq!(in_bin(&h), "idyll stable 0.1.0-alpha 2026-12-04 0fedcba");

    // The last one goes, and `idyll` with it.
    h.run(&fake, |m| {
        m.remove(Lang::Idyll, "stable-0.1.0-alpha-2026-12-04-0fedcba", false)
    })
    .unwrap();
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(!h.bin().join(exe("idyll")).exists());
    assert!(!h.bin().join("idyll.glade").exists());
    assert_eq!(h.default_name(Lang::Idyll), None);
}

#[test]
fn removing_an_idyll_that_is_not_the_default_leaves_bin_as_it_was() {
    let fake = Fake::new();
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        None,
    );
    fake.idyll(NIGHTLY_TAG, "nightly 2026-12-01 5678def", None);
    let mut h = Home::new("idyll-not-default");
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    h.install(&fake, Lang::Idyll, Some("stable")).unwrap();
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll stable 0.1.0-alpha 2026-11-30 1234abc"
    );
    h.run(&fake, |m| {
        m.remove(Lang::Idyll, "nightly-2026-12-01-5678def", false)
    })
    .unwrap();
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll stable 0.1.0-alpha 2026-11-30 1234abc"
    );
    assert_eq!(
        h.default_name(Lang::Idyll).as_deref(),
        Some("stable-0.1.0-alpha-2026-11-30-1234abc")
    );
}

/// Two idylls installed, the nightly the default, the stable beside it.
fn two_idylls(which: &str) -> (Fake, Home) {
    let fake = Fake::new();
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        None,
    );
    fake.idyll(NIGHTLY_TAG, "nightly 2026-12-01 5678def", None);
    let mut h = Home::new(which);
    h.install(&fake, Lang::Idyll, Some("stable")).unwrap();
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    (fake, h)
}

const IDYLL_STABLE: &str = "stable-0.1.0-alpha-2026-11-30-1234abc";
const IDYLL_NIGHTLY: &str = "nightly-2026-12-01-5678def";

/// A program running from `file`, as an `idyll` someone is using is: on
/// Windows its image can be renamed but neither deleted nor replaced while
/// it runs. `file` is made a copy of Windows' `PING.EXE`, which is kept
/// waiting; it is stopped -- by its own handle -- when this is dropped, and
/// stops by itself within 20 seconds in any case: a child another test
/// starts at the same time may inherit one of its handles and wait on it.
#[cfg(windows)]
struct Running(std::process::Child);

#[cfg(windows)]
impl Running {
    fn from(file: &Path) -> Running {
        Running::within(file, file.parent().unwrap())
    }

    /// [`Running::from`], with its current directory `cwd`: a directory
    /// that cannot be renamed while it is.
    fn within(file: &Path, cwd: &Path) -> Running {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let ping = Path::new(&root).join("System32").join("PING.EXE");
        std::fs::copy(&ping, file).unwrap();
        let child = std::process::Command::new(file)
            .args(["-n", "20", "127.0.0.1"])
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Until it has started, its image is not yet held.
        std::thread::sleep(std::time::Duration::from_millis(300));
        Running(child)
    }
}

#[cfg(windows)]
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn idyll_leaves_bin_with_its_last_toolchain_though_what_was_moved_aside_is_stuck() {
    // Removing the default moved the `idyll` that was running aside, as
    // `idyll.old`, where it stays while it runs. Moving the next one aside
    // onto it then fails -- here, as it is a directory that cannot be
    // replaced -- and the next is deleted where it is, as it is not running.
    let (fake, mut h) = two_idylls("idyll-stuck-aside");
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false))
        .unwrap();
    let aside = crate::backup_path(&h.bin().join(exe("idyll")));
    write(&aside.join("held"), "the image of a program still running");
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_STABLE, false))
        .unwrap();
    assert!(
        !h.bin().join(exe("idyll")).exists(),
        "idyll was left in bin"
    );
    assert!(installed(&h.home, Lang::Idyll).is_empty());
    assert!(!h.said().contains("still on your PATH"), "{}", h.said());
}

#[cfg(windows)]
#[test]
fn idyll_leaves_bin_with_its_last_toolchain_while_an_older_one_still_runs() {
    let (fake, mut h) = two_idylls("idyll-running-aside");
    let in_bin = h.bin().join(exe("idyll"));
    // The nightly in bin runs while it is replaced: it is moved aside, and
    // is still there, held, after.
    let running = Running::from(&in_bin);
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false))
        .unwrap();
    let aside = crate::backup_path(&in_bin);
    assert!(aside.is_file(), "the running idyll was not moved aside");
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_STABLE, false))
        .unwrap();
    assert!(!in_bin.exists(), "idyll was left in bin");
    assert!(installed(&h.home, Lang::Idyll).is_empty());
    drop(running);
}

#[cfg(windows)]
#[test]
fn an_idyll_that_cannot_leave_bin_is_said() {
    let (fake, mut h) = two_idylls("idyll-cannot-leave");
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false))
        .unwrap();
    let in_bin = h.bin().join(exe("idyll"));
    let aside = crate::backup_path(&in_bin);
    let held = (Running::from(&in_bin), Running::from(&aside));
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_STABLE, false))
        .unwrap();
    assert!(h.said().contains("still on your PATH"), "{}", h.said());
    assert!(
        h.said().contains("`idyllup remove idyll legacy`"),
        "{}",
        h.said()
    );
    drop(held);
}

#[cfg(unix)]
#[test]
fn an_idyll_that_cannot_leave_bin_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let (fake, mut h) = two_idylls("idyll-cannot-leave");
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false))
        .unwrap();
    let bin = h.bin();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(bin.join("probe"), "").is_ok() {
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        crate::skipped("no permission stops what runs as root");
        return;
    }
    let done = h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_STABLE, false));
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    done.unwrap();
    assert!(h.said().contains("still on your PATH"), "{}", h.said());
    assert!(
        h.said().contains("`idyllup remove idyll legacy`"),
        "{}",
        h.said()
    );
}

/// A failed remove changes nothing: the default, what is in bin, and the
/// channel followed are as they were.
fn assert_unchanged_after_a_failed_remove(h: &Home, done: Result<(), String>) {
    let err = done.unwrap_err();
    assert!(err.contains("could not move"), "{err}");
    assert_eq!(h.default_name(Lang::Idyll).as_deref(), Some(IDYLL_NIGHTLY));
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll nightly 2026-12-01 5678def"
    );
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
    assert_eq!(h.names(Lang::Idyll), [IDYLL_NIGHTLY, IDYLL_STABLE]);
    assert!(!h.said().contains("the default idyll is"), "{}", h.said());
}

#[cfg(windows)]
#[test]
fn a_remove_that_cannot_move_the_toolchain_aside_changes_nothing() {
    let (fake, mut h) = two_idylls("idyll-remove-held");
    let dir = toolchain_dir(&h.home, Lang::Idyll, IDYLL_NIGHTLY);
    let held = Running::from(&dir.join(exe("idyll")));
    let done = h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false));
    drop(held);
    assert_unchanged_after_a_failed_remove(&h, done);
}

#[cfg(unix)]
#[test]
fn a_remove_that_cannot_move_the_toolchain_aside_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let (fake, mut h) = two_idylls("idyll-remove-held");
    let dir = lang_dir(&h.home, Lang::Idyll);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(dir.join("probe"), "").is_ok() {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        crate::skipped("no permission stops what runs as root");
        return;
    }
    let done = h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_unchanged_after_a_failed_remove(&h, done);
}

/// A remove of the default nightly whose promotion of the stable fails, as
/// `bin` cannot be written, and is writable again after: the stable is the
/// default named -- never the removed one, taken for one only in `bin` --
/// while `bin` still holds what was removed. `None` where the failure
/// cannot be made: on Unix, run as root.
fn failed_promotion(which: &str) -> Option<(Fake, Home)> {
    let (fake, mut h) = two_idylls(which);
    let bin = h.bin();
    let done = blocking_bin(&bin, || {
        h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false))
    })?;
    let err = done.unwrap_err();
    assert!(
        err.contains(&format!("`idyllup default idyll {IDYLL_STABLE}`")),
        "{err}"
    );
    assert_eq!(h.names(Lang::Idyll), [IDYLL_STABLE]);
    assert_eq!(h.default_name(Lang::Idyll).as_deref(), Some(IDYLL_STABLE));
    assert_ne!(read(&h.bin().join(exe("idyll"))), IDYLL_STABLE_SAYS);
    Some((fake, h))
}

const IDYLL_STABLE_SAYS: &str = "idyll stable 0.1.0-alpha 2026-11-30 1234abc";

/// Run `f` while `bin/idyll` can be neither replaced nor moved aside: on
/// Unix, `bin` and it read-only; on Windows, it and the one moved aside
/// before it running.
#[cfg(unix)]
fn blocking_bin<T>(bin: &Path, f: impl FnOnce() -> T) -> Option<T> {
    use std::os::unix::fs::PermissionsExt;
    let set = |mode| {
        std::fs::set_permissions(
            bin.join(exe("idyll")),
            std::fs::Permissions::from_mode(mode),
        )
        .unwrap();
        std::fs::set_permissions(bin, std::fs::Permissions::from_mode(mode | 0o111)).unwrap();
    };
    set(0o444);
    if std::fs::write(bin.join("probe"), "").is_ok() {
        set(0o644);
        crate::skipped("no permission stops what runs as root");
        return None;
    }
    let done = f();
    set(0o644);
    Some(done)
}

#[cfg(windows)]
fn blocking_bin<T>(bin: &Path, f: impl FnOnce() -> T) -> Option<T> {
    let in_bin = bin.join(exe("idyll"));
    let held = (
        Running::from(&in_bin),
        Running::from(&crate::backup_path(&in_bin)),
    );
    let done = f();
    drop(held);
    Some(done)
}

/// After [`failed_promotion`], what puts it right put the stable in `bin`,
/// and took nothing removed for a toolchain.
fn assert_put_right(h: &Home) {
    assert_eq!(read(&h.bin().join(exe("idyll"))), IDYLL_STABLE_SAYS);
    assert!(!toolchain_dir(&h.home, Lang::Idyll, "legacy").exists());
    assert_eq!(h.names(Lang::Idyll), [IDYLL_STABLE]);
    assert_eq!(h.default_name(Lang::Idyll).as_deref(), Some(IDYLL_STABLE));
}

#[test]
fn after_a_failed_promotion_default_by_name_puts_the_default_in_bin() {
    let Some((fake, mut h)) = failed_promotion("idyll-promotion-name") else {
        return;
    };
    h.run(&fake, |m| m.set_default(Lang::Idyll, IDYLL_STABLE))
        .unwrap();
    assert_put_right(&h);
}

#[test]
fn after_a_failed_promotion_default_by_channel_puts_the_default_in_bin() {
    let Some((fake, mut h)) = failed_promotion("idyll-promotion-channel") else {
        return;
    };
    h.run(&fake, |m| m.set_default(Lang::Idyll, "stable"))
        .unwrap();
    assert_put_right(&h);
}

#[test]
fn after_a_failed_promotion_update_puts_the_default_in_bin() {
    let Some((fake, mut h)) = failed_promotion("idyll-promotion-update") else {
        return;
    };
    let out = h.update(&fake, Lang::Idyll).unwrap();
    assert!(out.changed, "an update said nothing changed");
    assert_put_right(&h);
}

#[test]
fn removing_another_toolchain_puts_back_a_default_bin_does_not_hold() {
    // A run ended after it named the stable the default, before the
    // nightly in bin was moved aside: then the nightly is removed again.
    let (fake, mut h) = two_idylls("idyll-promotion-killed");
    write_default(&h.home, Lang::Idyll, IDYLL_STABLE).unwrap();
    assert_eq!(h.default_name(Lang::Idyll).as_deref(), Some(IDYLL_STABLE));
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false))
        .unwrap();
    assert_put_right(&h);
    assert!(
        h.said().contains("is put in bin, which held another build"),
        "{}",
        h.said()
    );
}

#[test]
fn what_keeps_the_last_idyll_in_bin_is_said_as_it_is_on_each_system() {
    let bin = Path::new("/h/.idyll/bin");
    let on_windows = stuck_in_bin(Lang::Idyll, bin, "could not remove x", true);
    assert!(
        on_windows.contains("close the idyll that is running"),
        "{on_windows}"
    );
    let elsewhere = stuck_in_bin(Lang::Idyll, bin, "could not remove x", false);
    assert!(
        elsewhere.contains("make /h/.idyll/bin writable"),
        "{elsewhere}"
    );
    assert!(!elsewhere.contains("running"), "{elsewhere}");
    for said in [on_windows, elsewhere] {
        assert!(said.starts_with("could not remove x"), "{said}");
        assert!(said.contains("`idyllup remove idyll legacy`"), "{said}");
    }
}

/// A home where a remove stopped after it named the stable the default,
/// before the nightly in `bin` was moved aside.
fn named_but_not_placed(which: &str) -> (Fake, Home) {
    let (fake, h) = two_idylls(which);
    write_default(&h.home, Lang::Idyll, IDYLL_STABLE).unwrap();
    set_channel(&h.home, Lang::Idyll, Channel::Stable).unwrap();
    (fake, h)
}

#[test]
fn a_remove_that_cannot_put_the_default_in_bin_says_what_to_run() {
    let (fake, mut h) = named_but_not_placed("idyll-repair-remove-fails");
    let bin = h.bin();
    let Some(done) = blocking_bin(&bin, || {
        h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false))
    }) else {
        return;
    };
    let err = done.unwrap_err();
    assert!(
        err.starts_with(&format!(
            "idyll {IDYLL_NIGHTLY} is removed, but {IDYLL_STABLE} could not be put in bin ("
        )),
        "{err}"
    );
    assert!(
        err.ends_with(&format!("run `idyllup default idyll {IDYLL_STABLE}`")),
        "{err}"
    );
}

#[test]
fn an_update_that_cannot_put_the_default_in_bin_says_what_to_run() {
    let (fake, mut h) = named_but_not_placed("idyll-repair-update-fails");
    let bin = h.bin();
    let Some(done) = blocking_bin(&bin, || h.update(&fake, Lang::Idyll)) else {
        return;
    };
    let err = done.unwrap_err();
    assert!(
        err.starts_with(&format!(
            "idyll {IDYLL_STABLE} is the default, but could not be put in bin ("
        )),
        "{err}"
    );
    assert!(
        err.ends_with(&format!("run `idyllup default idyll {IDYLL_STABLE}`")),
        "{err}"
    );
}

#[test]
fn an_update_that_only_puts_the_default_in_bin_is_a_repair_not_an_update() {
    let (fake, mut h) = named_but_not_placed("idyll-repair-update");
    let out = h.update(&fake, Lang::Idyll).unwrap();
    assert!(out.changed && out.repaired, "{out:?}");
    assert_eq!(out.build.name, IDYLL_STABLE);
    assert!(out.removed.is_empty());
    assert_eq!(read(&h.bin().join(exe("idyll"))), IDYLL_STABLE_SAYS);
    assert!(
        h.said().contains(&format!(
            "idyll {IDYLL_STABLE} is the default, and is put in bin, which held another build"
        )),
        "{}",
        h.said()
    );
}

#[test]
fn a_healthy_update_or_remove_puts_nothing_in_bin_and_says_no_repair() {
    let (fake, mut h) = two_idylls("idyll-no-repair");
    let out = h.update(&fake, Lang::Idyll).unwrap();
    assert!(!out.changed && !out.repaired, "{out:?}");
    h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_STABLE, false))
        .unwrap();
    h.run(&fake, |m| m.set_default(Lang::Idyll, "nightly"))
        .unwrap();
    assert!(!h.said().contains("put in bin"), "{}", h.said());
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll nightly 2026-12-01 5678def"
    );
}

#[test]
fn a_remove_that_cannot_record_the_channel_changes_nothing_and_says_so() {
    // The default named and the channel it is of are written together,
    // before the nightly is moved aside: where the channel cannot be
    // written, the nightly is not removed, and is the default still. Before,
    // the channel was written after the move, and a run stopped between
    // them left the removed nightly's channel to be followed.
    let (fake, mut h) = two_idylls("idyll-channel-unwritable");
    let file = lang_dir(&h.home, Lang::Idyll).join("channel");
    if !read_only(&file) {
        return;
    }
    let done = h.run(&fake, |m| m.remove(Lang::Idyll, IDYLL_NIGHTLY, false));
    writable(&file);
    let err = done.unwrap_err();
    assert!(
        err.starts_with(&format!("could not remove idyll {IDYLL_NIGHTLY}: ")),
        "{err}"
    );
    assert!(err.ends_with("; nothing was changed"), "{err}");
    // The default it named is named back, and the channel it could not
    // write needs nothing undone: there is nothing to tell anyone to run.
    assert!(!h.said().contains("idyllup default"), "{}", h.said());
    assert_eq!(h.names(Lang::Idyll), [IDYLL_NIGHTLY, IDYLL_STABLE]);
    assert_eq!(h.default_name(Lang::Idyll).as_deref(), Some(IDYLL_NIGHTLY));
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll nightly 2026-12-01 5678def"
    );
}

/// Make `file` read-only; `false`, said, where that stops nothing -- on
/// Unix, run as root.
fn read_only(file: &Path) -> bool {
    let mut p = std::fs::metadata(file).unwrap().permissions();
    p.set_readonly(true);
    std::fs::set_permissions(file, p).unwrap();
    if std::fs::OpenOptions::new().append(true).open(file).is_ok() {
        writable(file);
        crate::skipped("no permission stops what runs as root");
        return false;
    }
    true
}

#[allow(clippy::permissions_set_readonly_false)]
fn writable(file: &Path) {
    let mut p = std::fs::metadata(file).unwrap().permissions();
    p.set_readonly(false);
    std::fs::set_permissions(file, p).unwrap();
}

#[test]
fn a_remove_that_changes_no_channel_does_not_write_it() {
    // Two nightlies: removing the default makes the other one the default,
    // of the channel followed already, which a read-only channel file does
    // not then stop.
    let fake = Fake::new();
    fake.idyll(NIGHTLY_TAG, "nightly 2026-12-01 5678def", None);
    let mut h = Home::new("idyll-same-channel");
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    fake.idyll(NIGHTLY_TAG, "nightly 2026-12-02 9abcdef", None);
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    let file = lang_dir(&h.home, Lang::Idyll).join("channel");
    if !read_only(&file) {
        return;
    }
    let done = h.run(&fake, |m| {
        m.remove(Lang::Idyll, "nightly-2026-12-02-9abcdef", false)
    });
    writable(&file);
    done.unwrap();
    assert_eq!(h.default_name(Lang::Idyll).as_deref(), Some(IDYLL_NIGHTLY));
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll nightly 2026-12-01 5678def"
    );
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
}

#[test]
fn a_default_by_channel_that_cannot_put_the_default_in_bin_says_what_to_run() {
    let (fake, mut h) = named_but_not_placed("idyll-repair-channel-fails");
    let bin = h.bin();
    let Some(done) = blocking_bin(&bin, || {
        h.run(&fake, |m| m.set_default(Lang::Idyll, "stable"))
    }) else {
        return;
    };
    let err = done.unwrap_err();
    assert!(
        err.starts_with(&format!(
            "idyll {IDYLL_STABLE} is the default, but could not be put in bin ("
        )),
        "{err}"
    );
    assert!(
        err.ends_with(&format!("run `idyllup default idyll {IDYLL_STABLE}`")),
        "{err}"
    );
}

const IDYLL_STABLE_NAME: &str = "stable 0.1.0-alpha 2026-12-03 e680379";
const IDYLL_NIGHTLY_NAME: &str = "nightly 2026-12-04 924dad4";

/// Releases of every tool: glade 0.5.0 and a nightly, each with glade-fmt
/// and idyllup beside it; Idyll's stable and nightly, which need a nightly
/// glade, with no idyll-fmt -- as it is published now.
pub(crate) fn every_tool() -> Fake {
    let fake = Fake::new();
    fake.glade("v0.5.0", Some("v0.5.0"), true);
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyllup("v0.5.0", "0.5.0");
    fake.idyllup(NIGHTLY_TAG, "0.5.0");
    let req = Some("glade nightly 2026-11-27\n");
    fake.idyll("v0.1.0-alpha", IDYLL_STABLE_NAME, req);
    fake.idyll(NIGHTLY_TAG, IDYLL_NIGHTLY_NAME, req);
    fake
}

#[test]
fn a_formatter_is_installed_made_the_default_and_removed_on_its_own() {
    let fake = every_tool();
    fake.idyll_fmt("v0.1.0-alpha", "0.1.0");
    fake.idyll_fmt(NIGHTLY_TAG, IDYLL_NIGHTLY_NAME);
    let stable = "stable-0.1.0-alpha-2026-12-03-e680379";
    let nightly = "nightly-2026-12-04-924dad4";
    let mut h = Home::new("fmt-alone");
    let out = h.install(&fake, Lang::IdyllFmt, None).unwrap();
    assert_eq!(out.build.name, stable);
    assert!(out.also.is_empty(), "a formatter brought {:?}", out.also);
    assert_eq!(read(&h.bin().join(exe("idyll-fmt"))), "idyll-fmt 0.1.0");
    // Nothing of idyll's came with it, nor a runtime: the tools are
    // installed apart.
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(h.names(Lang::Glade).is_empty());
    assert!(!h.bin().join(exe("glade")).exists());

    // A second, pinned to a version of its own, beside it.
    h.install(&fake, Lang::IdyllFmt, Some("nightly")).unwrap();
    assert_eq!(h.names(Lang::IdyllFmt), [nightly, stable]);
    assert_eq!(h.default_name(Lang::IdyllFmt).unwrap(), nightly);
    h.run(&fake, |m| m.set_default(Lang::IdyllFmt, stable))
        .unwrap();
    assert_eq!(read(&h.bin().join(exe("idyll-fmt"))), "idyll-fmt 0.1.0");
    h.run(&fake, |m| m.remove(Lang::IdyllFmt, nightly, false))
        .unwrap();
    assert_eq!(h.names(Lang::IdyllFmt), [stable]);
}

#[test]
fn a_tool_no_release_holds_is_said_to_be_not_yet_available_and_nothing_is_fetched() {
    let fake = every_tool();
    let mut h = Home::new("fmt-not-yet");
    let e = h.install(&fake, Lang::IdyllFmt, None).unwrap_err();
    assert!(e.contains("idyll-fmt is not yet available"), "{e}");
    assert!(e.contains("`idyll fmt`"), "{e}");
    assert!(fake.fetched().is_empty(), "{:?}", fake.fetched());
    assert!(h.names(Lang::IdyllFmt).is_empty());
}

#[test]
fn idyllup_has_no_toolchains_to_choose_from_or_remove() {
    let fake = every_tool();
    let mut h = Home::new("idyllup-no-toolchains");
    let e = h.install(&fake, Lang::Idyllup, None).unwrap_err();
    assert!(e.contains("no toolchains"), "{e}");
    let e = h
        .run(&fake, |m| m.set_default(Lang::Idyllup, "stable"))
        .unwrap_err();
    assert!(e.contains("install idyllup <version>"), "{e}");
    let e = h
        .run(&fake, |m| m.remove(Lang::Idyllup, "stable-0.5.0", false))
        .unwrap_err();
    assert!(e.contains("idyllup uninstall"), "{e}");
    assert!(installed(&h.home, Lang::Idyllup).is_empty());
}

/// What the idyllup in `h`'s bin says of its version, run.
fn bin_idyllup(h: &Home) -> Option<String> {
    crate::version_of(&h.bin().join(crate::up_name()))
}

#[test]
fn idyllup_is_put_in_bin_from_a_release_of_its_own() {
    let fake = every_tool();
    let mut h = Home::new("idyllup-self");
    let out = h
        .run(&fake, |m| m.install_idyllup(Some("v0.5.0"), false))
        .unwrap();
    assert!(out.changed);
    assert_eq!(out.tag, "v0.5.0");
    assert_eq!(bin_idyllup(&h).as_deref(), Some("idyllup 0.5.0"));
    assert_eq!(fake.fetched(), ["idyll-org/Idyllup v0.5.0"]);
    assert!(
        out.said().starts_with("idyllup installed"),
        "{}",
        out.said()
    );
    // The same again is unchanged, for it is the same file.
    let out = h
        .run(&fake, |m| m.install_idyllup(Some("v0.5.0"), false))
        .unwrap();
    assert!(!out.changed);
    assert!(
        out.said().starts_with("idyllup unchanged"),
        "{}",
        out.said()
    );
    // And with `force`, put there again.
    let out = h
        .run(&fake, |m| m.install_idyllup(Some("v0.5.0"), true))
        .unwrap();
    assert!(out.changed);
    // Nothing else was touched.
    assert!(h.names(Lang::Glade).is_empty());
}

#[test]
fn idyllup_follows_the_channel_idyll_follows() {
    // On edge, `idyllup update` brings idyllup's own edge build, as it
    // brings Idyll's.
    let fake = every_tool();
    fake.publish(Lang::Idyllup, crate::EDGE_TAG, Some(EDGE_A), false, |_| {});
    fake.idyllup_saying(
        crate::EDGE_TAG,
        "idyllup 0.5.0 (edge 2026-12-12 8e4f814)",
        "edge",
    );
    let mut h = Home::new("idyllup-edge");
    set_channel(&h.home, Lang::Idyll, Channel::Edge).unwrap();
    let out = h.run(&fake, |m| m.install_idyllup(None, false)).unwrap();
    assert!(out.changed);
    assert_eq!(out.tag, crate::EDGE_TAG);
    assert_eq!(fake.fetched(), ["idyll-org/Idyllup edge"]);
    assert_eq!(
        bin_idyllup(&h).as_deref(),
        Some("idyllup 0.5.0 (edge 2026-12-12 8e4f814)")
    );
    // And on nightly, the nightly.
    set_channel(&h.home, Lang::Idyll, Channel::Nightly).unwrap();
    let out = h.run(&fake, |m| m.install_idyllup(None, false)).unwrap();
    assert_eq!(out.tag, NIGHTLY_TAG);
}

#[test]
fn idyllup_on_a_channel_it_has_no_build_of_follows_its_stable_releases() {
    // No edge idyllup has been published: an Idyll on edge still brings the
    // newest stable idyllup, rather than failing the update.
    let fake = every_tool();
    let mut h = Home::new("idyllup-edge-none");
    set_channel(&h.home, Lang::Idyll, Channel::Edge).unwrap();
    let out = h.run(&fake, |m| m.install_idyllup(None, false)).unwrap();
    assert!(out.changed);
    assert_eq!(out.tag, "v0.5.0");
    assert!(h.said().contains("no edge build"), "{}", h.said());
    assert_eq!(bin_idyllup(&h).as_deref(), Some("idyllup 0.5.0"));
}

#[test]
fn idyllup_on_stable_and_one_asked_for_by_channel_are_as_they_were() {
    let fake = every_tool();
    fake.publish(Lang::Idyllup, crate::EDGE_TAG, Some(EDGE_A), false, |_| {});
    fake.idyllup_saying(
        crate::EDGE_TAG,
        "idyllup 0.5.0 (edge 2026-12-12 8e4f814)",
        "edge",
    );
    let mut h = Home::new("idyllup-stable");
    let out = h.run(&fake, |m| m.install_idyllup(None, false)).unwrap();
    assert_eq!(out.tag, "v0.5.0");
    set_channel(&h.home, Lang::Idyll, Channel::Edge).unwrap();
    let out = h
        .run(&fake, |m| m.install_idyllup(Some("nightly"), false))
        .unwrap();
    assert_eq!(out.tag, NIGHTLY_TAG);
}

#[test]
fn a_newer_nightly_idyllup_of_the_same_version_is_put_in_place() {
    // Every nightly of 0.5.0 says `idyllup 0.5.0`: it is the bytes that
    // tell one from the next.
    let fake = Fake::new();
    fake.publish(Lang::Idyllup, NIGHTLY_TAG, Some(NIGHTLY_A), true, |_| {});
    fake.idyllup_saying(NIGHTLY_TAG, "idyllup 0.5.0", "first");
    let mut h = Home::new("idyllup-nightlies");
    h.run(&fake, |m| m.install_idyllup(Some("nightly"), false))
        .unwrap();
    let first = read_bytes(&h.bin().join(crate::up_name()));

    fake.publish(Lang::Idyllup, NIGHTLY_TAG, Some(NIGHTLY_B), true, |_| {});
    fake.idyllup_saying(NIGHTLY_TAG, "idyllup 0.5.0", "second");
    let out = h
        .run(&fake, |m| m.install_idyllup(Some("nightly"), false))
        .unwrap();
    assert!(out.changed, "the next nightly was taken to be the same");
    assert!(
        out.said().starts_with("idyllup reinstalled"),
        "{}",
        out.said()
    );
    assert_ne!(read_bytes(&h.bin().join(crate::up_name())), first);
}

fn read_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_default()
}

#[test]
fn a_download_that_is_not_a_idyllup_that_runs_is_not_put_in_place() {
    let fake = Fake::new();
    fake.glade("v0.5.0", Some("v0.5.0"), true);
    fake.idyllup("v0.5.0", "0.5.0");
    let mut h = Home::new("idyllup-bad-download");
    h.run(&fake, |m| m.install_idyllup(None, false)).unwrap();
    let good = read_bytes(&h.bin().join(crate::up_name()));

    // An error page, a download cut short: not a program at all.
    fake.glade("v0.6.0", Some("v0.6.0"), true);
    fake.attach(Lang::Idyllup, "v0.6.0", |d| {
        write(&d.join("idyllup"), "<html>rate limited</html>")
    });
    let e = h
        .run(&fake, |m| m.install_idyllup(Some("v0.6.0"), true))
        .unwrap_err();
    assert!(e.contains("not a idyllup that runs here"), "{e}");
    assert_eq!(read_bytes(&h.bin().join(crate::up_name())), good);

    // A program that runs, but is not a idyllup.
    fake.glade("v0.7.0", Some("v0.7.0"), true);
    fake.idyllup_saying("v0.7.0", "something 9.9", "x");
    let e = h
        .run(&fake, |m| m.install_idyllup(Some("v0.7.0"), true))
        .unwrap_err();
    assert!(e.contains("says `something 9.9`"), "{e}");
    assert_eq!(read_bytes(&h.bin().join(crate::up_name())), good);
}

#[test]
fn an_older_idyllup_is_kept_out_on_a_channel_and_refused_by_version_unless_forced() {
    let fake = Fake::new();
    fake.idyllup("v0.0.9", "0.0.9");
    let mut h = Home::new("idyllup-older");

    // The newest stable is older than this idyllup: kept out.
    let out = h.run(&fake, |m| m.install_idyllup(None, false)).unwrap();
    assert!(!out.changed);
    assert!(!h.bin().join(crate::up_name()).exists());
    let out = h
        .run(&fake, |m| m.install_idyllup(Some("stable"), false))
        .unwrap();
    assert!(!out.changed);
    assert!(h.said().contains("kept idyllup"), "{}", h.said());

    // Asked for by its version, it is from before toolchains side by side,
    // and refused...
    let e = h
        .run(&fake, |m| m.install_idyllup(Some("0.0.9"), false))
        .unwrap_err();
    assert!(e.contains("before toolchains side by side"), "{e}");
    assert!(e.contains("--force"), "{e}");
    assert!(!h.bin().join(crate::up_name()).exists());

    // ...unless forced, which pins it, with a warning.
    let out = h
        .run(&fake, |m| m.install_idyllup(Some("0.0.9"), true))
        .unwrap();
    assert!(out.changed);
    assert_eq!(bin_idyllup(&h).as_deref(), Some("idyllup 0.0.9"));
    assert!(
        h.notes
            .iter()
            .any(|n| matches!(n, Note::Warn(w) if w.contains("will not know"))),
        "{:?}",
        h.notes
    );
}

#[test]
fn a_release_without_idyllup_on_its_own_says_so() {
    let fake = Fake::new();
    fake.publish(Lang::Idyllup, "v0.5.0", Some("v0.5.0"), true, |_| {});
    let mut h = Home::new("idyllup-missing");
    let e = h
        .run(&fake, |m| m.install_idyllup(None, false))
        .unwrap_err();
    assert!(e.contains("holds no idyllup-"), "{e}");
    assert!(!h.bin().join(crate::up_name()).exists());
}

/// The names of `bundled`'s steps, each with what became of it.
fn steps(bundled: &Bundled) -> Vec<(&'static str, String)> {
    bundled
        .steps
        .iter()
        .map(|(l, s)| {
            let said = match s {
                Step::Installed(out) => format!("installed {}", out.build.name),
                Step::WithLanguage(came) => format!("with its language, {came:?}"),
                Step::Skipped(why) => format!("skipped: {why}"),
                Step::Failed(e) => format!("failed: {e}"),
            };
            (l.name(), said)
        })
        .collect()
}

#[test]
fn the_bundle_takes_each_tool_from_its_languages_release_and_passes_over_what_is_missing() {
    let fake = every_tool();
    let mut h = Home::new("bundle");
    let bundled = h.run(&fake, |m| m.install_bundle(None, false)).unwrap();
    let said = steps(&bundled);
    let names: Vec<&str> = said.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["idyll", "idyll-fmt"]);
    assert_eq!(said[0].1, "installed stable-0.1.0-alpha-2026-12-03-e680379");
    assert!(
        said[1]
            .1
            .starts_with("skipped: idyll-fmt is not yet available"),
        "{}",
        said[1].1
    );
    assert!(bundled.failed().is_empty());
    // Idyll's stable needs a nightly glade, which is installed for it, and
    // as there was none, is the default: the two agree.
    assert_eq!(
        h.default_name(Lang::Glade).unwrap(),
        "nightly-2026-11-28-84c9bd8"
    );
    assert_eq!(
        linked_runtime(&h.bin(), Lang::Idyll, Lang::Glade).unwrap(),
        absolute(&h.bin().join(exe("glade")))
    );
    // Silo is named by no `requires`, so none is installed or linked.
    assert!(h.names(Lang::Silo).is_empty());
    assert!(!h.bin().join("idyll.silo").exists());

    // With idyll-fmt in Idyll's release, it comes from that one release.
    let fake = every_tool();
    fake.idyll_fmt("v0.1.0-alpha", "0.1.0");
    let mut h = Home::new("bundle-fmt");
    let bundled = h.run(&fake, |m| m.install_bundle(None, false)).unwrap();
    let said = steps(&bundled);
    assert_eq!(said[1].1, "installed stable-0.1.0-alpha-2026-12-03-e680379");
    let fetched = fake.fetched();
    assert_eq!(
        fetched
            .iter()
            .filter(|f| *f == "idyll-org/Idyll v0.1.0-alpha")
            .count(),
        2,
        "{fetched:?}"
    );
    assert_eq!(read(&h.bin().join(exe("idyll-fmt"))), "idyll-fmt 0.1.0");
}

#[test]
fn a_nightly_bundle_takes_every_languages_nightly_and_its_tools_with_it() {
    let fake = every_tool();
    fake.idyll_fmt(NIGHTLY_TAG, IDYLL_NIGHTLY_NAME);
    let mut h = Home::new("bundle-nightly");
    let bundled = h
        .run(&fake, |m| m.install_bundle(Some("nightly"), false))
        .unwrap();
    let said = steps(&bundled);
    assert_eq!(said[0].1, "installed nightly-2026-12-04-924dad4");
    assert_eq!(said[1].1, "installed nightly-2026-12-04-924dad4");
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
    assert_eq!(channel(&h.home, Lang::IdyllFmt), Channel::Nightly);
    // One glade: the nightly does for Idyll's nightly.
    assert_eq!(h.names(Lang::Glade), ["nightly-2026-11-28-84c9bd8"]);
}

#[test]
fn a_bundle_at_a_version_is_idylls() {
    let fake = every_tool();
    let mut h = Home::new("bundle-version");
    let bundled = h
        .run(&fake, |m| m.install_bundle(Some("0.1.0-alpha"), false))
        .unwrap();
    let said = steps(&bundled);
    assert_eq!(said[0].1, "installed stable-0.1.0-alpha-2026-12-03-e680379");
    // It has no idyll-fmt: passed over, not taken from another release.
    assert!(
        said[1]
            .1
            .starts_with("skipped: idyll-fmt is not yet available"),
        "{}",
        said[1].1
    );
}

#[test]
fn a_bundle_passes_over_a_language_not_built_here_with_its_tools() {
    let fake = every_tool();
    let home = scratch_dir("idyllup-bundle-arm").unwrap();
    let mut notes = Vec::new();
    let mut say = |n: Note| notes.push(n);
    // ARM Windows has no Idyll.
    const ARM: &str = "aarch64-pc-windows-msvc";
    let mut m = Manager::new(home.to_path_buf(), ARM, &fake, &mut say);
    let bundled = m.install_bundle(None, false).unwrap();
    drop(m);
    let said = steps(&bundled);
    for (name, step) in &said {
        assert!(step.contains("ARM Windows"), "{name}: {step}");
    }
    assert!(bundled.failed().is_empty());
    assert!(fake.fetched().is_empty(), "{:?}", fake.fetched());
}

/// Every tool's releases, but Idyll's stable is broken: its archive holds no
/// `idyll`.
pub(crate) fn broken_idyll() -> Fake {
    let fake = every_tool();
    fake.publish(
        Lang::Idyll,
        "v0.1.0-alpha",
        Some(IDYLL_STABLE_NAME),
        true,
        |_| {},
    );
    fake
}

#[test]
fn idyll_failing_stops_the_bundle_before_anything_else() {
    let fake = broken_idyll();
    let mut h = Home::new("bundle-idyll-fails");
    let e = h.run(&fake, |m| m.install_bundle(None, false)).unwrap_err();
    assert!(e.contains("holds no idyll"), "{e}");
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(h.names(Lang::IdyllFmt).is_empty());

    // And so does one whose runtime no release meets.
    let fake = Fake::new();
    fake.glade("v0.4.0", Some("v0.4.0"), true);
    let req = Some("glade nightly 2026-11-27\n");
    fake.idyll("v0.1.0-alpha", IDYLL_STABLE_NAME, req);
    let mut h = Home::new("bundle-glade-fails");
    let e = h.run(&fake, |m| m.install_bundle(None, false)).unwrap_err();
    assert!(e.contains("no glade release is one"), "{e}");
    assert!(h.names(Lang::Idyll).is_empty());
}

#[test]
fn a_tool_not_published_is_passed_over_where_github_would_not_say_what_a_release_holds() {
    // GitHub refuses, as at its rate limit: the release is known by its tag
    // alone, so whether it holds idyll-fmt is found out by asking for it.
    let fake = Fake::new();
    fake.idyll("v0.1.0-alpha", IDYLL_STABLE_NAME, None);
    *fake.failing.borrow_mut() = Some(LookupError::Failed("rate limited".into()));
    let mut h = Home::new("bundle-unknown-assets");
    let bundled = h
        .run(&fake, |m| m.install_bundle(Some("v0.1.0-alpha"), false))
        .unwrap();
    let said = steps(&bundled);
    assert_eq!(said[0].1, "installed stable-0.1.0-alpha");
    assert!(
        said[1]
            .1
            .starts_with("skipped: idyll-fmt is not yet available"),
        "{}",
        said[1].1
    );
    assert!(bundled.failed().is_empty());
}

#[test]
fn a_copy_that_fails_leaves_what_was_there() {
    let dir = scratch_dir("idyllup-place-fails").unwrap();
    let dest = dir.join("idyllup");
    write(&dest, "the old one");
    let e = toolchain::place(&dir.join("not-there"), &dest).unwrap_err();
    assert!(e.contains("could not write"), "{e}");
    assert_eq!(read(&dest), "the old one");
    // Nothing is left beside it.
    let left: Vec<String> = std::fs::read_dir(&*dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["idyllup"]);
    // And one that works replaces it whole.
    write(&dir.join("new"), "the new one");
    toolchain::place(&dir.join("new"), &dest).unwrap();
    assert_eq!(read(&dest), "the new one");
}

// Runtimes: what an Idyll's `requires` names is installed beside it and
// linked, one runtime at a time.

#[test]
fn each_runtime_an_idyll_names_is_installed_and_linked_beside_it() {
    let fake = Fake::new();
    fake.runtime(Lang::Glade, NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.runtime(Lang::Silo, NIGHTLY_TAG, Some(NIGHTLY_B), false);
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27\nsilo nightly 2026-11-29\n"),
    );
    let mut h = Home::new("two-runtimes");
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    let also: Vec<(Lang, String)> = out.also.iter().map(|b| (b.lang, b.name.clone())).collect();
    assert_eq!(
        also,
        [
            (Lang::Glade, "nightly-2026-11-28-84c9bd8".to_string()),
            (Lang::Silo, "nightly-2026-11-29-0adc4ed".to_string())
        ]
    );
    for rt in [Lang::Glade, Lang::Silo] {
        // Each the default, as there was none, and in bin.
        assert!(h.bin().join(rt.exe()).is_file(), "{}", rt.name());
        assert_eq!(
            linked_runtime(&h.bin(), Lang::Idyll, rt).unwrap(),
            absolute(&h.bin().join(rt.exe()))
        );
        let dir = toolchain_dir(&h.home, Lang::Idyll, "nightly-2026-11-30-1234abc");
        assert!(linked_runtime(&dir, Lang::Idyll, rt).is_some());
    }
    // Taking away a runtime the Idyll needs is refused, as for any.
    let e = h
        .run(&fake, |m| {
            m.remove(Lang::Silo, "nightly-2026-11-29-0adc4ed", false)
        })
        .unwrap_err();
    assert!(
        e.contains("idyll nightly-2026-11-30-1234abc needs silo"),
        "{e}"
    );
    // And installed again, nothing more is brought.
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    assert!(out.also.is_empty(), "{:?}", out.also);
}

#[test]
fn an_idyll_whose_runtime_has_no_release_to_be_had_is_not_installed() {
    // Glade and Silo are published: an Idyll is not installed without a
    // runtime it names, as it could run none of its programs on it.
    let fake = Fake::new();
    fake.runtime(Lang::Glade, NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27\nsilo nightly 2026-11-27\n"),
    );
    let mut h = Home::new("runtime-missing");
    let e = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap_err();
    assert!(e.contains("needs silo nightly 2026-11-27"), "{e}");
    assert!(e.contains("no silo release is one"), "{e}");
    assert!(e.contains("so nothing was installed"), "{e}");
    assert!(!e.contains("not yet available"), "{e}");
    assert!(h.names(Lang::Idyll).is_empty());
    assert!(!h.bin().join(exe("idyll")).exists());
    assert!(!h.bin().join("idyll.silo").exists());
    let left: Vec<_> = std::fs::read_dir(lang_dir(&h.home, Lang::Idyll))
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "left behind: {left:?}");

    // Once Silo's release is there, installing again brings it, and the
    // Idyll with it.
    fake.runtime(Lang::Silo, NIGHTLY_TAG, Some(NIGHTLY_A), false);
    h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    assert!(h.bin().join(exe("idyll")).is_file());
    assert!(h.bin().join("idyll.glade").is_file());
    assert!(h.bin().join("idyll.silo").is_file());
}

/// The runtime `idyll` in `dir` runs, found as `idyll` finds it with no
/// variable naming one (Idyll's `runtime::executable`): the first line of
/// the link file beside it, `idyll.<runtime>`, if that names a file; else
/// the runtime beside it.
fn runtime_idyll_finds(dir: &Path, runtime: Lang) -> Option<PathBuf> {
    let linked = std::fs::read_to_string(dir.join(format!("idyll.{}", runtime.name())))
        .ok()
        .and_then(|text| text.lines().next().map(|l| PathBuf::from(l.trim())))
        .filter(|p| p.is_file());
    linked.or_else(|| Some(dir.join(runtime.exe())).filter(|p| p.is_file()))
}

#[test]
fn an_idyll_requiring_the_published_runtimes_gets_both_and_links_idyll_reads() {
    // What Idyll's release/requires says, and the runtimes' releases as
    // they are named: `nightly <day> <commit>`, under the tag `nightly`.
    let fake = Fake::new();
    fake.runtime(
        Lang::Glade,
        NIGHTLY_TAG,
        Some("nightly 2026-12-21 235e26b"),
        false,
    );
    fake.runtime(
        Lang::Silo,
        NIGHTLY_TAG,
        Some("nightly 2026-12-21 b8ea51d"),
        false,
    );
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-12-22 1234abc",
        Some("glade nightly 2026-12-21\nsilo nightly 2026-12-21\n"),
    );
    let mut h = Home::new("published-runtimes");
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    let also: Vec<(Lang, String)> = out.also.iter().map(|b| (b.lang, b.name.clone())).collect();
    assert_eq!(
        also,
        [
            (Lang::Glade, "nightly-2026-12-21-235e26b".to_string()),
            (Lang::Silo, "nightly-2026-12-21-b8ea51d".to_string())
        ]
    );
    let toolchain = toolchain_dir(&h.home, Lang::Idyll, "nightly-2026-12-22-1234abc");
    for rt in [Lang::Glade, Lang::Silo] {
        // In bin, beside the default idyll, and beside its own copy under
        // toolchains/: a link whose first line is the runtime's absolute
        // path, the runtime idyll then runs.
        for dir in [h.bin(), toolchain.clone()] {
            let found = runtime_idyll_finds(&dir, rt).unwrap();
            assert!(found.is_absolute(), "{}", found.display());
            assert_eq!(found, absolute(&h.bin().join(rt.exe())));
            assert_eq!(
                read(&found),
                format!(
                    "{} nightly 2026-12-21 {}",
                    rt.name(),
                    if rt == Lang::Glade {
                        "235e26b"
                    } else {
                        "b8ea51d"
                    }
                )
            );
        }
    }

    // An Idyll that needs a newer runtime than any release is not
    // installed, and leaves the one there as it was.
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-12-23 5678def",
        Some("glade nightly 2026-12-22\nsilo nightly 2026-12-21\n"),
    );
    let e = h.update(&fake, Lang::Idyll).unwrap_err();
    assert!(e.contains("needs glade nightly 2026-12-22"), "{e}");
    assert_eq!(h.names(Lang::Idyll), ["nightly-2026-12-22-1234abc"]);
    assert!(runtime_idyll_finds(&h.bin(), Lang::Glade).is_some());
}

#[test]
fn a_runtime_idyllup_does_not_know_is_said_and_left_to_whoever_installs_it() {
    let fake = Fake::new();
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("spruce nightly 2026-11-27\n"),
    );
    let mut h = Home::new("runtime-unknown");
    let out = h.install(&fake, Lang::Idyll, Some("nightly")).unwrap();
    assert!(out.also.is_empty());
    assert!(h.bin().join(exe("idyll")).is_file());
    let said = h.said();
    assert!(
        said.contains("needs spruce nightly 2026-11-27, which is not a runtime idyllup installs"),
        "{said}"
    );
    assert!(said.contains("it knows glade, silo"), "{said}");
    for rt in Lang::runtimes() {
        assert!(link_file(Lang::Idyll, rt).is_some());
        assert!(!h.bin().join(link_file(Lang::Idyll, rt).unwrap()).exists());
    }
    // A tool with no `requires` has no link files at all.
    assert_eq!(link_file(Lang::IdyllFmt, Lang::Glade), None);
    assert_eq!(link_file(Lang::Idyll, Lang::IdyllFmt), None);
}

/// Idyll 0.1.0-alpha's `requires`: it ran its programs on Meadow's
/// `meadow`, which idyllup never installed.
const ON_MEADOW: &str = "meadow nightly 2026-11-27\n";

/// A stable Idyll on Meadow and a nightly one on Glade, with a Glade for it.
fn stable_on_meadow() -> Fake {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-12-03 e680379",
        Some(ON_MEADOW),
    );
    fake.idyll(
        NIGHTLY_TAG,
        "nightly 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27\n"),
    );
    fake
}

#[test]
fn a_stable_idyll_on_a_runtime_idyllup_does_not_install_is_passed_over_for_the_nightly() {
    let fake = stable_on_meadow();
    let mut h = Home::new("idyll-on-meadow");
    let out = h.install(&fake, Lang::Idyll, None).unwrap();
    assert_eq!(out.build.name, "nightly-2026-11-30-1234abc");
    assert_eq!(h.names(Lang::Idyll), ["nightly-2026-11-30-1234abc"]);
    assert_eq!(
        h.default_name(Lang::Glade).unwrap(),
        "nightly-2026-11-28-84c9bd8"
    );
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll nightly 2026-11-30 1234abc"
    );
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
    let said = h.said();
    assert!(said.contains("needs meadow nightly 2026-11-27"), "{said}");
    assert!(said.contains("could not run programs"), "{said}");
    assert!(
        said.contains("installing the newest nightly idyll instead"),
        "{said}"
    );
}

#[test]
fn an_update_of_a_stable_idyll_on_meadow_already_installed_moves_it_to_the_nightly() {
    let fake = stable_on_meadow();
    let mut h = Home::new("idyll-meadow-update");
    // As idyllup 0.1.0 left it: installed, with a warning, and the default.
    h.install(&fake, Lang::Idyll, Some("0.1.0-alpha")).unwrap();
    assert_eq!(
        h.default_name(Lang::Idyll).unwrap(),
        "stable-0.1.0-alpha-2026-12-03-e680379"
    );
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Stable);
    assert!(h.said().contains("install that yourself"), "{}", h.said());

    let out = h.update(&fake, Lang::Idyll).unwrap();
    assert_eq!(out.build.name, "nightly-2026-11-30-1234abc");
    assert_eq!(out.removed, ["stable-0.1.0-alpha-2026-12-03-e680379"]);
    assert_eq!(h.names(Lang::Idyll), ["nightly-2026-11-30-1234abc"]);
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        "idyll nightly 2026-11-30 1234abc"
    );
}

#[test]
fn a_stable_idyll_on_meadow_asked_for_by_its_version_is_still_installed() {
    let fake = stable_on_meadow();
    let mut h = Home::new("idyll-meadow-asked");
    let out = h.install(&fake, Lang::Idyll, Some("0.1.0-alpha")).unwrap();
    assert_eq!(out.build.name, "stable-0.1.0-alpha-2026-12-03-e680379");
    assert!(out.also.is_empty());
    assert!(h.said().contains("install that yourself"), "{}", h.said());
}

/// A stable Idyll with no build for this machine -- as 0.1.0-alpha has
/// none for Android -- beside a nightly and an edge that each have one, and
/// a Glade for them.
fn stable_without_a_build_here() -> Fake {
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    let req = Some("glade nightly 2026-11-27\n");
    fake.idyll("v0.1.0-alpha", IDYLL_STABLE_NAME, req);
    fake.lacks_build(Lang::Idyll, "v0.1.0-alpha");
    fake.idyll(NIGHTLY_TAG, IDYLL_NIGHTLY_NAME, req);
    fake.idyll(crate::EDGE_TAG, EDGE_A, req);
    fake
}

#[test]
fn a_stable_release_with_no_build_here_is_passed_over_for_the_nightly_and_said() {
    let fake = stable_without_a_build_here();
    let mut h = Home::new("stable-no-build");
    let out = h.install(&fake, Lang::Idyll, None).unwrap();
    assert_eq!(out.build.name, "nightly-2026-12-04-924dad4");
    assert_eq!(h.names(Lang::Idyll), ["nightly-2026-12-04-924dad4"]);
    assert_eq!(
        read(&h.bin().join(exe("idyll"))),
        format!("idyll {IDYLL_NIGHTLY_NAME}")
    );
    // Followed from then on, as a stable passed over for running on Meadow
    // is: an update brings newer nightlies, and stable is gone back to by
    // asking for it.
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
    let said = h.said();
    assert!(
        said.contains(&format!("has no build for {TARGET}")),
        "{said}"
    );
    assert!(
        said.contains("installing the newest nightly idyll instead"),
        "{said}"
    );
    assert!(said.contains("idyllup default stable"), "{said}");

    // An update after it stays on the nightly, and finds nothing new.
    let again = h.update(&fake, Lang::Idyll).unwrap();
    assert!(!again.changed);
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Nightly);
}

#[test]
fn a_stable_release_with_no_build_here_falls_back_to_the_edge_when_the_nightly_has_none() {
    let fake = stable_without_a_build_here();
    fake.lacks_build(Lang::Idyll, NIGHTLY_TAG);
    let mut h = Home::new("stable-no-build-edge");
    let out = h.install(&fake, Lang::Idyll, None).unwrap();
    assert_eq!(out.build.name, "edge-2026-12-12-8e4f814");
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Edge);
    let said = h.said();
    assert!(said.contains("the newest nightly has none"), "{said}");
    assert!(
        said.contains("installing the newest edge idyll instead"),
        "{said}"
    );
}

#[test]
fn with_no_build_here_on_any_channel_nothing_is_installed_and_each_is_said() {
    let fake = stable_without_a_build_here();
    fake.lacks_build(Lang::Idyll, NIGHTLY_TAG);
    fake.lacks_build(Lang::Idyll, crate::EDGE_TAG);
    let mut h = Home::new("stable-no-build-anywhere");
    let e = h.install(&fake, Lang::Idyll, None).unwrap_err();
    assert!(e.contains(&format!("has no build for {TARGET}")), "{e}");
    assert!(e.contains("nor does the newest nightly or edge"), "{e}");
    assert!(h.names(Lang::Idyll).is_empty());
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Stable);
}

#[test]
fn stable_asked_for_by_name_with_no_build_here_is_not_passed_over_but_says_how() {
    let fake = stable_without_a_build_here();
    let mut h = Home::new("stable-asked-no-build");
    let e = h.install(&fake, Lang::Idyll, Some("stable")).unwrap_err();
    assert!(e.contains(&format!("has no build for {TARGET}")), "{e}");
    assert!(e.contains("`idyllup install nightly`"), "{e}");
    assert!(h.names(Lang::Idyll).is_empty());

    // Nor is a version asked for.
    let e = h
        .install(&fake, Lang::Idyll, Some("0.1.0-alpha"))
        .unwrap_err();
    assert!(e.contains(&format!("has no build for {TARGET}")), "{e}");
    assert!(h.names(Lang::Idyll).is_empty());
}

#[test]
fn an_update_of_an_installed_stable_whose_newest_has_no_build_here_keeps_it() {
    // The fallback is for a machine with no Idyll: one with a stable
    // installed keeps it until the newer stable has a build for it.
    let fake = Fake::new();
    fake.glade(NIGHTLY_TAG, Some(NIGHTLY_A), false);
    let req = Some("glade nightly 2026-11-27\n");
    fake.idyll("v0.1.0", "stable 0.1.0 2026-12-20 aaaaaaa", req);
    fake.idyll(NIGHTLY_TAG, IDYLL_NIGHTLY_NAME, req);
    let mut h = Home::new("stable-update-no-build");
    h.install(&fake, Lang::Idyll, None).unwrap();
    assert_eq!(
        h.default_name(Lang::Idyll).unwrap(),
        "stable-0.1.0-2026-12-20-aaaaaaa"
    );
    fake.idyll("v0.2.0", "stable 0.2.0 2026-12-28 bbbbbbb", req);
    fake.lacks_build(Lang::Idyll, "v0.2.0");
    let out = h.update(&fake, Lang::Idyll).unwrap();
    assert!(!out.changed);
    assert_eq!(
        h.default_name(Lang::Idyll).unwrap(),
        "stable-0.1.0-2026-12-20-aaaaaaa"
    );
    assert_eq!(channel(&h.home, Lang::Idyll), Channel::Stable);
}

#[test]
fn the_bundle_on_a_stable_with_no_build_here_takes_its_tools_from_the_nightly() {
    let fake = stable_without_a_build_here();
    fake.idyll_fmt(NIGHTLY_TAG, IDYLL_NIGHTLY_NAME);
    let mut h = Home::new("bundle-stable-no-build");
    let bundled = h.run(&fake, |m| m.install_bundle(None, false)).unwrap();
    let said = steps(&bundled);
    assert_eq!(
        said,
        [
            ("idyll", "installed nightly-2026-12-04-924dad4".to_string()),
            (
                "idyll-fmt",
                "installed nightly-2026-12-04-924dad4".to_string()
            ),
        ]
    );
    assert!(bundled.failed().is_empty());
}
