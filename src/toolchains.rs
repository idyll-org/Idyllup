//! Toolchains side by side: more than one of each tool installed, one of
//! them the default.
//!
//! ```text
//! ~/.idyll/
//!   bin/                              on the PATH: each tool's default
//!     idyll  idyll.glade  idyll.silo
//!     glade  silo
//!     idyllup
//!   env                               the PATH line shell profiles source
//!   toolchains/
//!     idyll/
//!       default  channel              the default's name, the channel followed
//!       nightly-2026-11-30-0adc4ed/   idyll, requires, idyll.<runtime>, record
//!     glade/
//!       nightly-2026-12-21-1a2b3c4/   glade, record
//!   git/  cache/  learn/ ...          idyll's own, which idyllup leaves alone
//! ```
//!
//! **Names.** A toolchain is named for what it was built from, so that two
//! builds never share a directory: `stable-0.4.0` for a release whose tag
//! does not move, and, for one published under a tag that does -- every
//! nightly, and Idyll's stable `v0.1.0-alpha` -- the words of its release's
//! name joined with `-`: `nightly-2026-11-28-84c9bd8`,
//! `stable-0.1.0-alpha-2026-11-30-0adc4ed`. Binaries installed with `--from`
//! are `local`, one of them, replaced by the next. A moving tag's older
//! builds are gone from GitHub once it moves, so the only copy of one is the
//! one installed here.
//!
//! **The default is copied into `bin`**, never linked or shimmed, so that a
//! program finds what it ships beside its own executable. An `idyll` already
//! in `bin` with nothing under `toolchains/` -- one the build-from-source
//! install script put there -- is the default, named `legacy`; it is copied
//! under `toolchains/` only when another is about to take its place in
//! `bin` and it is to be kept -- by `install` or `default`, not `update`.
//!
//! **`install` keeps, `update` replaces.** Installing a toolchain leaves the
//! default it replaces installed beside it. Updating a tool replaces its
//! default with the newest of its channel and takes the one it replaced
//! away, as an update always has -- unless an Idyll still needs it.
//!
//! **Runtimes (the hook).** An Idyll's archive carries a `requires` file
//! naming the runtime builds it needs (see [`crate::requires`]): `glade
//! nightly 2026-12-21`, `silo 0.1.0`. When no installed runtime meets it,
//! one that does is installed beside the Idyll ([`Manager::ensure_runtimes`]);
//! a runtime no release publishes yet is warned of, not an error, so that
//! the Idyll is installed all the same. Beside every `idyll` is then, for
//! each runtime it names, `idyll.<runtime>`: the path of the runtime's
//! executable it is to run -- the default one in `bin` when that meets what
//! it requires, and otherwise an installed one that does. They are written
//! again whenever the runtimes installed, or their defaults, change.

use crate::lang::{Kind, Lang, Support, exe};
use crate::release::{Download, LookupError, Release, Releases, find};
use crate::requires::{self, Candidate, Requires};
use crate::toolchain::{self, Placed};
use crate::{Channel, Provenance, Record, read_record, write_record};
use std::path::{Path, PathBuf};

/// The directory of every language's toolchains, in `home`.
pub fn toolchains_dir(home: &Path) -> PathBuf {
    home.join("toolchains")
}

/// The directory of `lang`'s toolchains.
pub fn lang_dir(home: &Path, lang: Lang) -> PathBuf {
    toolchains_dir(home).join(lang.name())
}

/// The directory of `lang`'s toolchain `name`.
pub fn toolchain_dir(home: &Path, lang: Lang, name: &str) -> PathBuf {
    lang_dir(home, lang).join(name)
}

/// The file naming `lang`'s default toolchain.
fn default_file(home: &Path, lang: Lang) -> PathBuf {
    lang_dir(home, lang).join("default")
}

/// The file naming the channel `lang` follows.
fn channel_file(home: &Path, lang: Lang) -> PathBuf {
    lang_dir(home, lang).join("channel")
}

/// The file beside a language's executable naming the `runtime` it runs:
/// `idyll.glade`. `None` for a tool that runs none.
pub fn link_file(lang: Lang, runtime: Lang) -> Option<String> {
    (lang.info().requires.is_some() && runtime.kind() == Kind::Runtime)
        .then(|| format!("{}.{}", lang.name(), runtime.name()))
}

/// Name `name` `lang`'s default in its default file.
fn write_default(home: &Path, lang: Lang, name: &str) -> Result<(), String> {
    let file = default_file(home, lang);
    std::fs::write(
        &file,
        format!("{name}\n# Written by idyllup: the toolchain in bin.\n"),
    )
    .map_err(|e| format!("could not write {}: {e}", file.display()))
}

/// The channel `lang` follows: `stable` until `idyllup default` says
/// otherwise.
pub fn channel(home: &Path, lang: Lang) -> Channel {
    std::fs::read_to_string(channel_file(home, lang))
        .ok()
        .and_then(|text| text.lines().next().and_then(|l| Channel::named(l.trim())))
        .unwrap_or(Channel::Stable)
}

/// Have `lang` follow `channel` from now on.
pub fn set_channel(home: &Path, lang: Lang, channel: Channel) -> Result<(), String> {
    let file = channel_file(home, lang);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    }
    std::fs::write(
        &file,
        format!(
            "{}\n# Written by idyllup: the channel `idyllup update` follows.\n",
            channel.name()
        ),
    )
    .map_err(|e| format!("could not record the channel: {e}"))
}

/// A release's name, when it says the day and commit it was built from:
/// `nightly 2026-11-28 84c9bd8`, `stable 0.1.0-alpha 2026-11-30 0adc4ed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dated<'a> {
    /// Its first word: `nightly`, `stable`.
    pub channel: &'a str,
    pub version: Option<&'a str>,
    pub date: &'a str,
    /// Its last word, the commit: what tells one build of a moving tag from
    /// the next.
    pub commit: &'a str,
}

/// `name` read as a [`Dated`] one, if it is one.
pub fn dated(name: &str) -> Option<Dated<'_>> {
    let words: Vec<&str> = name.split_whitespace().collect();
    let (channel, version, date, commit) = match words.as_slice() {
        [c, d, k] => (*c, None, *d, *k),
        [c, v, d, k] => (*c, Some(*v), *d, *k),
        _ => return None,
    };
    let hex = commit.len() >= 7 && commit.chars().all(|c| c.is_ascii_hexdigit());
    (Channel::named(channel).is_some() && requires::is_date(date) && hex).then_some(Dated {
        channel,
        version,
        date,
        commit,
    })
}

/// Whether `name` will do as a toolchain's directory name: what a tag may
/// be, and so nothing that reaches elsewhere; and nothing a file system
/// takes for something else.
///
/// Not hidden (`.`), which is how a directory being laid out or taken away
/// is named; not ending in `.old`, which a idyllup before named one being
/// taken away; not a name Windows keeps for a device (`CON`, `NUL`, `COM0`
/// to `COM9`, `LPT0` to `LPT9`, with or without an extension), nor ending in a `.`, which Windows drops;
/// and not, in any case, since a file system may not tell cases apart, the
/// name of a file kept beside the toolchains or a channel's name.
pub fn valid_name(name: &str) -> bool {
    if !crate::valid_tag(name) || name.starts_with('.') || name.ends_with(['.', ' ']) {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".old")
        || ["default", "channel", crate::RECORD].contains(&lower.as_str())
        || Channel::named(&lower).is_some()
    {
        return false;
    }
    !crate::windows_device(&lower)
}

/// What the toolchain of the release `tag`, called `release_name`, is
/// named: see the module's documentation.
pub fn toolchain_name(tag: &str, release_name: Option<&str>) -> String {
    if let Some(name) = release_name.filter(|n| dated(n).is_some()) {
        let joined = shown_name(tag, name)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-");
        if valid_name(&joined) {
            return joined;
        }
    }
    match fixed_version(tag) {
        Some(v) => format!("stable-{v}"),
        None => tag.to_string(),
    }
}

/// A dated release name as it is shown: for a channel's moving tag, with
/// that channel as its first word. The edge build is named as a nightly is
/// (see [`crate::EDGE_TAG`]), and is shown, and its toolchain named, as
/// `edge 2026-12-12 8e4f814`.
pub fn shown_name(tag: &str, release_name: &str) -> String {
    match (Channel::of_tag(tag), dated(release_name)) {
        (Some(ch), Some(d)) if d.channel != ch.name() => {
            let rest = release_name
                .trim_start()
                .strip_prefix(d.channel)
                .unwrap_or(release_name);
            format!("{}{rest}", ch.name())
        }
        _ => release_name.to_string(),
    }
}

/// The version a tag that names one is: `0.4.0` of `v0.4.0`.
fn fixed_version(tag: &str) -> Option<&str> {
    tag.strip_prefix('v')
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

/// Something said while working.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Info(String),
    Warn(String),
    /// How the download of a component, named first, is going.
    Download(String, Download),
    /// A component is installed: this many bytes of it.
    Installed {
        component: String,
        size: u64,
    },
}

/// One installed toolchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub lang: Lang,
    pub name: String,
    /// Where it came from, where that was recorded.
    pub record: Option<Record>,
    /// Its directory under `toolchains/`, or `None` for one that is only in
    /// `bin`: one put there by hand or by Idyll's install script, before any
    /// by side.
    pub dir: Option<PathBuf>,
    /// Whether it is the one in `bin`.
    pub default: bool,
}

impl Build {
    fn dated(&self) -> Option<Dated<'_>> {
        self.record.as_ref()?.name.as_deref().and_then(dated)
    }

    /// Its channel: `None` for a local build.
    pub fn channel(&self) -> Option<Channel> {
        // A channel's own tag says first: an edge build's release is named
        // as a nightly's is.
        if let Provenance::Release(tag) = &self.record.as_ref()?.provenance
            && let Some(ch) = Channel::of_tag(tag)
        {
            return Some(ch);
        }
        if let Some(d) = self.dated() {
            return Channel::named(d.channel);
        }
        match &self.record.as_ref()?.provenance {
            Provenance::Release(tag) if fixed_version(tag).is_some() => Some(Channel::Stable),
            _ => None,
        }
    }

    pub fn version(&self) -> Option<String> {
        if let Some(d) = self.dated() {
            return d.version.map(str::to_string);
        }
        match &self.record.as_ref()?.provenance {
            Provenance::Release(tag) => fixed_version(tag).map(str::to_string),
            Provenance::Local => None,
        }
    }

    /// The day it was built, for one whose release's name says so.
    pub fn date(&self) -> Option<String> {
        self.dated().map(|d| d.date.to_string())
    }

    /// The commit it was built from, for one whose release's name says so.
    pub fn commit(&self) -> Option<String> {
        self.dated().map(|d| d.commit.to_string())
    }

    /// Whether it is only in `bin`.
    pub fn legacy(&self) -> bool {
        self.dir.is_none()
    }

    /// Its executable: in its directory, or for one only in `bin`, there.
    pub fn exe(&self, home: &Path) -> PathBuf {
        match &self.dir {
            Some(dir) => dir.join(self.lang.exe()),
            None => crate::bin_dir(home).join(self.lang.exe()),
        }
    }

    /// Whether it meets `req`.
    pub fn meets(&self, req: &Requires) -> bool {
        let (version, date) = (self.version(), self.date());
        req.met_by(&Candidate {
            lang: self.lang.name(),
            channel: self.channel(),
            version: version.as_deref(),
            date: date.as_deref(),
        })
    }

    /// What it is, as a person reads it: `0.4.0`, `nightly 2026-11-28
    /// 84c9bd8`, `a local build`.
    pub fn describe(&self) -> String {
        match &self.record {
            None => "unrecorded".to_string(),
            Some(r) => match (&r.provenance, &r.name) {
                (Provenance::Local, _) => "a local build".to_string(),
                (Provenance::Release(tag), Some(name)) if dated(name).is_some() => {
                    shown_name(tag, name)
                }
                (Provenance::Release(tag), _) => tag.trim_start_matches('v').to_string(),
            },
        }
    }

    /// Whether it is the build `release` is.
    ///
    /// For a moving tag, by the commit in the release's name rather than
    /// the version, which does not change from one nightly to the next; for
    /// a tag that does not move, by the tag.
    fn is(&self, release: &Release) -> bool {
        let Some(r) = &self.record else {
            return false;
        };
        if r.provenance != Provenance::Release(release.tag.clone()) {
            return false;
        }
        match release.name.as_deref().and_then(dated) {
            Some(d) => self.commit().is_some_and(|c| c == d.commit),
            // A release whose name does not say its commit is the same build
            // only for a tag that does not move. One that does -- a nightly,
            // or what was installed by its commit -- is not known to be.
            None => Channel::of_tag(&release.tag).is_none() && self.dated().is_none(),
        }
    }

    /// Whether it is known to be a build of a tag that does not move:
    /// GitHub named its release, and the name says no commit. A build
    /// recorded without its release's name when GitHub would not say it is
    /// not known to be either: Idyll's version tags move.
    fn known_fixed(&self) -> bool {
        let Some(r) = &self.record else {
            return false;
        };
        let Provenance::Release(tag) = &r.provenance else {
            return false;
        };
        if Channel::of_tag(tag).is_some() {
            return false;
        }
        match &r.name {
            Some(name) => dated(name).is_none(),
            None => false,
        }
    }

    /// The build `release` would be, before it is downloaded: enough to ask
    /// whether it would meet a requirement.
    fn of_release(lang: Lang, release: &Release) -> Build {
        Build {
            lang,
            name: toolchain_name(&release.tag, release.name.as_deref()),
            record: Some(Record {
                provenance: Provenance::Release(release.tag.clone()),
                name: release.name.clone(),
            }),
            dir: None,
            default: false,
        }
    }
}

/// What is in `bin` with nothing under `toolchains/` naming it: one put
/// there by hand, or by Idyll's build-from-source install script, as a
/// [`Build`] named `legacy`, with no record.
fn legacy(home: &Path, lang: Lang) -> Option<Build> {
    let exe_path = crate::bin_dir(home).join(lang.exe());
    if !exe_path.is_file() {
        return None;
    }
    Some(Build {
        lang,
        name: "legacy".to_string(),
        record: None,
        dir: None,
        default: true,
    })
}

/// The name in `lang`'s default file, if it names a toolchain that is there
/// and is the one in `bin`.
fn verified_default(home: &Path, lang: Lang) -> Option<String> {
    let text = std::fs::read_to_string(default_file(home, lang)).ok()?;
    let name = text.lines().next()?.trim().to_string();
    if !valid_name(&name) {
        return None;
    }
    let dir = toolchain_dir(home, lang, &name);
    if !dir.join(lang.exe()).is_file() || !crate::bin_dir(home).join(lang.exe()).is_file() {
        return None;
    }
    Some(name)
}

/// Every toolchain of `lang` installed in `home`, by name, the default
/// among them -- one only in `bin` too.
pub fn installed(home: &Path, lang: Lang) -> Vec<Build> {
    // idyllup is the program in `bin`, and has no toolchains.
    if !lang.has_toolchains() {
        return Vec::new();
    }
    let default = verified_default(home, lang);
    let mut builds: Vec<Build> = std::fs::read_dir(lang_dir(home, lang))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let dir = e.path();
            (valid_name(&name) && dir.join(lang.exe()).is_file()).then(|| Build {
                lang,
                default: default.as_deref() == Some(name.as_str()),
                record: read_record(&dir.join(crate::RECORD)),
                name,
                dir: Some(dir),
            })
        })
        .collect();
    if default.is_none()
        && let Some(b) = legacy(home, lang)
    {
        builds.push(b);
    }
    builds.sort_by(|a, b| a.name.cmp(&b.name));
    builds
}

/// `lang`'s default toolchain, if it has one.
pub fn default_build(home: &Path, lang: Lang) -> Option<Build> {
    installed(home, lang).into_iter().find(|b| b.default)
}

/// Every toolchain of every language.
pub fn list(home: &Path) -> Vec<Build> {
    Lang::all().flat_map(|l| installed(home, l)).collect()
}

/// The newest of `builds`: the latest day, then the highest version, and of
/// builds alike in both, the last by name -- whatever order they come in.
fn newest<'a>(builds: impl Iterator<Item = &'a Build>) -> Option<&'a Build> {
    builds.max_by(|a, b| {
        a.date()
            .cmp(&b.date())
            .then_with(|| match (a.version(), b.version()) {
                (Some(x), Some(y)) if x == y => std::cmp::Ordering::Equal,
                (Some(x), Some(y)) if requires::at_least(&x, &y) => std::cmp::Ordering::Greater,
                (Some(_), Some(_)) => std::cmp::Ordering::Less,
                (x, y) => x.cmp(&y),
            })
            .then_with(|| a.name.cmp(&b.name))
    })
}

/// Why a `requires` file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unread {
    said: String,
}

/// What `requires` in `dir` asks: nothing, if there is no such file.
fn requires_in(dir: &Path, lang: Lang) -> Result<Requires, Unread> {
    let Some(name) = lang.info().requires else {
        return Ok(Requires::default());
    };
    let file = dir.join(name);
    let bytes = match std::fs::read(&file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Requires::default()),
        Err(e) => {
            return Err(Unread {
                said: format!("could not read {}: {e}", file.display()),
            });
        }
    };
    match requires::decode(&bytes) {
        Ok(text) => Ok(requires::parse(&text)),
        Err(encoding) => Err(Unread {
            said: format!(
                "{} is {encoding} text, and a `{name}` file is to be UTF-8",
                file.display()
            ),
        }),
    }
}

/// What `requires` in `dir` asks, taken as nothing where it cannot be read.
fn requires_or_nothing(dir: &Path, lang: Lang) -> Requires {
    requires_in(dir, lang).unwrap_or_default()
}

/// The `runtime` a toolchain that asks `req` is to run, and whether it
/// meets `req`: the default when it does, and otherwise the newest
/// installed one that does, other than `without`.
fn runtime_for(
    home: &Path,
    runtime: Lang,
    req: &Requires,
    without: Option<&str>,
) -> (PathBuf, bool) {
    let in_bin = absolute(&crate::bin_dir(home).join(runtime.exe()));
    if !req.asks_of(runtime.name()) {
        return (in_bin, true);
    }
    let builds: Vec<Build> = installed(home, runtime)
        .into_iter()
        .filter(|b| Some(b.name.as_str()) != without)
        .collect();
    if builds.iter().any(|b| b.default && b.meets(req)) {
        return (in_bin, true);
    }
    match newest(
        builds
            .iter()
            .filter(|b| !b.default && !b.legacy() && b.meets(req)),
    ) {
        Some(b) => (absolute(&b.exe(home)), true),
        None => (in_bin, false),
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// What a link file says: the runtime's path, then a comment.
fn link_text(runtime: Lang, path: &Path) -> String {
    format!(
        "{}\n# Written by idyllup: the {} this runs.\n",
        path.display(),
        runtime.name()
    )
}

/// The `runtime` the link file in `dir` names.
pub fn linked_runtime(dir: &Path, lang: Lang, runtime: Lang) -> Option<PathBuf> {
    let file = dir.join(link_file(lang, runtime)?);
    let text = std::fs::read_to_string(file).ok()?;
    text.lines().next().map(|l| PathBuf::from(l.trim()))
}

/// What a language's toolchain is to be installed as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Become {
    /// The default: what the person asked for.
    Default,
    /// The default only if there is none: a runtime installed for an Idyll,
    /// which must not take the place of the one a person chose.
    DefaultIfNone,
}

/// What to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub lang: Lang,
    /// A channel, `stable`, `nightly` or `edge`, or a version or tag. `None` is the
    /// channel the language follows.
    pub wanted: Option<String>,
    /// Take the binaries from this directory instead of fetching a release.
    pub from: Option<PathBuf>,
    /// Install again even when it is already here.
    pub force: bool,
    /// Replace the default rather than keep it beside the new one.
    pub updating: bool,
}

impl Request {
    pub fn new(lang: Lang) -> Request {
        Request {
            lang,
            wanted: None,
            from: None,
            force: false,
            updating: false,
        }
    }
}

/// A release to install, and why GitHub would not say what it is, where it
/// would not: then it is known by its tag alone.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Resolved {
    release: Release,
    doubt: Option<String>,
    /// The tag its files are downloaded from, where that is not the
    /// release's own: see [`kept_build`].
    from: Option<String>,
}

impl From<Release> for Resolved {
    fn from(release: Release) -> Resolved {
        Resolved {
            release,
            doubt: None,
            from: None,
        }
    }
}

/// `channel`'s newest build of `lang` for `target`, where the channel's
/// newest release, `newest`, does not hold one yet: the release kept for that
/// target alone ([`Channel::target_tag`]), and the tag it is under. `None`
/// where `newest` holds one, or nothing is kept.
///
/// It is answered as the channel's own release is, under the channel's tag,
/// since that is what it was, and what it is again once `newest` is given its
/// build for `target`: the two are then one build, and not installed twice.
pub(crate) fn kept_build(
    releases: &dyn Releases,
    lang: Lang,
    channel: Channel,
    target: &str,
    newest: &Release,
) -> Result<Option<(Release, String)>, LookupError> {
    let asset = lang.asset(target);
    let Some(tag) = channel.target_tag(target) else {
        return Ok(None);
    };
    if newest.may_have(&asset) {
        return Ok(None);
    }
    let kept = match releases.lookup(lang.repo(), Some(&tag)) {
        Ok(kept) => kept,
        Err(LookupError::Missing(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    if !kept.may_have(&asset) || kept.name.as_deref().and_then(dated).is_none() {
        return Ok(None);
    }
    let release = Release {
        tag: newest.tag.clone(),
        ..kept
    };
    Ok(Some((release, tag)))
}

/// What an install did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The toolchain asked for, as it is now.
    pub build: Build,
    /// Whether anything was downloaded or put in place; `false` when it was
    /// all here already.
    pub changed: bool,
    /// Whether a release's idyllup was put in `bin` with it.
    pub idyllup: bool,
    /// Other toolchains installed for it: the runtimes an Idyll needs.
    pub also: Vec<Build>,
    /// Toolchains taken away: what an update replaced.
    pub removed: Vec<String>,
    /// What is to be said after the summary.
    pub notes: Vec<String>,
    /// Whether all that changed is that the default, which `bin` did not
    /// hold, was put there: what a remove that stopped part way left.
    pub repaired: bool,
}

/// The first idyllup that keeps toolchains side by side. One older than
/// this, put in `bin`, would not know of anything installed now.
pub const FIRST_WITH_TOOLCHAINS: &str = "0.1.0";

/// What the idyllup `file` says of its version, `idyllup <version>`, run
/// as it would be from `bin` -- copied under that name, for on Windows a
/// program runs by the name it has -- or why it would not say so.
fn idyllup_said(home: &Path, file: &Path) -> Result<String, String> {
    // In the home's scratch, where downloads go, not the system's temporary
    // directory, which may forbid running what is in it: a `/tmp` mounted
    // `noexec`, `%TEMP%` under AppLocker.
    let dir = crate::scratch_in(home, "idyllup-check")?;
    let copy = dir.join(crate::up_name());
    std::fs::copy(file, &copy).map_err(|e| format!("could not copy it to run it: {e}"))?;
    toolchain::make_runnable(&copy);
    match crate::version_of(&copy) {
        Some(said) if said.starts_with("idyllup ") && said.lines().count() == 1 => Ok(said),
        Some(said) => Err(format!(
            "it says `{}` of its version",
            crate::ui::printable(&said)
                .chars()
                .take(60)
                .collect::<String>()
        )),
        None => Err("it would not run, or say its version".to_string()),
    }
}

/// Whether `a` and `b` are the same, byte for byte.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.len() == y.len() => {
            matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
        }
        _ => false,
    }
}

/// What became of one tool of a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Installed, or found installed already.
    Installed(Outcome),
    /// In its language's archive -- idyllup -- and what became of it.
    WithLanguage(Came),
    /// Passed over, and why: not published yet, or not built here.
    Skipped(String),
    /// It failed, and why.
    Failed(String),
}

/// What became of a tool that comes in its language's archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Came {
    /// Put in `bin` with the language.
    Placed,
    /// The language was installed already, and nothing was put in place.
    Unchanged,
    /// The language was put in place, but not the archive's copy of this:
    /// it was older than the one running, or there was none.
    NotPlaced,
}

/// What [`Manager::install_bundle`] did, tool by tool, in the bundle's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundled {
    pub steps: Vec<(Lang, Step)>,
}

impl Bundled {
    /// The tools that failed.
    pub fn failed(&self) -> Vec<Lang> {
        self.steps
            .iter()
            .filter(|(_, s)| matches!(s, Step::Failed(_)))
            .map(|(l, _)| *l)
            .collect()
    }
}

/// What [`Manager::install_idyllup`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfUpdate {
    /// What the idyllup in `bin` said of its version before, and after.
    pub before: Option<String>,
    pub after: Option<String>,
    /// The release it came from.
    pub tag: String,
    /// Whether one was put in place.
    pub changed: bool,
}

impl SelfUpdate {
    /// What it did, in a line: `idyllup updated - idyllup 0.5.0 (from
    /// 0.4.0)`.
    pub fn said(&self) -> String {
        let now = self
            .after
            .clone()
            .unwrap_or_else(|| format!("idyllup of {}", self.tag));
        match (&self.before, self.changed) {
            (_, false) => format!("idyllup unchanged - {now}"),
            (Some(b), true) if Some(b) != self.after.as_ref() => {
                format!("idyllup updated - {now} (from {})", number(b))
            }
            (Some(_), true) => format!("idyllup reinstalled - {now}"),
            (None, true) => format!("idyllup installed - {now}"),
        }
    }
}

/// The operations on a `home`'s toolchains: what the command line runs, and
/// what anything else that manages them would.
pub struct Manager<'a> {
    pub home: PathBuf,
    /// The target whose builds are installed.
    pub target: String,
    pub releases: &'a dyn Releases,
    say: &'a mut dyn FnMut(Note),
    /// Whether a toolchain that needs a runtime idyllup does not install
    /// is refused rather than installed with a warning: so while the
    /// stable channel is followed, which then falls back to the nightly
    /// (see [`Manager::install_followed`]).
    refuse_unrunnable: bool,
    /// Whether the last refusal was for that reason.
    unrunnable: bool,
}

impl<'a> Manager<'a> {
    pub fn new(
        home: PathBuf,
        target: &str,
        releases: &'a dyn Releases,
        say: &'a mut dyn FnMut(Note),
    ) -> Manager<'a> {
        Manager {
            home,
            target: target.to_string(),
            releases,
            say,
            refuse_unrunnable: false,
            unrunnable: false,
        }
    }

    fn info(&mut self, msg: impl Into<String>) {
        (self.say)(Note::Info(msg.into()));
    }

    fn warn(&mut self, msg: impl Into<String>) {
        (self.say)(Note::Warn(msg.into()));
    }

    fn bin(&self) -> PathBuf {
        crate::bin_dir(&self.home)
    }

    /// Install what `req` asks for.
    pub fn install(&mut self, req: &Request) -> Result<Outcome, String> {
        if !req.lang.has_toolchains() {
            return Err(format!(
                "{} has no toolchains: `idyllup install {}` replaces the one in bin",
                req.lang.name(),
                req.lang.name()
            ));
        }
        if let Some(dir) = &req.from {
            return self.install_local(req, dir);
        }
        if let Some(e) = req.lang.unsupported(&self.target) {
            return Err(e);
        }
        self.tidy();
        // What an interrupted download left; this run holds the lock.
        crate::sweep_scratch(&self.home);
        let asked = req.wanted.as_deref();
        let asked_channel = asked.and_then(Channel::named);
        let channel = asked_channel.unwrap_or_else(|| channel(&self.home, req.lang));
        self.install_followed(
            req.lang,
            asked,
            channel,
            req.force,
            req.updating,
            asked_channel,
        )
        .map(|(_, out)| out)
    }

    /// Install the newest of `lang`'s `channel`, or the version `asked`.
    /// Answers the release it was installed from with what was done.
    ///
    /// A stable release that runs its programs on a runtime idyllup does not
    /// install -- Idyll 0.1.0-alpha, on Meadow's `meadow`, from before
    /// Glade and Silo -- would leave an `idyll` that runs nothing, so while
    /// the stable channel is followed such a release is passed over for the
    /// newest nightly, which is followed from then on, and that is said. One
    /// asked for by its version is installed with a warning, as before.
    fn install_followed(
        &mut self,
        lang: Lang,
        asked: Option<&str>,
        channel: Channel,
        force: bool,
        updating: bool,
        follow: Option<Channel>,
    ) -> Result<(Resolved, Outcome), String> {
        let resolved = self.resolve(lang, asked, channel)?;
        if channel == Channel::Stable
            && let Some(fallen_back) =
                self.stable_has_no_build(lang, asked, &resolved, force, updating)
        {
            return fallen_back;
        }
        let followed = asked.is_none_or(|a| Channel::named(a).is_some());
        self.refuse_unrunnable = channel == Channel::Stable && followed;
        self.unrunnable = false;
        let installed =
            self.install_release(lang, &resolved, force, Become::Default, updating, follow);
        self.refuse_unrunnable = false;
        match installed {
            Err(e) if std::mem::take(&mut self.unrunnable) => {
                self.warn(e);
                self.info(format!(
                    "installing the newest nightly {0} instead, and following the nightly \
                     channel (`idyllup default stable` goes back to stable releases)",
                    lang.name()
                ));
                let nightly = self.resolve(lang, None, Channel::Nightly)?;
                let out = self.install_release(
                    lang,
                    &nightly,
                    force,
                    Become::Default,
                    updating,
                    Some(Channel::Nightly),
                )?;
                Ok((nightly, out))
            }
            installed => installed.map(|out| (resolved, out)),
        }
    }

    /// What is done where the stable release `resolved` of `lang` has no
    /// build for this machine, or `None` where it has one and is installed
    /// as usual.
    ///
    /// Stable lags: an experimental target's builds -- Android's -- may come
    /// after the newest stable release was cut, and leaving such a machine
    /// with no Idyll at all, when the nightly has one, helps no one. So
    /// where stable is only the channel followed, not asked for, and no
    /// build of `lang` is installed, the newest nightly with a build here is
    /// installed in its place, or failing that the newest edge, and that
    /// channel followed from then on -- as a stable that would run nothing
    /// is passed over in [`Manager::install_followed`] -- and all of it is
    /// said. `idyllup default stable` goes back.
    ///
    /// Stable asked for by name, or a version asked for, is not passed
    /// over, and the error says how to have a nightly. Nor is it where a
    /// build is installed already: an update keeps it until the newer
    /// stable has a build here, as an update to any build not there yet
    /// does.
    fn stable_has_no_build(
        &mut self,
        lang: Lang,
        asked: Option<&str>,
        resolved: &Resolved,
        force: bool,
        updating: bool,
    ) -> Option<Result<(Resolved, Outcome), String>> {
        let asset = lang.asset(&self.target);
        if resolved.release.may_have(&asset) || lang.not_yet().is_some() {
            return None;
        }
        let why = self.no_build(lang, &resolved.release, &asset);
        if asked == Some(Channel::Stable.name()) {
            return Some(Err(format!(
                "{why}. `idyllup install nightly` installs the newest nightly build, \
                 which may have one"
            )));
        }
        if asked.is_some() || installed(&self.home, lang).iter().any(|b| b.default) {
            return None;
        }
        let mut looked = Vec::new();
        for ch in [Channel::Nightly, Channel::Edge] {
            let r = match self.resolve(lang, None, ch) {
                Ok(r) if r.release.may_have(&asset) => r,
                Ok(_) => {
                    looked.push(format!("the newest {} has none either", ch.name()));
                    continue;
                }
                Err(e) => {
                    looked.push(format!("the {} could not be looked up ({e})", ch.name()));
                    continue;
                }
            };
            self.warn(&why);
            for l in &looked {
                self.info(l);
            }
            self.info(format!(
                "installing the newest {0} {1} instead, and following the {0} channel \
                 (`idyllup default stable` goes back to stable releases, once one has \
                 a build for {2})",
                ch.name(),
                lang.name(),
                self.target
            ));
            let out = self.install_release(lang, &r, force, Become::Default, updating, Some(ch));
            return Some(out.map(|out| (r, out)));
        }
        Some(Err(format!(
            "{why}; nor does the newest nightly or edge build: {}",
            looked.join("; ")
        )))
    }

    /// Install the bundle, [`crate::lang::bundle`]: each language at
    /// `wanted` -- a channel -- and after it the tools of its release, from
    /// that same release, so that a tool is always of the build its language
    /// is. A language's `requires` is what keeps it and its runtimes agreed:
    /// an Idyll that the runtimes installed will not do for brings ones that
    /// will, beside them.
    ///
    /// A tool its release does not hold -- one no release publishes yet --
    /// is passed over and said to be, and so is a language not built for
    /// this machine, with its tools. A language that fails is said, and the
    /// rest still installed; only Idyll failing stops the bundle.
    pub fn install_bundle(&mut self, wanted: Option<&str>, force: bool) -> Result<Bundled, String> {
        self.tidy();
        crate::sweep_scratch(&self.home);
        let asked_channel = wanted.and_then(Channel::named);
        let mut steps = Vec::new();
        let bundle = crate::lang::bundle();
        for lang in bundle.iter().copied().filter(|l| l.info().with.is_none()) {
            let tools: Vec<Lang> = bundle
                .iter()
                .copied()
                .filter(|t| t.info().with == Some(lang))
                .collect();
            if let Some(why) = lang.unsupported(&self.target) {
                self.info(format!("passing over {}: {why}", lang.name()));
                for t in std::iter::once(lang).chain(tools.iter().copied()) {
                    steps.push((t, Step::Skipped(why.clone())));
                }
                continue;
            }
            // A version is Idyll's: other languages number theirs apart, and
            // take the channel it is of.
            let own = match asked_channel {
                Some(c) => Some(c.name()),
                None if lang == Lang::Idyll => wanted,
                None => None,
            };
            let ch = asked_channel.unwrap_or_else(|| channel(&self.home, lang));
            // Its tools come from the release it was installed from: the
            // nightly, where the stable one was passed over.
            let installed = self.install_followed(lang, own, ch, force, false, asked_channel);
            let (resolved, out) = match installed {
                Ok(done) => done,
                Err(e) if lang == Lang::Idyll => return Err(e),
                Err(e) => {
                    self.warn(format!("could not install {}: {e}", lang.name()));
                    let why = format!("{} was not installed", lang.name());
                    steps.push((lang, Step::Failed(e)));
                    for t in &tools {
                        steps.push((*t, Step::Skipped(why.clone())));
                    }
                    continue;
                }
            };
            let came = match (out.changed, out.idyllup) {
                (false, _) => Came::Unchanged,
                (true, true) => Came::Placed,
                (true, false) => Came::NotPlaced,
            };
            steps.push((lang, Step::Installed(out)));
            for tool in tools {
                if !tool.has_toolchains() {
                    // idyllup is in the language's archive, and was put in
                    // `bin` with it where it is not older than this one.
                    steps.push((tool, Step::WithLanguage(came)));
                    continue;
                }
                let asset = tool.asset(&self.target);
                if tool.unsupported(&self.target).is_some() || !resolved.release.may_have(&asset) {
                    let why = self.no_build(tool, &resolved.release, &asset);
                    self.info(format!("passing over {}: {why}", tool.name()));
                    steps.push((tool, Step::Skipped(why)));
                    continue;
                }
                match self.install_release(
                    tool,
                    &resolved,
                    force,
                    Become::Default,
                    false,
                    asked_channel,
                ) {
                    Ok(out) => steps.push((tool, Step::Installed(out))),
                    // GitHub would not say what the release holds, and a
                    // tool no release publishes yet was not in it: not
                    // published, rather than failed.
                    Err(e)
                        if resolved.release.assets.is_none()
                            && let Some(not_yet) = tool.not_yet() =>
                    {
                        let why = format!("{not_yet} (asked for, it was not there: {e})");
                        self.info(format!("passing over {}: {why}", tool.name()));
                        steps.push((tool, Step::Skipped(why)));
                    }
                    Err(e) => {
                        self.warn(format!("could not install {}: {e}", tool.name()));
                        steps.push((tool, Step::Failed(e)));
                    }
                }
            }
        }
        Ok(Bundled { steps })
    }

    /// The idyllup `idyllup update` brings: the newest build of the channel
    /// Idyll follows, so that a machine on edge has an edge idyllup as it
    /// has an edge Idyll. Where idyllup's own releases have no build of that
    /// channel for this machine, its newest stable release, as before there
    /// were any.
    fn followed_idyllup(&mut self) -> Result<Resolved, String> {
        let me = Lang::Idyllup;
        let followed = channel(&self.home, Lang::Idyll);
        if followed == Channel::Stable {
            return self.resolve(me, None, Channel::Stable);
        }
        let asset = me.asset(&self.target);
        match self.resolve(me, None, followed) {
            Ok(r) if r.release.may_have(&asset) => Ok(r),
            _ => {
                self.info(format!(
                    "idyllup has no {} build for {} yet, so its newest stable release \
                     is used",
                    followed.name(),
                    self.target
                ));
                self.resolve(me, None, Channel::Stable)
            }
        }
    }

    /// Put the idyllup of the release `wanted` -- a channel, a version or a
    /// tag; with nothing, the newest build of the channel Idyll follows,
    /// from idyllup's own releases ([`Manager::followed_idyllup`]) -- in
    /// `bin`, in place of the one there.
    ///
    /// What is downloaded is put in place only if it runs and says it is a
    /// idyllup: a download cut short, built for another machine, or an
    /// error page in its place would leave no idyllup to put it right with.
    /// It is the one there already when it is the same, byte for byte --
    /// every nightly of a version says the same version.
    ///
    /// The newest of a channel that is older than this idyllup is kept
    /// out, for it would not know of
    /// what this one installed. One asked for by its version is put in place
    /// with a warning -- that is how idyllup is pinned -- unless it is from
    /// before toolchains side by side ([`FIRST_WITH_TOOLCHAINS`]), which
    /// would not know of anything installed now: that only with `force`.
    pub fn install_idyllup(
        &mut self,
        wanted: Option<&str>,
        force: bool,
    ) -> Result<SelfUpdate, String> {
        let me = Lang::Idyllup;
        if let Some(e) = me.unsupported(&self.target) {
            return Err(e);
        }
        crate::sweep_scratch(&self.home);
        let asked_channel = wanted.and_then(Channel::named);
        let resolved = match wanted {
            None => self.followed_idyllup()?,
            Some(_) => self.resolve(me, wanted, asked_channel.unwrap_or(Channel::Stable))?,
        };
        let release = &resolved.release;
        let asset = me.asset(&self.target);
        if !release.may_have(&asset) {
            return Err(self.no_build(me, release, &asset));
        }
        let dest = self.bin().join(crate::up_name());
        let before = crate::version_of(&dest);
        self.info(format!(
            "downloading idyllup for {}",
            crate::ui::bold(&self.target)
        ));
        let say = &mut self.say;
        let (_scratch, file) =
            self.releases
                .download(me.repo(), &release.tag, &asset, &mut |d| {
                    say(Note::Download(me.name().to_string(), d))
                })?;
        let said = idyllup_said(&self.home, &file).map_err(|why| {
            format!(
                "{asset} of the {} release is not a idyllup that runs here ({why}), so it \
                 was not put in place, and the idyllup in bin is as it was",
                release.tag
            )
        })?;
        let theirs = Some(said.clone());
        let ours = env!("CARGO_PKG_VERSION");
        let unchanged = |b: &Option<String>| SelfUpdate {
            before: b.clone(),
            after: b.clone(),
            tag: release.tag.clone(),
            changed: false,
        };
        if !force && same_file(&file, &dest) {
            return Ok(unchanged(&before));
        }
        let number = number(&said);
        if !requires::at_least(number, ours) {
            if wanted.is_none() || asked_channel.is_some() {
                self.info(format!(
                    "kept idyllup {ours}: the release's, {number}, is older"
                ));
                return Ok(unchanged(&before));
            }
            if !requires::at_least(number, FIRST_WITH_TOOLCHAINS) {
                if !force {
                    return Err(format!(
                        "idyllup {number} is from before toolchains side by side \
                         ({FIRST_WITH_TOOLCHAINS}), and would not know of what is installed \
                         now; `--force` puts it in bin all the same"
                    ));
                }
                self.warn(format!(
                    "idyllup {number} is from before toolchains side by side, and will not \
                     know of what is installed now"
                ));
            } else {
                self.warn(format!(
                    "idyllup {number} is older than this one, {ours}, and may not know of \
                     everything this one installed"
                ));
            }
        }
        let bin = self.bin();
        std::fs::create_dir_all(&bin)
            .map_err(|e| format!("could not make {}: {e}", bin.display()))?;
        let len = toolchain::place(&file, &dest)?;
        (self.say)(Note::Installed {
            component: me.name().to_string(),
            size: len,
        });
        if let Err(e) = crate::uninstall::mark(&self.home) {
            self.warn(format!(
                "could not mark {} as idyllup's ({e}): `idyllup uninstall` may not take it away",
                self.home.display()
            ));
        }
        Ok(SelfUpdate {
            before,
            after: theirs,
            tag: release.tag.clone(),
            changed: true,
        })
    }

    /// Remove what was moved aside to be removed, and could not be then,
    /// where it can be now (see [`toolchain::sweep`]); and give a toolchain
    /// an earlier idyllup named as no toolchain is now named a name it can
    /// have.
    fn tidy(&mut self) {
        let bin = self.bin();
        toolchain::sweep(&bin, |_| false);
        let mut runtime_renamed = false;
        for lang in Lang::all() {
            toolchain::sweep(&lang_dir(&self.home, lang), |n| {
                n.strip_suffix(".old").is_some_and(valid_name)
            });
            runtime_renamed |= self.rename_unnamed(lang) && lang.kind() == Kind::Runtime;
        }
        // An Idyll may run a runtime by its toolchain's path.
        if runtime_renamed {
            self.write_links(false);
        }
    }

    /// A idyllup before this one named a nightly whose release's name did
    /// not say its day and commit `nightly`, a channel's name, which
    /// [`valid_name`] now refuses: such a toolchain would be neither listed
    /// nor removed. It is renamed for what its record says it is, or
    /// `legacy-nightly`, and the default file with it.
    ///
    /// And a idyllup that knew no edge channel named an edge build for its
    /// release's name alone, `nightly-<day>-<commit>`, as though it were a
    /// nightly: it is renamed `edge-<day>-<commit>`, as one is named now.
    ///
    /// Answers whether any was renamed.
    fn rename_unnamed(&mut self, lang: Lang) -> bool {
        let mut renamed = false;
        let dir = lang_dir(&self.home, lang);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return false;
        };
        for e in entries.flatten() {
            let Some(old) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let real_dir = e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink());
            if !real_dir || !e.path().join(lang.exe()).is_file() {
                continue;
            }
            let record = read_record(&e.path().join(crate::RECORD));
            let named = match &record {
                Some(Record {
                    provenance: Provenance::Release(tag),
                    name,
                    ..
                }) => toolchain_name(tag, name.as_deref()),
                _ => String::new(),
            };
            let channel_named = Channel::named(&old.to_ascii_lowercase()).is_some();
            // Named for its release's name alone, where its tag says more.
            let misnamed = matches!(
                &record,
                Some(Record {
                    provenance: Provenance::Release(tag),
                    name: Some(name),
                    ..
                }) if Channel::of_tag(tag).is_some()
                    && dated(name).is_some()
                    && old == name.split_whitespace().collect::<Vec<_>>().join("-")
                    && named != old
                    && valid_name(&named)
            );
            if !channel_named && !misnamed {
                continue;
            }
            let new = if valid_name(&named) {
                named
            } else {
                format!("legacy-{}", old.to_ascii_lowercase())
            };
            let dest = dir.join(&new);
            // An edge build misnamed, and installed again under its name
            // now, is two copies of one build: the old is left to remove.
            if dest.exists() && misnamed {
                continue;
            }
            if dest.exists() {
                self.warn(format!(
                    "{} toolchain `{old}` cannot be renamed {new}, as there is one of that \
                     name already: remove one of them with `idyllup remove {} <name>`",
                    lang.name(),
                    lang.name()
                ));
                continue;
            }
            if let Err(e) = std::fs::rename(e.path(), &dest) {
                self.warn(format!(
                    "could not rename {} toolchain `{old}` {new}: {e}",
                    lang.name()
                ));
                continue;
            }
            let file = default_file(&self.home, lang);
            let was_default = std::fs::read_to_string(&file)
                .is_ok_and(|t| t.lines().next().map(str::trim) == Some(old.as_str()));
            if was_default {
                let _ = std::fs::write(
                    &file,
                    format!("{new}\n# Written by idyllup: the toolchain in bin.\n"),
                );
            }
            renamed = true;
            self.info(format!(
                "renamed {} toolchain `{old}` {new}, {}",
                lang.name(),
                if misnamed {
                    "as it is an edge build, not a nightly"
                } else {
                    "as a channel's name is no toolchain's"
                }
            ));
        }
        renamed
    }

    /// The release `asked` names, or the newest of `channel`.
    fn resolve(
        &mut self,
        lang: Lang,
        asked: Option<&str>,
        channel: Channel,
    ) -> Result<Resolved, String> {
        let repo = lang.repo();
        match asked {
            Some(t) if Channel::named(t).is_none() => {
                let tag = crate::tag_for(t);
                if !crate::valid_tag(&tag) {
                    return Err(format!("`{t}` is not a release tag"));
                }
                // The tag is all a fixed release needs, and its files can be
                // downloaded when GitHub's API will not answer -- its rate
                // limit is the API's. But its name, where GitHub says it, is
                // what a moving one is told apart by, so why it would not
                // answer is kept.
                match self.releases.lookup(repo, Some(&tag)) {
                    Ok(release) => Ok(release.into()),
                    Err(LookupError::Missing(e)) => Err(e),
                    // Stopped by the person who asked: not a reason to go on
                    // without what GitHub would have said.
                    Err(e @ LookupError::Stopped) => Err(e.to_string()),
                    Err(LookupError::Failed(e)) => Ok(Resolved {
                        release: Release::tagged(&tag),
                        doubt: Some(e),
                        from: None,
                    }),
                }
            }
            _ if let Some(tag) = channel.tag() => {
                let ch = channel.name();
                self.info(format!("checking for the latest {ch} build"));
                let r = self.releases.lookup(repo, Some(tag))?;
                let Some(name) = r.name.clone() else {
                    return Err(format!("GitHub named no {ch} release of {repo}"));
                };
                if dated(&name).is_none() {
                    return Err(format!(
                        "{repo}'s {ch} release is called `{name}`, which does not say the \
                         day and commit it was built from, so it cannot be told from the next"
                    ));
                }
                self.info(format!(
                    "latest {ch} build is {}",
                    crate::ui::bold(shown_name(tag, &name))
                ));
                match kept_build(self.releases, lang, channel, &self.target, &r)? {
                    None => Ok(r.into()),
                    Some((release, from)) => {
                        self.info(format!(
                            "it has no build for {} yet; the newest {ch} build that has is {}",
                            self.target,
                            crate::ui::bold(Build::of_release(lang, &release).describe())
                        ));
                        Ok(Resolved {
                            release,
                            doubt: None,
                            from: Some(from),
                        })
                    }
                }
            }
            _ => {
                self.info("checking for the latest release");
                let r = self.releases.lookup(repo, None)?;
                let said = match r.name.as_deref() {
                    Some(n) if dated(n).is_some() => n.to_string(),
                    _ => r.tag.clone(),
                };
                self.info(format!("latest release is {}", crate::ui::bold(said)));
                Ok(r.into())
            }
        }
    }

    /// Install the release `resolved` of `lang`, unless it is here already.
    fn install_release(
        &mut self,
        lang: Lang,
        resolved: &Resolved,
        force: bool,
        role: Become,
        updating: bool,
        follow: Option<Channel>,
    ) -> Result<Outcome, String> {
        let release = &resolved.release;
        let builds = installed(&self.home, lang);
        let had_default = builds.iter().any(|b| b.default);
        let wanted = Build::of_release(lang, release).describe();

        // A build of this tag that may be of a tag that moves, when GitHub
        // would not say which commit the tag is at now: whether it has moved
        // is not known, and neither "unchanged" nor installing it over again
        // is right.
        if !force
            && let Some(doubt) = &resolved.doubt
            && let Some(have) = builds.iter().find(|b| {
                !b.known_fixed()
                    && b.record
                        .as_ref()
                        .is_some_and(|r| r.provenance == Provenance::Release(release.tag.clone()))
            })
        {
            return Err(format!(
                "could not tell whether the {} release of {} has moved since {} {} was \
                 installed: {doubt}",
                release.tag,
                lang.name(),
                lang.name(),
                have.name
            ));
        }

        if !force && let Some(have) = builds.iter().find(|b| b.is(release)).cloned() {
            let mut outcome = Outcome {
                build: have.clone(),
                changed: false,
                idyllup: false,
                also: Vec::new(),
                removed: Vec::new(),
                notes: Vec::new(),
                repaired: false,
            };
            // The default named, whose copy is not the one in `bin`: a remove
            // that stopped part way left it so, and it is put there now.
            let stale = have.default && !in_bin(&self.home, &have);
            if stale {
                self.make_default(lang, &have.name, false)
                    .map_err(|e| not_put_in_bin(lang, None, &have.name, &e))?;
                self.info(put_in_bin(lang, &have.name));
                outcome.changed = true;
                outcome.repaired = true;
            } else if !have.default && (role == Become::Default || !had_default) {
                self.make_default(lang, &have.name, !updating)?;
                if let Some(c) = follow.or(have.channel()) {
                    set_channel(&self.home, lang, c)?;
                }
                self.info(format!(
                    "{} {} is installed already, and is the default now",
                    lang.name(),
                    have.name
                ));
                outcome.build.default = true;
                outcome.changed = true;
            }
            if let Some(c) = follow
                && have.default
            {
                set_channel(&self.home, lang, c)?;
            }
            // A runtime it needs that is not installed -- one not to be had
            // when it was installed, as before Glade and Silo were
            // published -- is brought now.
            if let Some(dir) = &have.dir
                && lang.info().requires.is_some()
            {
                let req = requires_or_nothing(dir, lang);
                let (also, _) = self.ensure_runtimes(lang, &have.name, &req)?;
                if !also.is_empty() {
                    self.relink();
                    outcome.also = also;
                }
            }
            return Ok(outcome);
        }

        let asset = lang.asset(&self.target);
        if !release.may_have(&asset) {
            let why = self.no_build(lang, release, &asset);
            // An update to a build that is not there yet leaves the release
            // installed: it still works, and a later update will find it.
            if updating
                && !force
                && let Some(have) = builds.iter().find(|b| b.default)
                && have.channel().is_some()
                && in_bin(&self.home, have)
            {
                return Ok(self.stays(lang, have, &why));
            }
            return Err(why);
        }
        // Nor does an update go back: the newest build kept for this target
        // may be from before the one installed.
        if updating
            && !force
            && resolved.from.is_some()
            && let Some(have) = builds.iter().find(|b| b.default)
            && have.date() > Build::of_release(lang, release).date()
            && in_bin(&self.home, have)
        {
            return Ok(self.stays(lang, have, &format!("{wanted} is an older build")));
        }
        let to_default = role == Become::Default || !had_default;
        let before = crate::version_of(&self.bin().join(lang.exe()));
        match (&before, to_default) {
            (Some(have), true) => self.info(format!(
                "{} {} {} -> {}",
                if updating { "updating" } else { "replacing" },
                lang.name(),
                number(have),
                crate::ui::bold(&wanted)
            )),
            (_, true) => self.info(format!(
                "installing {} {}",
                lang.name(),
                crate::ui::bold(&wanted)
            )),
            (_, false) => self.info(format!(
                "installing {} {} beside the default one",
                lang.name(),
                crate::ui::bold(&wanted)
            )),
        }
        self.info(format!(
            "downloading {} for {}",
            lang.name(),
            crate::ui::bold(&self.target)
        ));
        let say = &mut self.say;
        let unpacked = self
            .releases
            .fetch(
                lang.repo(),
                resolved.from.as_deref().unwrap_or(&release.tag),
                &asset,
                &mut |d| say(Note::Download(lang.name().to_string(), d)),
            )
            .map_err(|e| match &resolved.doubt {
                Some(doubt) => format!(
                    "{e}\nGitHub would not say what the {} release is, either: {doubt}",
                    release.tag
                ),
                None => e,
            })?;
        let record = Record {
            provenance: Provenance::Release(release.tag.clone()),
            name: release.name.clone(),
        };
        let name = toolchain_name(&release.tag, release.name.as_deref());
        let follow = follow.or_else(|| {
            (!had_default)
                .then(|| Build::of_release(lang, release).channel())
                .flatten()
        });
        self.put(lang, &unpacked, &name, record, to_default, updating, follow)
    }

    /// What an update that leaves the default, `have`, as it is answers,
    /// having said `why`.
    fn stays(&mut self, lang: Lang, have: &Build, why: &str) -> Outcome {
        self.warn(format!(
            "{why}, so {} {} is kept: update again later",
            lang.name(),
            have.name
        ));
        Outcome {
            build: have.clone(),
            changed: false,
            idyllup: false,
            also: Vec::new(),
            removed: Vec::new(),
            notes: Vec::new(),
            repaired: false,
        }
    }

    /// The error for a release with no build for this target.
    fn no_build(&self, lang: Lang, release: &Release, asset: &str) -> String {
        let which = match release.name.as_deref() {
            Some(n) => format!("{} ({n})", release.tag),
            None => release.tag.clone(),
        };
        // A tool no release publishes yet is said to be that, rather than
        // missing from this one release.
        if let Some(not_yet) = lang.not_yet() {
            return format!("{not_yet} (the {which} release holds no {asset})");
        }
        let mut said = format!(
            "the {} release {which} has no build for {}: it holds no {asset}",
            lang.name(),
            self.target
        );
        if lang.support(&self.target) == Support::Experimental {
            said.push_str(&format!(
                ". {}'s builds for {} are experimental, and a release may be \
                 published without one; a later one may have it",
                lang.name(),
                self.target
            ));
        }
        said
    }

    /// Install binaries handed over in `dir`: built from source, or unpacked
    /// by hand. Always installed, and always the default: what was just
    /// built is not any release, and was built to be used.
    fn install_local(&mut self, req: &Request, dir: &Path) -> Result<Outcome, String> {
        if !dir.is_dir() {
            return Err(format!("{} is not a directory", dir.display()));
        }
        self.info(format!("installing from {}", dir.display()));
        let record = Record {
            provenance: Provenance::Local,
            name: None,
        };
        self.put(req.lang, dir, "local", record, true, req.updating, None)
    }

    /// Lay out what is unpacked in `unpacked` as the toolchain `name`, with
    /// the runtimes it needs; then make it the default if `to_default`, and
    /// following `follow` if that is given.
    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        lang: Lang,
        unpacked: &Path,
        name: &str,
        record: Record,
        to_default: bool,
        updating: bool,
        follow: Option<Channel>,
    ) -> Result<Outcome, String> {
        if !valid_name(name) {
            return Err(format!("`{name}` will not do as a toolchain's name"));
        }
        let previous = default_build(&self.home, lang);
        let dir = lang_dir(&self.home, lang);
        // Laid out beside where it goes, then moved there whole: a failed
        // install leaves no half a toolchain under its name.
        let staging = dir.join(format!(".{name}.new"));
        toolchain::remove_dir(&staging)?;
        let staged = self.stage(lang, unpacked, &staging, &record);
        let also = match staged {
            Ok(req) => self.ensure_runtimes(lang, name, &req),
            Err(e) => Err(e),
        };
        let (also, also_idyllup) = match also {
            Ok(also) => also,
            Err(e) => {
                let _ = toolchain::remove_dir(&staging);
                return Err(e);
            }
        };
        let dest = toolchain_dir(&self.home, lang, name);
        let moved = toolchain::remove_dir(&dest).and_then(|_| {
            std::fs::rename(&staging, &dest)
                .map_err(|e| format!("could not move {} into place: {e}", dest.display()))
        });
        if let Err(e) = moved {
            let _ = toolchain::remove_dir(&staging);
            return Err(e);
        }
        // From now on the home is idyllup's: `uninstall` takes away only
        // what is in a home so marked (see `crate::uninstall`).
        if let Err(e) = crate::uninstall::mark(&self.home) {
            self.warn(format!(
                "could not mark {} as idyllup's ({e}): `idyllup uninstall` may not take it away",
                self.home.display()
            ));
        }

        let mut outcome = Outcome {
            build: Build {
                lang,
                name: name.to_string(),
                record: Some(record),
                dir: Some(dest.clone()),
                default: false,
            },
            changed: true,
            idyllup: also_idyllup,
            also,
            removed: Vec::new(),
            notes: Vec::new(),
            repaired: false,
        };
        // An update takes the default it replaces away -- but not a runtime
        // an installed toolchain still needs. One that is only in `bin` is
        // kept by copying it under `toolchains/` before `bin` is replaced;
        // one already there, by leaving it.
        let replaced = previous.filter(|p| updating && to_default && p.name != name);
        let needed = replaced
            .as_ref()
            .map(|p| self.needed_by(p))
            .unwrap_or_default();
        if let Some(prev) = &replaced
            && !needed.is_empty()
        {
            self.info(format!(
                "kept {} {}: {} still needs it",
                lang.name(),
                prev.name,
                needed.join(" and ")
            ));
        }
        if to_default {
            self.make_default(lang, name, !updating || !needed.is_empty())?;
            outcome.build.default = true;
            if let Some(c) = follow {
                set_channel(&self.home, lang, c)?;
            }
        } else {
            self.relink();
        }
        if let Some(prev) = replaced
            && let Some(prev_dir) = &prev.dir
            && needed.is_empty()
        {
            // The new default is in place by now, so a replaced one that
            // cannot be taken away is said, not an error.
            match toolchain::remove_dir(prev_dir) {
                Ok(left) => {
                    if let Some(left) = left {
                        self.warn(busy(lang, &prev.name, &left));
                    }
                    outcome.removed.push(prev.name.clone());
                    // The links were written with it still there.
                    self.write_links(false);
                }
                Err(e) => self.warn(format!(
                    "{} {} is replaced, but could not be removed: {e}",
                    lang.name(),
                    prev.name
                )),
            }
        }
        Ok(outcome)
    }

    /// Lay out `lang`'s toolchain from `unpacked` in `staging`, with its
    /// record, answering what it requires.
    fn stage(
        &mut self,
        lang: Lang,
        unpacked: &Path,
        staging: &Path,
        record: &Record,
    ) -> Result<Requires, String> {
        let placed = lay_out(lang, unpacked, staging)?;
        for (component, size) in placed {
            (self.say)(Note::Installed { component, size });
        }
        write_record(&staging.join(crate::RECORD), record)
            .map_err(|e| format!("could not record what was installed: {e}"))?;
        let Some(file) = lang.info().requires else {
            return Ok(Requires::default());
        };
        if !staging.join(file).is_file() {
            self.warn(format!(
                "this {} has no `{file}` file, so it is taken to need no runtime",
                lang.name()
            ));
        }
        // What it needs of its runtimes is read, or it is not installed: taken
        // to need nothing, it would be run with whatever runtime is the default.
        let req = requires_in(staging, lang).map_err(|Unread { said }| {
            format!(
                "{said}: this {} is not installed, as what it needs of its runtimes cannot be read",
                lang.name()
            )
        })?;
        if req.any.is_empty() && !req.ignored.is_empty() {
            return Err(format!(
                "not one line of this {}'s `{file}` is understood by this idyllup ({}), so \
                 what it needs of its runtimes is not known, and it is not installed: a newer \
                 idyllup (`idyllup update`) may read it",
                lang.name(),
                req.ignored
                    .iter()
                    .map(|l| format!("`{l}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        for line in &req.ignored {
            self.warn(format!(
                "`{line}` in its `{file}` is not understood by this idyllup, and is passed over"
            ));
        }
        Ok(req)
    }

    /// Have each runtime `req` names installed in a build that meets it, for
    /// `lang`'s toolchain `name`: one that is already, or the newest of the
    /// runtime's channel if that meets it, or else the newest nightly (its
    /// `nightly` release, `nightly <day> <commit>`, from its own repository).
    /// Answers what was installed, and whether a release's idyllup was put
    /// in `bin` with it (never, for a runtime). The link files beside the
    /// Idyll, `idyll.glade` and `idyll.silo`, are written afterwards by
    /// `write_links`: the first line of each is the path of the
    /// runtime's executable, which is where `idyll` looks first, before the
    /// `glade` or `silo` beside it or on the path.
    ///
    /// Where no release of a runtime meets `req` -- none can be found, or
    /// none is new enough -- nothing is installed: an Idyll left with a
    /// runtime older than it needs would fail to run its programs. Only a
    /// tool marked not yet published ([`Lang::not_yet`]) is passed over with
    /// a warning; the runtimes are published. A name in `req` that is no
    /// runtime idyllup knows is warned of, and left to whoever installs that.
    pub fn ensure_runtimes(
        &mut self,
        lang: Lang,
        name: &str,
        req: &Requires,
    ) -> Result<(Vec<Build>, bool), String> {
        let mut unknown: Vec<&str> = Vec::new();
        for r in &req.any {
            let n = r.lang();
            if Lang::runtimes().all(|rt| rt.name() != n) && !unknown.contains(&n) {
                unknown.push(n);
            }
        }
        let known = || {
            Lang::runtimes()
                .map(|r| r.name())
                .collect::<Vec<_>>()
                .join(", ")
        };
        if self.refuse_unrunnable && !unknown.is_empty() {
            self.unrunnable = true;
            let needs = unknown
                .iter()
                .map(|n| req.describe(n))
                .collect::<Vec<_>>()
                .join(" and ");
            return Err(format!(
                "{} {name} needs {needs}, which is not a runtime idyllup installs (it knows \
                 {}), so it could not run programs: it is not installed",
                lang.name(),
                known()
            ));
        }
        for n in unknown {
            self.warn(format!(
                "{} {name} needs {}, which is not a runtime idyllup installs \
                 (it knows {}): install that yourself",
                lang.name(),
                req.describe(n),
                known()
            ));
        }
        let mut also = Vec::new();
        for runtime in Lang::runtimes() {
            if let Some(b) = self.ensure_runtime(lang, name, runtime, req)? {
                also.push(b);
            }
        }
        Ok((also, false))
    }

    /// Have a build of `runtime` that meets `req` installed: see
    /// [`Manager::ensure_runtimes`]. Answers the one installed, if one was.
    fn ensure_runtime(
        &mut self,
        lang: Lang,
        name: &str,
        runtime: Lang,
        req: &Requires,
    ) -> Result<Option<Build>, String> {
        let rt = runtime.name();
        if !req.asks_of(rt) || installed(&self.home, runtime).iter().any(|b| b.meets(req)) {
            return Ok(None);
        }
        let wanted = req.describe(rt);
        self.info(format!(
            "{} {name} needs {wanted}, and no {rt} installed is one",
            lang.name()
        ));
        if let Some(e) = runtime.unsupported(&self.target) {
            return Err(e);
        }
        let first = channel(&self.home, runtime);
        let asset = runtime.asset(&self.target);
        let mut looked = Vec::new();
        // Whether any release looked at holds a build of it for here.
        let mut published = false;
        for ch in [first, Channel::Nightly] {
            if looked.iter().any(|(c, _)| *c == ch) {
                continue;
            }
            // A channel that cannot be looked up is passed over for the
            // next, and said in the error if none will do.
            let release = match self.resolve(runtime, Some(ch.name()), ch) {
                Ok(r) => r,
                Err(e) => {
                    // Only GitHub saying there is no such release says it is
                    // not published: one it would not say anything of may be.
                    if !matches!(
                        self.releases.lookup(runtime.repo(), ch.tag()),
                        Err(LookupError::Missing(_))
                    ) {
                        published = true;
                    }
                    looked.push((ch, format!("not known ({e})")));
                    continue;
                }
            };
            if !release.release.may_have(&asset) {
                looked.push((
                    ch,
                    format!("{}, with no build of it here", release.release.tag),
                ));
                continue;
            }
            published = true;
            let would = Build::of_release(runtime, &release.release);
            if would.meets(req) {
                let had_default = default_build(&self.home, runtime);
                let out = self.install_release(
                    runtime,
                    &release,
                    false,
                    Become::DefaultIfNone,
                    false,
                    Some(ch),
                )?;
                match &had_default {
                    Some(d) => self.info(format!(
                        "{rt} {} is installed for {} beside your default {rt}, {}, \
                         which stays the default",
                        out.build.name,
                        lang.name(),
                        d.name
                    )),
                    None => self.info(format!(
                        "{rt} {} is installed for {}, and as there was no {rt}, \
                         it is the default",
                        out.build.name,
                        lang.name()
                    )),
                }
                return Ok(Some(out.build));
            }
            looked.push((ch, would.describe()));
        }
        let saw: Vec<String> = looked
            .iter()
            .map(|(c, d)| format!("the newest {} {rt} is {d}", c.name()))
            .collect();
        if !published && let Some(not_yet) = runtime.not_yet() {
            self.warn(format!(
                "{} {name} needs {wanted}, and {not_yet} ({}): {} {name} is installed \
                 without it, and runs on whatever {rt} it finds until one is installed",
                lang.name(),
                saw.join("; "),
                lang.name()
            ));
            return Ok(None);
        }
        Err(format!(
            "{} {name} needs {wanted}, and no {rt} release is one ({}), \
             so nothing was installed",
            lang.name(),
            saw.join("; ")
        ))
    }

    /// Make `lang`'s toolchain `name` the default: copied into `bin`. With
    /// `keep`, a default only in `bin` is first copied under `toolchains/`,
    /// so that it is still there to go back to. The link files are written
    /// again, as the runtime in `bin` is what they name where it will do.
    fn make_default(&mut self, lang: Lang, name: &str, keep: bool) -> Result<(), String> {
        let dir = toolchain_dir(&self.home, lang, name);
        if keep
            && let Some(old) = default_build(&self.home, lang)
            && old.legacy()
            && old.name != name
        {
            self.adopt(&old)?;
        }
        to_bin(lang, &dir, &self.bin())?;
        write_default(&self.home, lang, name)?;
        self.relink();
        Ok(())
    }

    /// Copy a default that is only in `bin` under `toolchains/`.
    fn adopt(&mut self, old: &Build) -> Result<(), String> {
        let dest = toolchain_dir(&self.home, old.lang, &old.name);
        if dest.exists() || !valid_name(&old.name) {
            return Ok(());
        }
        let staging = lang_dir(&self.home, old.lang).join(format!(".{}.new", old.name));
        toolchain::remove_dir(&staging)?;
        let bin = self.bin();
        let done = lay_out(old.lang, &bin, &staging);
        let done = done.and_then(|_| match &old.record {
            Some(r) => write_record(&staging.join(crate::RECORD), r)
                .map_err(|e| format!("could not record what was installed: {e}")),
            None => Ok(()),
        });
        if let Err(e) = done {
            let _ = toolchain::remove_dir(&staging);
            return Err(format!(
                "could not keep the {} that was in bin: {e}",
                old.lang.name()
            ));
        }
        std::fs::rename(&staging, &dest)
            .map_err(|e| format!("could not move {} into place: {e}", dest.display()))?;
        self.info(format!(
            "kept the {} that was in bin as {}",
            old.lang.name(),
            old.name
        ));
        Ok(())
    }

    /// Write every link file again, for the runtimes installed now.
    fn relink(&mut self) {
        self.write_links(true);
    }

    /// Write every link file again; with `say`, warning of a toolchain no
    /// installed runtime will do for, or whose `requires` cannot be read.
    /// A link file for a runtime its toolchain no longer names is taken away.
    fn write_links(&mut self, say: bool) {
        let bin = self.bin();
        for lang in Lang::all().filter(|l| l.info().requires.is_some()) {
            for b in installed(&self.home, lang) {
                let Some(dir) = &b.dir else {
                    continue;
                };
                let req = match requires_in(dir, lang) {
                    Ok(req) => req,
                    Err(Unread { said, .. }) => {
                        if say {
                            self.warn(format!(
                                "{said}, so {} {} is taken to need no runtime",
                                lang.name(),
                                b.name
                            ));
                        }
                        Requires::default()
                    }
                };
                for runtime in Lang::runtimes() {
                    let Some(file) = link_file(lang, runtime) else {
                        continue;
                    };
                    let mut dests = vec![dir.join(&file)];
                    if b.default {
                        dests.push(bin.join(&file));
                    }
                    if !req.asks_of(runtime.name()) {
                        for dest in dests {
                            let _ = std::fs::remove_file(dest);
                        }
                        continue;
                    }
                    let (path, met) = runtime_for(&self.home, runtime, &req, None);
                    if !met && say {
                        self.warn(format!(
                            "{} {} needs {}, which no installed {} is: \
                             `idyllup install {}` installs one",
                            lang.name(),
                            b.name,
                            req.describe(runtime.name()),
                            runtime.name(),
                            lang.name()
                        ));
                    }
                    // No runtime installed at all: no link, so that the Idyll
                    // looks for one as it would with no idyllup.
                    if !met && !path.is_file() {
                        for dest in dests {
                            let _ = std::fs::remove_file(dest);
                        }
                        continue;
                    }
                    let text = link_text(runtime, &path);
                    for dest in dests {
                        if let Err(e) = std::fs::write(&dest, &text) {
                            self.warn(format!("could not write {}: {e}", dest.display()));
                        }
                    }
                }
            }
        }
    }

    /// The toolchains that would be left without a runtime they need, were
    /// the runtime `b` taken away.
    fn needed_by(&self, b: &Build) -> Vec<String> {
        if b.lang.kind() != Kind::Runtime {
            return Vec::new();
        }
        let mut users = Vec::new();
        for lang in Lang::all().filter(|l| link_file(*l, b.lang).is_some()) {
            for user in installed(&self.home, lang) {
                let Some(dir) = &user.dir else {
                    continue;
                };
                let req = requires_or_nothing(dir, lang);
                if !req.asks_of(b.lang.name()) {
                    continue;
                }
                let now = runtime_for(&self.home, b.lang, &req, None).1;
                let after = runtime_for(&self.home, b.lang, &req, Some(&b.name)).1;
                if now && !after {
                    users.push(format!("{} {}", lang.name(), user.name));
                }
            }
        }
        users
    }

    /// Make `which` -- a toolchain's name, or a channel -- `lang`'s default.
    /// A channel is followed from now on; the newest toolchain of it that is
    /// installed becomes the default, and with none, `update` installs one.
    /// Answers the default it made, if it made one.
    pub fn set_default(&mut self, lang: Lang, which: &str) -> Result<Option<Build>, String> {
        if !lang.has_toolchains() {
            return Err(format!(
                "{0} has no toolchains to choose from: `idyllup install {0} <version>` \
                 puts that version in bin",
                lang.name()
            ));
        }
        self.tidy();
        let builds = installed(&self.home, lang);
        if let Some(ch) = Channel::named(which) {
            set_channel(&self.home, lang, ch)?;
            self.info(format!(
                "following the {} channel",
                crate::ui::bold(ch.name())
            ));
            let pick = newest(
                builds
                    .iter()
                    .filter(|b| b.channel() == Some(ch) && !b.legacy()),
            )
            .cloned();
            return match pick {
                Some(b) if b.default && in_bin(&self.home, &b) => Ok(Some(b)),
                // The default named, but not what `bin` holds: put there.
                Some(b) if b.default => {
                    self.make_default(lang, &b.name, false)
                        .map_err(|e| not_put_in_bin(lang, None, &b.name, &e))?;
                    self.info(put_in_bin(lang, &b.name));
                    Ok(Some(b))
                }
                Some(b) => {
                    self.make_default(lang, &b.name, true)?;
                    self.info(format!("the default {} is {} now", lang.name(), b.name));
                    Ok(Some(Build { default: true, ..b }))
                }
                None => {
                    self.info(format!(
                        "`idyllup update{}` installs its newest build",
                        if lang == Lang::Idyll {
                            String::new()
                        } else {
                            format!(" {}", lang.name())
                        }
                    ));
                    Ok(None)
                }
            };
        }
        let Some(b) = builds.iter().find(|b| b.name == which).cloned() else {
            return Err(self.not_installed(lang, which, &builds));
        };
        // The default named, whose copy is not the one in `bin`: a remove
        // that stopped part way left it so.
        if !b.default || !in_bin(&self.home, &b) {
            self.make_default(lang, &b.name, true)?;
        }
        if let Some(ch) = b.channel() {
            set_channel(&self.home, lang, ch)?;
        }
        self.info(format!("the default {} is {} now", lang.name(), b.name));
        Ok(Some(Build { default: true, ..b }))
    }

    fn not_installed(&self, lang: Lang, which: &str, builds: &[Build]) -> String {
        let names: Vec<&str> = builds.iter().map(|b| b.name.as_str()).collect();
        format!(
            "no {} toolchain called `{which}` is installed{}",
            lang.name(),
            if names.is_empty() {
                String::new()
            } else {
                format!(": there are {}", names.join(", "))
            }
        )
    }

    /// Undo what a remove that could not go on wrote of the toolchain it
    /// named to take `name`'s place (`named`): name `name` the default again,
    /// and follow `follows` again. Each is tried on its own, and only what
    /// was written; what cannot be undone is said. Answers whether all of it
    /// was, so that nothing has changed.
    fn name_back(&mut self, lang: Lang, name: &str, follows: Channel, named: Named) -> bool {
        let mut undone = true;
        if named.default
            && let Err(e) = write_default(&self.home, lang, name)
        {
            undone = false;
            self.warn(format!(
                "{e}: another is named the default {l}, though {l} {name} is still \
                 installed and in bin; run `idyllup default {l} {name}` to name it again",
                l = lang.name()
            ));
        }
        if named.channel
            && let Err(e) = set_channel(&self.home, lang, follows)
        {
            undone = false;
            self.warn(format!(
                "{e}: {l} no longer follows the {} channel; run `idyllup default {l} {name}` \
                 to follow {name}'s again",
                follows.name(),
                l = lang.name()
            ));
        }
        undone
    }

    /// Take `lang`'s toolchain `name` away; not a runtime an Idyll needs,
    /// unless `force`. Taking away the default makes another of its
    /// toolchains the default ([`successor`]), or, where it was the last,
    /// takes it out of `bin`.
    pub fn remove(&mut self, lang: Lang, name: &str, force: bool) -> Result<(), String> {
        if !lang.has_toolchains() {
            return Err(format!(
                "{} is taken away with everything else, by `idyllup uninstall`",
                lang.name()
            ));
        }
        self.tidy();
        let builds = installed(&self.home, lang);
        let Some(b) = builds.iter().find(|b| b.name == name).cloned() else {
            return Err(self.not_installed(lang, name, &builds));
        };
        let users = self.needed_by(&b);
        if !users.is_empty() && !force {
            return Err(format!(
                "{} needs {} {name}, as no other {} installed meets what it \
                 requires: remove that first, or `--force` to remove this anyway",
                users.join(" and "),
                lang.name(),
                lang.name()
            ));
        }
        // The default of another language is what is on the `PATH` under its
        // name: while any other toolchain of it is installed, one of those
        // takes its place, and only with the last one gone does it leave
        // `bin`.
        let follows = channel(&self.home, lang);
        let next = if b.default {
            successor(&builds, &b, follows)
        } else {
            None
        };
        // The one to take its place is named the default first: should what
        // follows stop part way -- `bin` cannot be written, or the run is
        // ended -- the toolchain removed is not then taken for one only in
        // `bin`, and `idyllup default` puts the one named there (see
        // `set_default`). Its directory is moved aside next: where that
        // cannot be done -- a program of it is running, on Windows -- the
        // name goes back, and nothing has changed. The default in `bin` is a
        // copy, which runs still meanwhile.
        // The default named, and the channel it is of, are written together,
        // before the move: stopped between them, a later `update` would
        // follow the channel of what was removed, and fetch it again.
        // A channel that is the one followed already is not written: a
        // channel file that cannot be written does not then refuse a remove
        // that changes no channel.
        let next_channel = next.as_ref().and_then(Build::channel);
        let mut named = Named::default();
        if let Some(next) = &next {
            let mut written = write_default(&self.home, lang, &next.name);
            if written.is_ok() {
                named.default = true;
                if let Some(ch) = next_channel.filter(|ch| *ch != follows) {
                    written = set_channel(&self.home, lang, ch);
                    named.channel = written.is_ok();
                }
            }
            if let Err(e) = written {
                let undone = self.name_back(lang, &b.name, follows, named);
                return Err(refused(lang, name, &e, undone));
            }
        }
        let mut left = None;
        if let Some(dir) = &b.dir {
            left = match toolchain::remove_dir(dir) {
                Ok(left) => left,
                Err(e) => {
                    let undone = self.name_back(lang, &b.name, follows, named);
                    return Err(refused(
                        lang,
                        name,
                        &format!("{e}; if a program from it is running, close it and remove again"),
                        undone,
                    ));
                }
            };
        }
        match &left {
            None => self.info(format!("removed {} {name}", lang.name())),
            Some(left) => self.warn(busy(lang, name, left)),
        }
        if let Some(next) = &next {
            self.make_default(lang, &next.name, false)
                .map_err(|e| not_put_in_bin(lang, Some(name), &next.name, &e))?;
            self.info(format!("the default {} is {} now", lang.name(), next.name));
            if let Some(ch) = next_channel
                && ch != follows
            {
                self.info(format!(
                    "following the {} channel now",
                    crate::ui::bold(ch.name())
                ));
            }
        } else if b.default {
            let bin = self.bin();
            for stem in lang.info().binaries {
                if let Err(e) = toolchain::remove(&bin.join(exe(stem))) {
                    self.warn(stuck_in_bin(lang, &bin, &e, cfg!(windows)));
                }
            }
            for runtime in Lang::runtimes() {
                if let Some(file) = link_file(lang, runtime) {
                    let _ = std::fs::remove_file(bin.join(file));
                }
            }
            let _ = std::fs::remove_file(default_file(&self.home, lang));
        } else if let Some(default) = default_build(&self.home, lang)
            && !in_bin(&self.home, &default)
        {
            // Another than the default was taken away, and `bin` does not
            // hold the default: a remove ended after it named the default,
            // before it put it there. It is put there now.
            self.make_default(lang, &default.name, false)
                .map_err(|e| not_put_in_bin(lang, Some(name), &default.name, &e))?;
            self.info(put_in_bin(lang, &default.name));
        }
        self.relink();
        Ok(())
    }
}

/// What a remove wrote to name the toolchain to take the removed one's
/// place, before it moved the removed one aside.
#[derive(Debug, Default, Clone, Copy)]
struct Named {
    /// The default file names it.
    default: bool,
    /// The channel file names its channel.
    channel: bool,
}

/// The error for a remove of `lang`'s `name` that could not go on (`e`):
/// saying, where it is so, that nothing was changed.
fn refused(lang: Lang, name: &str, e: &str, nothing_changed: bool) -> String {
    format!(
        "could not remove {} {name}: {e}{}",
        lang.name(),
        if nothing_changed {
            "; nothing was changed"
        } else {
            ""
        }
    )
}

/// What is said of a default that was named, but that `bin` did not hold,
/// once it is put there. Not "back": after a promotion that failed, it was
/// never there.
fn put_in_bin(lang: Lang, name: &str) -> String {
    format!(
        "{} {name} is the default, and is put in bin, which held another build",
        lang.name()
    )
}

/// The error for a default named that could not be put in `bin` (`e`):
/// after `removed` was taken away, or when found so.
fn not_put_in_bin(lang: Lang, removed: Option<&str>, name: &str, e: &str) -> String {
    let lang = lang.name();
    let what = match removed {
        Some(removed) => format!("{lang} {removed} is removed, but {name}"),
        None => format!("{lang} {name} is the default, but"),
    };
    format!(
        "{what} could not be put in bin ({e}): once that is put right, run \
         `idyllup default {lang} {name}`"
    )
}

/// The warning for the last toolchain's copy in `bin`, which could not be
/// taken away (`e`): on Windows because a program of it is running, and
/// elsewhere because `bin` cannot be written.
fn stuck_in_bin(lang: Lang, bin: &Path, e: &str, windows: bool) -> String {
    let lang = lang.name();
    let first = if windows {
        format!("close the {lang} that is running")
    } else {
        format!("make {} writable", bin.display())
    };
    format!(
        "{e}: it is still on your PATH, though no {lang} is installed. First {first}, \
         then run `idyllup remove {lang} legacy`"
    )
}

/// What becomes `b`'s language's default when `b`, the default, is taken
/// away: the newest other toolchain of the channel followed, or of any, if
/// none is of that one.
fn successor(builds: &[Build], b: &Build, follows: Channel) -> Option<Build> {
    let others: Vec<&Build> = builds
        .iter()
        .filter(|o| o.name != b.name && !o.legacy())
        .collect();
    newest(
        others
            .iter()
            .copied()
            .filter(|o| o.channel() == Some(follows)),
    )
    .or_else(|| newest(others.iter().copied()))
    .cloned()
}

/// What is said of a toolchain taken away whose files could not all be
/// deleted, as a program of it is running: on Windows its executable cannot
/// be until it stops.
fn busy(lang: Lang, name: &str, left: &Path) -> String {
    format!(
        "{} {name} is no longer installed, but a program of it is still running, so \
         some of its files are left in {} until a later idyllup removes them",
        lang.name(),
        left.display()
    )
}

/// Lay out `lang`'s toolchain from `unpacked` in `dest`.
fn lay_out(lang: Lang, unpacked: &Path, dest: &Path) -> Result<Vec<Placed>, String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("could not make {}: {e}", dest.display()))?;
    let mut placed = Vec::new();
    for stem in lang.info().binaries {
        let file = exe(stem);
        let found = find(unpacked, &file).ok_or_else(|| {
            format!(
                "{} holds no {file}, so there is nothing to install",
                unpacked.display()
            )
        })?;
        placed.push((
            stem.to_string(),
            toolchain::place(&found, &dest.join(&file))?,
        ));
    }
    if let Some(req) = lang.info().requires
        && let Some(found) = find(unpacked, req)
    {
        std::fs::copy(&found, dest.join(req))
            .map_err(|e| format!("could not write {}: {e}", dest.join(req).display()))?;
    }
    Ok(placed)
}

/// Whether what is in `bin` is `b`'s: whether each of its executables
/// there is the same, byte for byte, as in its directory. One only in
/// `bin` is taken to be.
fn in_bin(home: &Path, b: &Build) -> bool {
    let Some(dir) = &b.dir else {
        return true;
    };
    let bin = crate::bin_dir(home);
    b.lang.info().binaries.iter().all(|stem| {
        let (theirs, ours) = (dir.join(exe(stem)), bin.join(exe(stem)));
        let same_len = match (std::fs::metadata(&theirs), std::fs::metadata(&ours)) {
            (Ok(a), Ok(b)) => a.len() == b.len(),
            _ => false,
        };
        same_len
            && matches!(
                (std::fs::read(&theirs), std::fs::read(&ours)),
                (Ok(a), Ok(b)) if a == b
            )
    })
}

/// Copy `lang`'s toolchain in `dir` into `bin`.
fn to_bin(lang: Lang, dir: &Path, bin: &Path) -> Result<(), String> {
    std::fs::create_dir_all(bin).map_err(|e| format!("could not make {}: {e}", bin.display()))?;
    for stem in lang.info().binaries {
        let file = exe(stem);
        toolchain::place(&dir.join(&file), &bin.join(&file))?;
    }
    Ok(())
}

/// The version in what `<exe> --version` says: `0.2.0` of `idyll 0.2.0`.
pub fn number(said: &str) -> &str {
    said.split_whitespace().nth(1).unwrap_or(said)
}

#[cfg(test)]
pub(crate) mod tests;
