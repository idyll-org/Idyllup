//! Finding and fetching a published release.
//!
//! Through `curl` and `tar` rather than an HTTP library: those ship with macOS,
//! essentially every Linux, and Windows 10 1803 and later, and a program whose
//! only job is to install another one should not carry a TLS stack to do it.

use super::{Scratch, scratch_in, valid_tag};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The system's own `curl` or `tar`.
///
/// On Windows, by its whole path in the system directory, which ships both
/// (Windows 10 1803 and later): run by its name alone, a program is looked
/// for first in the directory of the one running it -- for a idyllup just
/// downloaded, the downloads folder, where a `curl.exe` anyone put there
/// would run, and be handed the token. Elsewhere, from the `PATH`, as a
/// program the system's own is: there is no one place every system keeps
/// them.
pub fn tool(name: &str) -> Result<PathBuf, String> {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|r| r.is_absolute())
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        let path = root.join("System32").join(format!("{name}.exe"));
        if !path.is_file() {
            return Err(format!(
                "{} is not there: idyllup uses the {name} Windows ships with, from \
                 Windows 10 version 1803 on",
                path.display()
            ));
        }
        Ok(path)
    } else {
        Ok(PathBuf::from(name))
    }
}

/// `curl`, run with what every call here asks of it: no `.curlrc` (`-q`,
/// which only works first), whose `verbose` would write the request's
/// headers -- the token among them -- where idyllup says them; fail on an
/// HTTP error, follow redirects, say only errors; and over HTTPS alone,
/// redirects included, so that nothing fetched can have been changed on the
/// way. And not for ever ([`CURL_LIMITS`]).
fn curl_https() -> Result<Command, String> {
    let mut curl = Command::new(tool("curl")?);
    curl.args([
        "-q",
        "-fsSL",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
    ]);
    curl.args(CURL_LIMITS);
    Ok(curl)
}

/// How long every `curl` here waits: a server that does not answer in
/// thirty seconds, or a transfer that has not moved for a minute, is given
/// up on. In `idyllup tui`, where Ctrl-C is a key and not a signal,
/// nothing else would end a call that hangs.
const CURL_LIMITS: [&str; 6] = [
    "--connect-timeout",
    "30",
    "--speed-limit",
    "1",
    "--speed-time",
    "60",
];

/// The token in `GITHUB_TOKEN`, if one is set.
fn token() -> Option<String> {
    std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty())
}

/// Run `curl`, answering what it wrote. With a token, it is told to read a
/// header from its standard input (`-H @-`), which is a pipe of this
/// process's own, and is handed the token's `Authorization` header there:
/// named on its command line, the token would be anyone's to read on Linux
/// and macOS (`/proc/<pid>/cmdline`, `ps`), and written to a file, it could
/// be left on disk by a idyllup that was killed. `curl` must not have been
/// given its URL yet, as `-H` is put after what it was given.
fn run_with_token(
    mut curl: Command,
    url: &str,
    token: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> Result<Output, String> {
    if token.is_some_and(|t| t.contains(['\r', '\n'])) {
        return Err("GITHUB_TOKEN holds a line break, so it is not a token".to_string());
    }
    ask_for_token(&mut curl, url, token.is_some());
    let mut child = curl
        .spawn()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if let Some(token) = token
        && let Some(mut stdin) = child.stdin.take()
    {
        // A header is far less than a pipe holds, and curl reads it before
        // it writes anything, so this cannot wait on curl.
        let _ = stdin.write_all(format!("Authorization: Bearer {token}\n").as_bytes());
    }
    output(child, cancel)
}

/// What a call stopped part way answers.
const STOPPED: &str = "stopped";

/// What `child` writes, once it has ended -- as `wait_with_output`, but
/// stopping it, and answering [`STOPPED`], once `cancel` is set.
fn output(mut child: Child, cancel: Option<&AtomicBool>) -> Result<Output, String> {
    // Read as it is written, or a child that writes more than a pipe holds
    // would wait for this as this waits for it.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut all = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut all);
            }
            all
        })
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(STOPPED.to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("could not wait for curl: {e}")),
        }
    };
    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// Give `curl` its URL, and with `token`, have it read a header from its
/// standard input, a pipe; and its other outputs piped too.
fn ask_for_token(curl: &mut Command, url: &str, token: bool) {
    if token {
        curl.args(["-H", "@-"]);
    }
    curl.arg(url)
        .stdin(if token { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
}

/// What `curl` said, fit to be shown: an `Authorization` header in it, as a
/// `.curlrc` asking for `verbose` would have it say, and the token anywhere,
/// are blotted out; and since some of what it says is a server's, and it is
/// written to a terminal, nothing in it is an escape ([`crate::ui::printable`]).
/// The escapes go first, so that one cannot split the token, or the header's
/// name, to get it past the blotting and be taken out after.
fn redact(said: &str, token: Option<&str>) -> String {
    let said = crate::ui::printable(said);
    let lines: Vec<String> = said
        .lines()
        .map(|l| {
            if l.to_ascii_lowercase().contains("authorization:") {
                "[a line naming the token, left out]".to_string()
            } else {
                l.to_string()
            }
        })
        .collect();
    let mut out = lines.join("\n");
    if let Some(t) = token.filter(|t| t.len() >= 4) {
        out = out.replace(t, "[GITHUB_TOKEN]");
    }
    out
}

/// Why a release could not be looked up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupError {
    /// GitHub says there is no such release: none published yet, or a tag
    /// that names none.
    Missing(String),
    /// GitHub could not be asked, or would not say: the network, or its rate
    /// limit. Whether the release is there is not known.
    Failed(String),
    /// It was stopped part way ([`GitHub::cancellable`]).
    Stopped,
}

impl std::fmt::Display for LookupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LookupError::Missing(s) | LookupError::Failed(s) => f.write_str(s),
            LookupError::Stopped => f.write_str(STOPPED),
        }
    }
}

impl From<LookupError> for String {
    fn from(e: LookupError) -> String {
        e.to_string()
    }
}

/// What a failed lookup of the release `tag` (`None`: the latest) of `repo`
/// was, from what `curl -f` said on its standard error.
fn lookup_failure(repo: &str, tag: Option<&str>, said: &str, token_set: bool) -> LookupError {
    let what = match tag {
        None => "the latest release".to_string(),
        Some(tag) => format!("the {tag} release"),
    };
    let said = said.trim();
    // `curl -f` says the status, and a 404 is a release that is not there.
    if said.contains("error: 404") {
        return LookupError::Missing(match tag {
            None => format!("{repo} has published no release yet"),
            Some(tag) => format!("{repo} has published no release tagged {tag}"),
        });
    }
    if said.contains("error: 401") {
        return LookupError::Failed(format!(
            "GitHub would not take the token in GITHUB_TOKEN to say what {what} of {repo} \
             is ({said}): it may have expired or been revoked; set a good one, or unset it"
        ));
    }
    if said.contains("error: 403") || said.contains("error: 429") {
        let hint = if token_set {
            "the token in GITHUB_TOKEN may have expired, or used up its own limit"
        } else {
            "set GITHUB_TOKEN to a GitHub token to raise it"
        };
        return LookupError::Failed(format!(
            "GitHub refused to say what {what} of {repo} is ({said}): most likely its \
             rate limit, which requests without a token reach soon; {hint}"
        ));
    }
    LookupError::Failed(format!("could not ask GitHub for {what} of {repo}: {said}"))
}

/// A published release, as GitHub describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Its tag: `v0.4.0`, `nightly`.
    pub tag: String,
    /// Its name: for a nightly, `nightly 2026-10-05 892808f` -- the day and
    /// the commit it was built from, which is how one nightly is told from
    /// the next. `None` where GitHub was not asked, or did not say.
    pub name: Option<String>,
    /// The files it has, by name. `None` where that is not known, which is
    /// not the same as none.
    pub assets: Option<Vec<String>>,
}

impl Release {
    /// A release known only by its tag.
    pub fn tagged(tag: &str) -> Release {
        Release {
            tag: tag.to_string(),
            name: None,
            assets: None,
        }
    }

    /// Whether it has the file `asset`; `true` where that is not known.
    pub fn may_have(&self, asset: &str) -> bool {
        self.assets
            .as_ref()
            .is_none_or(|all| all.iter().any(|a| a == asset))
    }

    /// Read out of GitHub's JSON for one release.
    pub fn from_json(json: &str) -> Option<Release> {
        let tag = field(json, "tag_name")?;
        let assets = fields(json, "browser_download_url")
            .into_iter()
            .filter_map(|url| url.rsplit('/').next().map(str::to_string))
            .collect();
        Some(Release {
            tag,
            name: field(json, "name").filter(|n| !n.is_empty()),
            assets: Some(assets),
        })
    }
}

/// How a download is going, told as it goes: to the command line, which
/// draws it as a bar on stderr, or to the TUI, which draws it in its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Download {
    /// It has begun, and is this many bytes long, where the server said.
    Started(Option<u64>),
    /// This many bytes have arrived. Told often -- what draws it decides
    /// how often to redraw.
    Got(u64),
    /// It is done: this many bytes.
    Finished(u64),
    /// What was downloaded is being unpacked, to this many bytes where the
    /// archive says.
    Unpacking(Option<u64>),
    /// This many bytes of it have been unpacked. Told often, as
    /// [`Download::Got`] is.
    Unpacked(u64),
    /// It is unpacked.
    Opened,
    /// It failed, and an error follows.
    Abandoned,
    /// The release lists no `SHA256SUMS`, so what is about to be downloaded
    /// cannot be checked, and is let through all the same: told before
    /// [`Download::Started`], as a warning. Where checksums are required
    /// ([`checksums_required`]) the download is refused instead.
    Unchecked,
}

/// Where releases come from: GitHub, or in a test, a directory.
pub trait Releases {
    /// The release `tag` of `repo`, or with `None` its newest -- the newest
    /// that is not a pre-release, which is what `/releases/latest` answers.
    fn lookup(&self, repo: &str, tag: Option<&str>) -> Result<Release, LookupError>;

    /// Download and unpack `asset` of the release `tag` of `repo`,
    /// answering the directory it was unpacked into, removed when it is
    /// dropped, and telling `progress` how the download goes.
    fn fetch(
        &self,
        repo: &str,
        tag: &str,
        asset: &str,
        progress: &mut dyn FnMut(Download),
    ) -> Result<Scratch, String>;

    /// Download `asset` of the release `tag` of `repo` without unpacking
    /// it: a VS Code extension, which is a file of its own and not an
    /// archive of a toolchain. Answering the directory it was put in,
    /// removed when it is dropped, and the file in it. Releases that hold
    /// only toolchains, as a test's may, have none to give.
    fn download(
        &self,
        repo: &str,
        tag: &str,
        asset: &str,
        progress: &mut dyn FnMut(Download),
    ) -> Result<(Scratch, PathBuf), String> {
        let _ = progress;
        Err(format!(
            "{asset} of the {tag} release of {repo} cannot be downloaded from here"
        ))
    }
}

/// Releases on GitHub, through `curl` and `tar`, downloaded into the
/// scratch directory of a home (see [`crate::scratch_in`]).
pub struct GitHub {
    home: PathBuf,
    cancel: Option<Arc<AtomicBool>>,
}

impl GitHub {
    /// GitHub's releases, for installing into `home`.
    pub fn new(home: &Path) -> GitHub {
        GitHub {
            home: home.to_path_buf(),
            cancel: None,
        }
    }

    /// The same, with a download given up on -- `curl` stopped, and what it
    /// had fetched taken away -- once `cancel` is set: for `idyllup tui`,
    /// where Ctrl-C is a key, and so does not stop `curl` as the signal
    /// does on the command line.
    pub fn cancellable(home: &Path, cancel: Arc<AtomicBool>) -> GitHub {
        GitHub {
            home: home.to_path_buf(),
            cancel: Some(cancel),
        }
    }
}

impl Releases for GitHub {
    fn lookup(&self, repo: &str, tag: Option<&str>) -> Result<Release, LookupError> {
        let url = match tag {
            None => format!("https://api.github.com/repos/{repo}/releases/latest"),
            Some(tag) => {
                if !valid_tag(tag) {
                    return Err(LookupError::Missing(format!(
                        "`{tag}` is not a release tag"
                    )));
                }
                format!("https://api.github.com/repos/{repo}/releases/tags/{tag}")
            }
        };
        let what = match tag {
            None => "the latest release".to_string(),
            Some(tag) => format!("the {tag} release"),
        };
        // With the token in `GITHUB_TOKEN`, where it is set: a CI job's
        // unnamed requests share its runner's address's rate limit, which a
        // busy provider's runners use up, and then GitHub answers 403.
        let mut curl = curl_https().map_err(LookupError::Failed)?;
        curl.args(["-H", "Accept: application/vnd.github+json"]);
        let token = token();
        let cancel = self.cancel.as_deref();
        let out = run_with_token(curl, &url, token.as_deref(), cancel).map_err(|e| {
            if e == STOPPED {
                LookupError::Stopped
            } else {
                LookupError::Failed(e)
            }
        })?;
        if !out.status.success() {
            let said = redact(&String::from_utf8_lossy(&out.stderr), token.as_deref());
            return Err(lookup_failure(repo, tag, &said, token.is_some()));
        }
        let body = String::from_utf8_lossy(&out.stdout);
        Release::from_json(&body)
            .ok_or_else(|| LookupError::Failed(format!("GitHub named no {what} of {repo}")))
    }

    fn fetch(
        &self,
        repo: &str,
        tag: &str,
        asset: &str,
        progress: &mut dyn FnMut(Download),
    ) -> Result<Scratch, String> {
        let cancel = self.cancel.as_deref();
        fetch(repo, tag, asset, &self.home, cancel, progress).map(|(dir, _)| dir)
    }

    fn download(
        &self,
        repo: &str,
        tag: &str,
        asset: &str,
        progress: &mut dyn FnMut(Download),
    ) -> Result<(Scratch, PathBuf), String> {
        let cancel = self.cancel.as_deref();
        let max = Some(MAX_FILE);
        download(repo, tag, asset, &self.home, max, cancel, progress)
            .map(|(dir, file, _)| (dir, file))
    }
}

/// Download and unpack `asset` of the release `repo` published as `tag`,
/// answering the directory it was unpacked into -- removed when it is
/// dropped, so a failed download takes its partial archive with it -- and
/// how many bytes were fetched.
///
/// How the download goes is told to `progress`. `curl` does the fetching and
/// this watches the file grow -- which is all a progress bar needs, and keeps
/// an HTTP library out of a program whose only job is installing another one.
/// Once `cancel` is set, `curl` is stopped and the download given up on.
pub fn fetch(
    repo: &str,
    tag: &str,
    asset: &str,
    home: &Path,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(Download),
) -> Result<(Scratch, u64), String> {
    let (dir, archive, fetched) = download(repo, tag, asset, home, None, cancel, progress)?;
    open_telling(&archive, &dir, progress)?;
    // What is installed is looked for by name under `dir`; the archive
    // itself is not part of what it holds.
    let _ = std::fs::remove_file(&archive);
    Ok((dir, fetched))
}

/// Download `asset` of the release `repo` published as `tag` into a new
/// directory of its own in `home`'s scratch directory, and leave it as it
/// came: answering the directory -- removed when it is dropped, so a
/// failed download takes its partial file with it -- the file, and how
/// many bytes were fetched. What [`fetch`] unpacks, and how a VS Code
/// extension is fetched: over HTTPS alone, as everything here is. With
/// `max`, a file larger than that many bytes is given up on.
///
/// What arrives is checked against the release's `SHA256SUMS` ([`SUMS`])
/// before it is answered, and refused if it is not what that says. A
/// release that lists none is let through with a warning
/// ([`Download::Unchecked`]), unless checksums are required: always for
/// idyllup's own releases, which have always had one, and for every release
/// with `IDYLLUP_REQUIRE_CHECKSUMS=1` ([`checksums_required`]).
pub fn download(
    repo: &str,
    tag: &str,
    asset: &str,
    home: &Path,
    max: Option<u64>,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(Download),
) -> Result<(Scratch, PathBuf, u64), String> {
    if !valid_tag(tag) {
        return Err(format!("`{tag}` is not a release tag"));
    }
    if !valid_tag(asset) {
        return Err(format!("`{asset}` is not a release file"));
    }
    // As the release workflows name them: the tag is in the URL, not in the
    // file.
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{asset}");
    // First, so that a release that cannot be checked is refused before
    // anything large is fetched.
    let sums = sums_of(repo, tag, cancel).map_err(|e| match e.as_str() {
        STOPPED => format!("the download of {asset} was stopped"),
        _ => e,
    })?;
    if sums.is_none() {
        unchecked(repo, tag, asset, required_for(repo))?;
        progress(Download::Unchecked);
    }
    let dir = scratch_in(home, "idyllup-install")?;
    let archive = dir.join(asset);

    let total = content_length(&url, cancel);
    if let (Some(max), Some(total)) = (max, total)
        && total > max
    {
        return Err(too_big(asset, max));
    }
    let mut child = download_command(&archive, &url, max)?
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run curl: {e}"))?;

    progress(Download::Started(total));
    let grown = || std::fs::metadata(&archive).map(|m| m.len()).unwrap_or(0);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) => {
                let _ = child.kill();
                let _ = child.wait();
                progress(Download::Abandoned);
                return Err(format!("the download of {asset} was stopped"));
            }
            Ok(None) => {
                let got = grown();
                if let Err(e) = within(asset, max, got) {
                    let _ = child.kill();
                    let _ = child.wait();
                    progress(Download::Abandoned);
                    return Err(e);
                }
                progress(Download::Got(got));
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                progress(Download::Abandoned);
                return Err(format!("could not wait for curl: {e}"));
            }
        }
    };
    if !status.success() {
        progress(Download::Abandoned);
        let mut said = String::new();
        if let Some(mut err) = child.stderr.take() {
            let _ = err.read_to_string(&mut said);
        }
        let said = redact(said.trim(), None);
        return Err(curl_failed(&status, &said, repo, tag, asset));
    }
    // Once more now it is done: what arrived between the last look and the
    // end, from a `curl` that did not know the length ahead, and so could
    // not hold it to `--max-filesize`.
    let fetched = finished(asset, max, &archive).inspect_err(|_| progress(Download::Abandoned))?;
    if let Some(sums) = &sums {
        matches_sums(&archive, asset, sums, repo, tag)
            .inspect_err(|_| progress(Download::Abandoned))?;
    }
    progress(Download::Finished(fetched));
    Ok((dir, archive, fetched))
}

/// The file in which every release lists the SHA-256 of each of its files,
/// one `<sha256>  <file>` line each, as `sha256sum` writes it: what every
/// download is checked against.
pub const SUMS: &str = "SHA256SUMS";

/// What [`Download::Unchecked`] is said as.
pub const UNCHECKED: &str = "the release lists no SHA256SUMS, so this download is not \
     checked (IDYLLUP_REQUIRE_CHECKSUMS=1 refuses such a download)";

/// The most a `SHA256SUMS` may be: a line is under two hundred bytes, and a
/// release has a few dozen files at most.
const MAX_SUMS: u64 = 1024 * 1024;

/// Whether a download from a release that lists no `SHA256SUMS` is refused,
/// rather than let through with a warning: with `IDYLLUP_REQUIRE_CHECKSUMS=1`
/// (or `IDYLL_REQUIRE_CHECKSUMS=1`, as Idyll's install script reads it).
pub fn checksums_required() -> bool {
    ["IDYLLUP_REQUIRE_CHECKSUMS", "IDYLL_REQUIRE_CHECKSUMS"]
        .iter()
        .any(|v| std::env::var(v).is_ok_and(|v| v == "1"))
}

/// Whether a download from `repo` must be checked: idyllup's own releases
/// have listed their SHA-256s from the first, so one that lists none is not
/// one of them; anyone else's, where [`checksums_required`] says.
fn required_for(repo: &str) -> bool {
    repo.eq_ignore_ascii_case(crate::lang::Lang::Idyllup.repo()) || checksums_required()
}

/// What a release that lists no `SHA256SUMS` comes to: refused where
/// checksums are `required`, and otherwise let through.
fn unchecked(repo: &str, tag: &str, asset: &str, required: bool) -> Result<(), String> {
    if !required {
        return Ok(());
    }
    let why = if repo.eq_ignore_ascii_case(crate::lang::Lang::Idyllup.repo()) {
        "every release of idyllup lists one"
    } else {
        "IDYLLUP_REQUIRE_CHECKSUMS is set"
    };
    Err(format!(
        "the {tag} release of {repo} lists no {SUMS}, so {asset} cannot be checked, and \
         was not downloaded ({why})"
    ))
}

/// The `SHA256SUMS` of the release `tag` of `repo`, or `None` where GitHub
/// says it has none (a 404). Any other failure is an error, since it says
/// nothing of whether the release has one.
fn sums_of(repo: &str, tag: &str, cancel: Option<&AtomicBool>) -> Result<Option<String>, String> {
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{SUMS}");
    let mut curl = curl_https()?;
    curl.arg("--max-filesize").arg(MAX_SUMS.to_string());
    ask_for_token(&mut curl, &url, false);
    let child = curl
        .spawn()
        .map_err(|e| format!("could not run curl: {e}"))?;
    let out = output(child, cancel)?;
    if !out.status.success() {
        let said = redact(String::from_utf8_lossy(&out.stderr).trim(), None);
        return sums_failure(&said, repo, tag);
    }
    sums_text(out.stdout, repo, tag).map(Some)
}

/// What a failed download of a release's `SHA256SUMS` comes to, from what
/// `curl -f` said: a 404 is a release that has none.
fn sums_failure(said: &str, repo: &str, tag: &str) -> Result<Option<String>, String> {
    if said.contains("error: 404") {
        return Ok(None);
    }
    Err(format!(
        "could not download the {SUMS} of the {tag} release of {repo}, which the download \
         is checked against: {said}"
    ))
}

/// A downloaded `SHA256SUMS`, as text: no larger than [`MAX_SUMS`], and
/// UTF-8.
fn sums_text(bytes: Vec<u8>, repo: &str, tag: &str) -> Result<String, String> {
    if bytes.len() as u64 > MAX_SUMS {
        return Err(format!(
            "the {SUMS} of the {tag} release of {repo} is larger than {}, which no \
             release's is",
            crate::ui::size(MAX_SUMS)
        ));
    }
    String::from_utf8(bytes)
        .map_err(|_| format!("the {SUMS} of the {tag} release of {repo} is not text"))
}

/// The SHA-256 that `sums`, a `SHA256SUMS`, gives `asset`, in lower-case
/// hex: `None` if it lists no such file. A line is `<sha256>  <file>`, or
/// `<sha256> *<file>` as `sha256sum -b` writes it; only an exact name
/// counts. A line for `asset` that is not a SHA-256, or two that differ, is
/// an error: a file that says two things says nothing.
pub fn listed(sums: &str, asset: &str) -> Result<Option<String>, String> {
    let mut found: Option<String> = None;
    for line in sums.lines() {
        let line = line.trim_end_matches('\r');
        let Some((hash, name)) = line.split_once(' ') else {
            continue;
        };
        let name = name.strip_prefix([' ', '*']).unwrap_or(name);
        if name != asset {
            continue;
        }
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                "{SUMS} lists {asset} with `{hash}`, which is no SHA-256"
            ));
        }
        let hash = hash.to_ascii_lowercase();
        match &found {
            Some(other) if *other != hash => {
                return Err(format!("{SUMS} lists {asset} twice, with two SHA-256s"));
            }
            _ => found = Some(hash),
        }
    }
    Ok(found)
}

/// The SHA-256 of the file at `path`, in lower-case hex.
pub fn sha256_of(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Check the `file` downloaded as `asset` of the release `tag` of `repo`
/// against that release's `sums`, answering its SHA-256: an error unless
/// `sums` lists it, with that SHA-256.
pub fn matches_sums(
    file: &Path,
    asset: &str,
    sums: &str,
    repo: &str,
    tag: &str,
) -> Result<String, String> {
    // `edge` and `nightly` (and `edge-<target>`, the newest edge build for
    // one target) are replaced each time they move, and a file is
    // attached to a release (an Apple-silicon build) a little before the
    // release's SHA256SUMS lists it: either can fall between two downloads.
    let channel = tag.split('-').next().unwrap_or(tag);
    let again = if matches!(channel, "edge" | "nightly") {
        format!(
            " The {tag} release is replaced each time it moves: if that happened during the download, run this again."
        )
    } else {
        String::new()
    };
    let Some(want) = listed(sums, asset)? else {
        return Err(format!(
            "the {SUMS} of the {tag} release of {repo} does not list {asset}, so it cannot be \
             checked, and is not installed.{again}"
        ));
    };
    let got = sha256_of(file)?;
    if got != want {
        return Err(format!(
            "{asset} from the {tag} release of {repo} is not what the release's {SUMS} says: \
             it was cut short or changed on the way, and is not installed.{again}\n\
             expected sha256 {want}\n\
             got      sha256 {got}"
        ));
    }
    Ok(got)
}

/// What a failed download of `asset` says, from what ended `curl` -- a
/// signal, or an exit code -- and what it `said` on its standard error.
fn failed_download(signal: Option<i32>, said: &str, repo: &str, tag: &str, asset: &str) -> String {
    // Ended by a signal -- Ctrl-C, which reaches it as it reaches this --
    // it says nothing, and that says nothing of what the release has.
    if let Some(s) = signal {
        return format!("the download of {asset} was stopped (curl ended by signal {s})");
    }
    // Only a 404 says the file is not there; anything else is the
    // network, or GitHub, and says nothing of what the release has.
    if said.is_empty() || said.contains("error: 404") {
        return format!(
            "no build of {tag} for this machine in {repo}.\n\
             Looked for {asset}{}",
            match said {
                "" => String::new(),
                s => format!(" ({s})"),
            }
        );
    }
    format!("could not download {asset} of the {tag} release of {repo}: {said}")
}

/// What a download whose `curl` ended as `status` says: by what ended it.
fn curl_failed(
    status: &std::process::ExitStatus,
    said: &str,
    repo: &str,
    tag: &str,
    asset: &str,
) -> String {
    failed_download(signal_of(status), said, repo, tag, asset)
}

/// The signal that ended a program, where one did.
#[cfg(unix)]
fn signal_of(status: &std::process::ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(status)
}

#[cfg(not(unix))]
fn signal_of(_status: &std::process::ExitStatus) -> Option<i32> {
    None
}

/// Whether `got` bytes of `asset` are within `max`.
fn within(asset: &str, max: Option<u64>, got: u64) -> Result<(), String> {
    match max {
        Some(m) if got > m => Err(too_big(asset, m)),
        _ => Ok(()),
    }
}

/// How long the `file` downloaded as `asset` is, if it is within `max`.
fn finished(asset: &str, max: Option<u64>, file: &Path) -> Result<u64, String> {
    let got = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    within(asset, max, got)?;
    Ok(got)
}

/// The most a file fetched with [`Releases::download`] may be: a VS Code
/// extension is under a megabyte.
pub const MAX_FILE: u64 = 100 * 1024 * 1024;

fn too_big(asset: &str, max: u64) -> String {
    format!(
        "{asset} is larger than {}, which no release's is, so it was not downloaded",
        crate::ui::size(max)
    )
}

/// `curl` to fetch `url` into `file`; with `max`, told to refuse a file
/// larger than that, as well as being watched for one.
fn download_command(file: &Path, url: &str, max: Option<u64>) -> Result<Command, String> {
    let mut curl = curl_https()?;
    if let Some(max) = max {
        curl.arg("--max-filesize").arg(max.to_string());
    }
    curl.arg("-o").arg(file).arg(url);
    Ok(curl)
}

/// Unpack the downloaded `archive` into `dir`, and refuse what it held
/// unless it is all plain files and directories ([`contained`]).
pub fn open(archive: &Path, dir: &Path) -> Result<(), String> {
    open_telling(archive, dir, &mut |_| {})
}

/// [`open`], telling `progress` how far the unpacking has got: how much
/// the archive says it unpacks to ([`unpacked_size`]), and as it goes, how
/// much has been written ([`written`]) -- which is what a bar needs, and
/// works the same with every `tar`, where asking it to say each file would
/// not.
pub fn open_telling(
    archive: &Path,
    dir: &Path,
    progress: &mut dyn FnMut(Download),
) -> Result<(), String> {
    progress(Download::Unpacking(unpacked_size(archive)));
    let opened = unpack(archive, dir, &mut |n| progress(Download::Unpacked(n)))
        .and_then(|()| contained(dir));
    progress(match opened {
        Ok(()) => Download::Opened,
        Err(_) => Download::Abandoned,
    });
    opened
}

/// How many bytes `archive` unpacks to, where it says: a gzip says at its
/// end how long what it holds is -- a `.tar.gz` holds a tar, so a little
/// more than its files -- and a zip lists each file's length in its
/// directory. `None` for anything else, or what cannot be read.
fn unpacked_size(archive: &Path) -> Option<u64> {
    let mut file = std::fs::File::open(archive).ok()?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).ok()?;
    match magic {
        [0x1f, 0x8b, ..] => {
            // ISIZE: the length, modulo 2^32, which no release comes near.
            let mut isize = [0u8; 4];
            file.seek(SeekFrom::End(-4)).ok()?;
            file.read_exact(&mut isize).ok()?;
            Some(u64::from(u32::from_le_bytes(isize))).filter(|&n| n > 0)
        }
        [b'P', b'K', 3, 4] => zip_size(&mut file),
        _ => None,
    }
}

/// The sum of the lengths a zip's central directory gives its files.
/// A zip64, which marks its lengths as too large to say here, says nothing.
fn zip_size(file: &mut std::fs::File) -> Option<u64> {
    const END: &[u8] = b"PK\x05\x06";
    const ENTRY: &[u8] = b"PK\x01\x02";
    let u16_at = |b: &[u8], i: usize| -> Option<u64> {
        Some(u64::from(u16::from_le_bytes(
            b.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let u32_at = |b: &[u8], i: usize| -> Option<u64> {
        Some(u64::from(u32::from_le_bytes(
            b.get(i..i + 4)?.try_into().ok()?,
        )))
    };
    // The end record is the last 22 bytes, or before a comment of at most
    // 65,535.
    let len = file.metadata().ok()?.len();
    let tail = len.min(22 + 65_535);
    file.seek(SeekFrom::End(-(tail as i64))).ok()?;
    let mut end = vec![0u8; tail as usize];
    file.read_exact(&mut end).ok()?;
    let at = end.windows(4).rposition(|w| w == END)?;
    let size = u32_at(&end, at + 12)?;
    let offset = u32_at(&end, at + 16)?;
    if size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF || offset + size > len {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut dir = vec![0u8; size as usize];
    file.read_exact(&mut dir).ok()?;
    let (mut total, mut i) = (0u64, 0usize);
    while i + 46 <= dir.len() {
        if dir.get(i..i + 4)? != ENTRY {
            return None;
        }
        let unpacked = u32_at(&dir, i + 24)?;
        if unpacked == 0xFFFF_FFFF {
            return None;
        }
        total += unpacked;
        let rest = u16_at(&dir, i + 28)? + u16_at(&dir, i + 30)? + u16_at(&dir, i + 32)?;
        i += 46 + rest as usize;
    }
    Some(total).filter(|&n| n > 0)
}

/// How many bytes of files are under `dir` but `archive`, which is
/// unpacked where it was downloaded: how far an unpacking into it has got.
/// Links are not followed, and the walk is bounded as [`contained`]'s is:
/// what is too large to walk is answered in part.
fn written(dir: &Path, archive: &Path) -> u64 {
    let (mut total, mut seen) = (0u64, 0usize);
    let mut todo = vec![(dir.to_path_buf(), 0usize)];
    while let Some((here, depth)) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&here) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                return total;
            }
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.is_file() && entry.path() != archive {
                total += meta.len();
            } else if meta.is_dir() && depth < MAX_DEPTH {
                todo.push((entry.path(), depth + 1));
            }
        }
    }
    total
}

/// How long the file at `url` is, when the server says.
///
/// A release asset redirects to storage elsewhere, so the length that counts is
/// the last response's -- the first is the redirect's own, which is nothing.
fn content_length(url: &str, cancel: Option<&AtomicBool>) -> Option<u64> {
    let child = Command::new(tool("curl").ok()?)
        .args(["-q", "-sIL", "--proto", "=https", "--proto-redir", "=https"])
        .args(CURL_LIMITS)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = output(child, cancel).ok()?;
    lengths(&String::from_utf8_lossy(&out.stdout))
}

/// The last non-zero `Content-Length` among a run of response headers.
fn lengths(headers: &str) -> Option<u64> {
    headers
        .lines()
        .rev()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<u64>().ok())
                .flatten()
        })
        .find(|&n| n > 0)
}

/// Unpack `archive` into `dir`.
///
/// `tar` itself keeps an archive's files inside `dir`: GNU tar and bsdtar
/// both refuse a member named with `..` or an absolute path unless told
/// otherwise, and nothing here tells them. [`contained`] then checks what
/// they made.
///
/// While it runs, `written` is told how many bytes are in `dir`, ten times
/// a second.
fn unpack(archive: &Path, dir: &Path, written: &mut dyn FnMut(u64)) -> Result<(), String> {
    // `tar` reads zip files on Windows, where it is bsdtar.
    let mut child = Command::new(tool("tar")?)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run tar: {e}"))?;
    // Read as it comes, so that a `tar` with much to say cannot fill the
    // pipe and wait on it.
    let said = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut said = Vec::new();
            let _ = err.read_to_end(&mut said);
            said
        })
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                written(self::written(dir, archive));
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("could not wait for tar: {e}"));
            }
        }
    };
    let said = said.and_then(|t| t.join().ok()).unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "could not unpack {}: {}",
            archive.display(),
            String::from_utf8_lossy(&said).trim()
        ));
    }
    Ok(())
}

/// How deep under the directory it is unpacked into an archive may go. A
/// release's deepest file is a few directories down; this is far past that,
/// and far short of what would take a walk long.
pub const MAX_DEPTH: usize = 64;

/// How many files and directories an archive may hold. A release holds a
/// few thousand.
pub const MAX_ENTRIES: usize = 200_000;

/// Refuse what was unpacked into `dir` if any of it is not a plain file or
/// a directory, or if there is too much of it.
///
/// An archive is a download, and what is installed from it is copied by
/// following paths: a link in one could point anywhere on the machine, and
/// the copy would take what it points to; a named pipe or a device would
/// block the copy, or read what is not a file at all. No release has any of
/// them, so each is refused rather than followed or judged. The walk is a
/// loop over a list rather than a recursion, and bounded, so that an archive
/// nested ever deeper fails with an error rather than the stack.
pub fn contained(dir: &Path) -> Result<(), String> {
    contained_within(dir, MAX_DEPTH, MAX_ENTRIES)
}

/// [`contained`], with the bounds given.
fn contained_within(dir: &Path, max_depth: usize, max_entries: usize) -> Result<(), String> {
    let mut seen = 0usize;
    let mut todo = vec![(dir.to_path_buf(), 0usize)];
    while let Some((here, depth)) = todo.pop() {
        let entries = std::fs::read_dir(&here)
            .map_err(|e| format!("could not read {}: {e}", here.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("could not read {}: {e}", here.display()))?;
            seen += 1;
            if seen > max_entries {
                return Err(format!(
                    "the archive holds more than {max_entries} files, which no release does, \
                     so it is not installed"
                ));
            }
            let path = entry.path();
            let kind = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("could not read {}: {e}", path.display()))?
                .file_type();
            if kind.is_dir() {
                if depth + 1 >= max_depth {
                    return Err(format!(
                        "the archive nests directories more than {max_depth} deep, which no \
                         release does, so it is not installed"
                    ));
                }
                todo.push((path, depth + 1));
            } else if !kind.is_file() {
                let what = if kind.is_symlink() {
                    "a link"
                } else {
                    "something that is neither a file nor a directory"
                };
                return Err(format!(
                    "the archive holds {what}, {}, which is not installed: a release has none",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

/// The file called `name` somewhere under `dir`: the shallowest, and of
/// those the first by name.
///
/// A release archive may hold the binaries at its root or inside one directory
/// named after the release; looking rather than assuming survives either.
/// The walk goes no deeper than [`MAX_DEPTH`], and level by level, without
/// recursion.
pub fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for here in &level {
            let direct = here.join(name);
            if direct.is_file() {
                return Some(direct);
            }
        }
        for here in &level {
            let Ok(entries) = std::fs::read_dir(here) else {
                continue;
            };
            // Not through a link: a link is not part of what is looked in.
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect();
            dirs.sort();
            next.extend(dirs);
        }
        if next.is_empty() {
            return None;
        }
        level = next;
    }
    None
}

/// Every string value of the field `name`, in order: the assets' URLs, which
/// are each in an object of their own in a release's list of them.
fn fields(json: &str, name: &str) -> Vec<String> {
    let key = format!("\"{name}\"");
    let mut out = Vec::new();
    let mut rest = json;
    while let Some(at) = rest.find(&key) {
        if let Some(value) = field(rest, name) {
            out.push(value);
        }
        rest = &rest[at + key.len()..];
    }
    out
}

/// One string field of a flat JSON object.
///
/// Enough for the one field wanted out of GitHub's release JSON, and small
/// enough not to want a parser: a release payload has no nested `tag_name`.
fn field(json: &str, name: &str) -> Option<String> {
    let key = format!("\"{name}\"");
    let at = json.find(&key)? + key.len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    let body = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_is_read_out_of_the_release_json() {
        let json = r#"{"url":"x","tag_name":"v0.2.0","name":"Idyll"}"#;
        assert_eq!(field(json, "tag_name").as_deref(), Some("v0.2.0"));
    }

    #[test]
    fn an_escape_in_a_field_is_read_rather_than_ending_it() {
        let json = r#"{"name":"a \"quoted\" thing","tag_name":"v1"}"#;
        assert_eq!(field(json, "name").as_deref(), Some("a \"quoted\" thing"));
        assert_eq!(field(json, "tag_name").as_deref(), Some("v1"));
    }

    #[test]
    fn the_length_that_counts_is_the_one_after_the_redirects() {
        let headers = "HTTP/2 302\r\nlocation: https://objects.example/x\r\ncontent-length: 0\r\n\r\n\
                       HTTP/2 200\r\nContent-Length: 13043907\r\ncontent-type: application/octet-stream\r\n";
        assert_eq!(lengths(headers), Some(13_043_907));
    }

    #[test]
    fn no_length_is_none_rather_than_zero() {
        assert_eq!(
            lengths("HTTP/2 200\r\ntransfer-encoding: chunked\r\n"),
            None
        );
    }

    #[test]
    fn a_release_is_read_with_its_name_and_its_files() {
        let json = r#"{"url":"x","author":{"login":"bot"},"tag_name":"nightly","name":"nightly 2026-11-28 84c9bd8","assets":[{"name":"idyll-x86_64-unknown-linux-gnu.tar.gz","browser_download_url":"https://github.com/idyll-org/Idyll/releases/download/nightly/idyll-x86_64-unknown-linux-gnu.tar.gz"},{"name":"idyll.vsix","browser_download_url":"https://github.com/idyll-org/Idyll/releases/download/nightly/idyll.vsix"}]}"#;
        let r = Release::from_json(json).unwrap();
        assert_eq!(r.tag, "nightly");
        assert_eq!(r.name.as_deref(), Some("nightly 2026-11-28 84c9bd8"));
        assert_eq!(
            r.assets.as_deref().unwrap(),
            ["idyll-x86_64-unknown-linux-gnu.tar.gz", "idyll.vsix"]
        );
        assert!(r.may_have("idyll-x86_64-unknown-linux-gnu.tar.gz"));
        assert!(!r.may_have("idyll-aarch64-unknown-linux-gnu.tar.gz"));
        assert!(Release::tagged("v1").may_have("anything"));
    }

    #[test]
    fn an_archive_laid_out_as_idylls_unpacks_to_what_is_looked_for() {
        // Flat, as Idyll's release workflow makes it: the executable and
        // `requires`, and nothing else.
        let src = crate::scratch_dir("idyllup-archive-src").unwrap();
        let exe = crate::lang::exe("idyll");
        std::fs::write(src.join(&exe), "idyll").unwrap();
        std::fs::write(src.join("requires"), "glade nightly 2026-11-27\n").unwrap();
        let out = crate::scratch_dir("idyllup-archive").unwrap();
        let archive = out.join("idyll-x86_64-unknown-linux-gnu.tar.gz");
        let made = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&*src)
            .arg(&exe)
            .arg("requires")
            .status()
            .unwrap();
        assert!(made.success());
        let into = crate::scratch_dir("idyllup-archive-into").unwrap();
        unpack(&archive, &into, &mut |_| {}).unwrap();
        contained(&into).unwrap();
        assert_eq!(find(&into, &exe), Some(into.join(&exe)));
        assert_eq!(
            std::fs::read_to_string(find(&into, "requires").unwrap()).unwrap(),
            "glade nightly 2026-11-27\n"
        );
    }

    /// A `.tar.gz` holding `files`, each of the bytes given, made by `tar`
    /// from the directory it answers first.
    fn tar_gz(name: &str, files: &[(&str, &[u8])]) -> (Scratch, Scratch, PathBuf) {
        let src = crate::scratch_dir(&format!("idyllup-{name}-src")).unwrap();
        for (file, bytes) in files {
            std::fs::write(src.join(file), bytes).unwrap();
        }
        let out = crate::scratch_dir(&format!("idyllup-{name}")).unwrap();
        let archive = out.join(format!("{name}.tar.gz"));
        let made = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&*src)
            .args(files.iter().map(|(f, _)| f))
            .status()
            .unwrap();
        assert!(made.success());
        (src, out, archive)
    }

    /// A zip holding `files`, stored, laid out as the zip format has it:
    /// each file's header and bytes, then the central directory, then its
    /// end record. What [`unpacked_size`] reads of it is only sizes, so the
    /// CRCs are left at nothing.
    fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, bytes) in files {
            let offset = out.len() as u32;
            let len = bytes.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(bytes);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn how_much_a_tar_gz_unpacks_to_is_what_gzip_says_at_its_end() {
        let files: &[(&str, &[u8])] = &[("idyll", &[7u8; 300_000]), ("requires", b"x")];
        let (src, out, archive) = tar_gz("size", files);
        // The same files tarred without gzip: what the `.tar.gz` holds, near
        // enough, with no `gzip` needed to see it, which Windows has none of.
        let tar = out.join("size.tar");
        let made = Command::new("tar")
            .arg("-cf")
            .arg(&tar)
            .arg("-C")
            .arg(&*src)
            .args(files.iter().map(|(f, _)| f))
            .status()
            .unwrap();
        assert!(made.success());
        let tarred = std::fs::metadata(&tar).unwrap().len();
        // GNU tar pads both to the same length; bsdtar pads only what it
        // writes uncompressed out to a whole record. Either way what the
        // gzip holds is the tar's blocks, no more than that.
        let said = unpacked_size(&archive).unwrap();
        assert!(said > 300_001 && said <= tarred, "{said} of {tarred}");
        assert_eq!(said % 512, 0, "{said}");
    }

    #[test]
    fn how_much_a_zip_unpacks_to_is_the_sum_its_directory_gives() {
        let dir = crate::scratch_dir("idyllup-zip-size").unwrap();
        let archive = dir.join("idyll.zip");
        std::fs::write(
            &archive,
            zip_bytes(&[
                ("idyll.exe", &[1u8; 5000]),
                ("requires", b"glade nightly\n"),
            ]),
        )
        .unwrap();
        assert_eq!(unpacked_size(&archive), Some(5014));
        // Anything else says nothing.
        std::fs::write(&archive, "not an archive").unwrap();
        assert_eq!(unpacked_size(&archive), None);
    }

    #[test]
    fn what_is_unpacked_is_counted_without_the_archive_beside_it() {
        // A download is unpacked into the directory it was downloaded to.
        let dir = crate::scratch_dir("idyllup-written").unwrap();
        let archive = dir.join("idyll.tar.gz");
        std::fs::write(&archive, [0u8; 1000]).unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/idyll"), [0u8; 200]).unwrap();
        std::fs::write(dir.join("requires"), [0u8; 5]).unwrap();
        assert_eq!(written(&dir, &archive), 205);
    }

    #[test]
    fn unpacking_says_how_far_it_has_got() {
        let (_src, _out, archive) = tar_gz("told", &[("idyll", &[3u8; 200_000])]);
        let into = crate::scratch_dir("idyllup-told-into").unwrap();
        let mut told = Vec::new();
        open_telling(&archive, &into, &mut |d| told.push(d)).unwrap();
        assert_eq!(
            told.first(),
            Some(&Download::Unpacking(unpacked_size(&archive)))
        );
        assert_eq!(told.last(), Some(&Download::Opened));
        assert_eq!(written(&into, &archive), 200_000);
        // A failure takes the line away, for the error to be said.
        let mut told = Vec::new();
        std::fs::write(&archive, "not an archive").unwrap();
        let again = crate::scratch_dir("idyllup-told-again").unwrap();
        assert!(open_telling(&archive, &again, &mut |d| told.push(d)).is_err());
        assert_eq!(told.last(), Some(&Download::Abandoned));
    }

    #[test]
    fn an_unpacked_archive_with_a_link_in_it_is_refused() {
        let dir = crate::scratch_dir("idyllup-contained").unwrap();
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/idyll"), "x").unwrap();
        assert!(contained(&dir).is_ok());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", dir.join("a/escape")).unwrap();
            let err = contained(&dir).unwrap_err();
            assert!(err.contains("link"), "{err}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unpacked_archive_with_a_pipe_in_it_is_refused_rather_than_read() {
        let dir = crate::scratch_dir("idyllup-fifo").unwrap();
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/idyll"), "x").unwrap();
        let made = Command::new("mkfifo")
            .arg(dir.join("a/requires"))
            .status()
            .unwrap();
        assert!(made.success());
        let err = contained(&dir).unwrap_err();
        assert!(err.contains("neither a file nor a directory"), "{err}");
        // Nor is one copied, which would wait on it for ever.
        let into = crate::scratch_dir("idyllup-fifo-copy").unwrap();
        let err = crate::toolchain::copy_dir(&dir.join("a"), &into).unwrap_err();
        assert!(err.contains("neither a file nor a directory"), "{err}");
    }

    #[test]
    fn an_archive_nested_too_deep_is_refused_without_running_out_of_stack() {
        let dir = crate::scratch_dir("idyllup-deep").unwrap();
        let mut deep = dir.to_path_buf();
        for _ in 0..MAX_DEPTH + 2 {
            deep.push("d");
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("idyll"), "x").unwrap();
        let err = contained(&dir).unwrap_err();
        assert!(err.contains("more than 64 deep"), "{err}");
        // And looking in it stops at the same depth.
        assert_eq!(find(&dir, "idyll"), None);

        // As deep as a release goes is fine.
        let shallow = crate::scratch_dir("idyllup-shallow").unwrap();
        let at = shallow.join("idyll-x/lib/Std/src/Data");
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("Map.mw"), "x").unwrap();
        contained(&shallow).unwrap();
        assert_eq!(find(&shallow, "Map.mw"), Some(at.join("Map.mw")));
    }

    #[test]
    fn an_archive_of_too_many_files_is_refused() {
        let dir = crate::scratch_dir("idyllup-many").unwrap();
        for i in 0..12 {
            std::fs::write(dir.join(format!("f{i}")), "x").unwrap();
        }
        assert!(contained_within(&dir, MAX_DEPTH, 12).is_ok());
        let err = contained_within(&dir, MAX_DEPTH, 11).unwrap_err();
        assert!(err.contains("more than 11 files"), "{err}");
    }

    #[test]
    fn the_shallowest_file_of_a_name_is_found() {
        let dir = crate::scratch_dir("idyllup-find").unwrap();
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::create_dir_all(dir.join("z")).unwrap();
        std::fs::write(dir.join("a/b/idyll"), "deep").unwrap();
        std::fs::write(dir.join("z/idyll"), "shallow").unwrap();
        assert_eq!(find(&dir, "idyll"), Some(dir.join("z").join("idyll")));
    }

    #[test]
    fn a_refused_lookup_is_told_from_a_release_that_is_not_there() {
        let missing = lookup_failure(
            "idyll-org/Idyll",
            Some("v9.9.9"),
            "curl: (22) The requested URL returned error: 404\n",
            false,
        );
        assert_eq!(
            missing,
            LookupError::Missing("idyll-org/Idyll has published no release tagged v9.9.9".into())
        );
        let bad_token = lookup_failure(
            "idyll-org/Idyll",
            Some("v9.9.9"),
            "curl: (22) The requested URL returned error: 401\n",
            true,
        );
        assert!(
            matches!(&bad_token, LookupError::Failed(s) if s.contains("would not take the token")),
            "{bad_token:?}"
        );
        let limited = lookup_failure(
            "idyll-org/Idyll",
            Some("nightly"),
            "curl: (22) The requested URL returned error: 403\n",
            false,
        );
        let LookupError::Failed(said) = &limited else {
            panic!("{limited:?}");
        };
        assert!(said.contains("rate limit"), "{said}");
        assert!(said.contains("set GITHUB_TOKEN"), "{said}");
        let with_token = lookup_failure(
            "idyll-org/Idyll",
            None,
            "curl: (22) The requested URL returned error: 403\n",
            true,
        );
        assert!(with_token.to_string().contains("token in GITHUB_TOKEN"));
        let offline = lookup_failure(
            "idyll-org/Idyll",
            None,
            "curl: (6) Could not resolve host: api.github.com\n",
            false,
        );
        assert!(
            matches!(&offline, LookupError::Failed(s) if s.contains("Could not resolve host")),
            "{offline:?}"
        );
    }

    #[test]
    fn curl_is_the_systems_own_held_to_https_and_reads_no_curlrc() {
        let curl = curl_https().unwrap();
        let args: Vec<String> = curl
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert_eq!(args[0], "-q", "-q only works first: {args:?}");
        assert!(
            args.windows(2).any(|w| w == ["--proto", "=https"]),
            "{args:?}"
        );
        assert!(
            args.windows(2).any(|w| w == ["--proto-redir", "=https"]),
            "{args:?}"
        );
        let program = PathBuf::from(curl.get_program());
        if cfg!(windows) {
            // Never looked for beside idyllup, where anyone may have put a
            // `curl.exe`.
            assert!(program.is_absolute(), "{}", program.display());
            assert!(
                program.ends_with(Path::new("System32").join("curl.exe")),
                "{}",
                program.display()
            );
            assert!(
                tool("tar")
                    .unwrap()
                    .ends_with(Path::new("System32").join("tar.exe"))
            );
        } else {
            assert_eq!(program, PathBuf::from("curl"));
        }
    }

    /// A one-request HTTP server on this machine, answering what the request
    /// said.
    fn serve_one() -> (String, std::thread::JoinHandle<String>) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(20)))
                .unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
            String::from_utf8_lossy(&got).to_string()
        });
        (url, server)
    }

    /// `curl` as the tests run it against [`serve_one`]: as idyllup runs
    /// it, but over HTTP, which is all a server here speaks.
    fn local_curl(curlrc: &Path) -> Command {
        let mut curl = Command::new(tool("curl").unwrap());
        curl.args(["-q", "-sS", "--noproxy", "*", "--max-time", "20"])
            .env("CURL_HOME", curlrc)
            .env("HOME", curlrc)
            .env("APPDATA", curlrc);
        curl
    }

    #[test]
    fn the_token_goes_to_curl_through_a_pipe_and_never_on_its_command_line() {
        let token = "ghp_not-a-real-token-0123456789";
        // A `.curlrc` asking for `verbose`, which would write the headers --
        // the token among them -- where idyllup shows what curl said.
        let rc = crate::scratch_dir("idyllup-curlrc").unwrap();
        for name in [".curlrc", "_curlrc"] {
            std::fs::write(rc.join(name), "verbose\n").unwrap();
        }
        let (url, server) = serve_one();
        let mut seen = local_curl(&rc);
        ask_for_token(&mut seen, &url, true);
        for arg in seen.get_args() {
            assert!(
                !arg.to_string_lossy().contains(token),
                "the token is on curl's command line: {arg:?}"
            );
        }
        let out = run_with_token(local_curl(&rc), &url, Some(token), None).unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ok");
        assert!(!said.contains(token), "the .curlrc was read: {said}");
        let request = server.join().unwrap();
        assert!(
            request.contains(&format!("Authorization: Bearer {token}\r\n")),
            "{request}"
        );
        assert!(run_with_token(local_curl(&rc), &url, Some("a\nb"), None).is_err());

        // And the `.curlrc` is one curl reads, without `-q`: what the test
        // shows is `-q`'s doing.
        let (url, server) = serve_one();
        let mut plain = Command::new(tool("curl").unwrap());
        plain
            .args(["-sS", "--noproxy", "*", "--max-time", "20"])
            .env("CURL_HOME", &*rc)
            .env("HOME", &*rc)
            .env("APPDATA", &*rc);
        let out = run_with_token(plain, &url, Some(token), None).unwrap();
        server.join().unwrap();
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(token),
            "this curl does not read the .curlrc the test wrote"
        );
    }

    #[test]
    fn what_curl_says_is_shown_without_the_token() {
        let token = "ghp_secret0123";
        let said = "> GET /repos/x HTTP/2\n> authorization: Bearer ghp_secret0123\n\
                    < HTTP/2 403\ncurl: (22) The requested URL returned error: 403 for ghp_secret0123";
        let shown = redact(said, Some(token));
        assert!(!shown.contains(token), "{shown}");
        assert!(
            !shown.to_ascii_lowercase().contains("authorization:"),
            "{shown}"
        );
        assert!(shown.contains("error: 403"), "{shown}");
    }

    #[test]
    fn an_escape_neither_splits_the_token_past_redaction_nor_reaches_the_terminal() {
        let token = "ghp_secret0123";
        let said = "> author\x1b[0mization: Bearer ghp_\x1b[0msecret0123\n\
                    curl: (22) \x1b]0;title\x07error: 403 for ghp_sec\x1b[1mret0123";
        let shown = redact(said, Some(token));
        assert!(!shown.contains(token), "{shown}");
        assert!(
            !shown.contains('\x1b') && !shown.contains('\x07'),
            "{shown:?}"
        );
        assert!(
            !shown.to_ascii_lowercase().contains("authorization:"),
            "{shown}"
        );
        assert!(shown.contains("error: 403 for [GITHUB_TOKEN]"), "{shown}");
    }

    /// A child that waits half a minute, writing nothing.
    fn slow_child() -> Child {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("ping");
            c.args(["-n", "30", "127.0.0.1"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_lookup_stopped_part_way_is_stopped_not_failed() {
        // Asked to stop before curl can have answered: the lookup is
        // `Stopped`, which ends an install, and not `Failed`, from which an
        // install of a tag would go on to download it regardless.
        let home = crate::scratch_dir("idyllup-stopped-lookup").unwrap();
        let github = GitHub::cancellable(&home, Arc::new(AtomicBool::new(true)));
        let got = github.lookup("idyll-org/Idyll", Some("v0.4.0"));
        assert_eq!(got, Err(LookupError::Stopped));
    }

    #[test]
    fn a_child_is_stopped_once_it_is_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let set = cancel.clone();
        let setter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            set.store(true, Ordering::SeqCst);
        });
        let started = std::time::Instant::now();
        let out = output(slow_child(), Some(&cancel));
        setter.join().unwrap();
        assert_eq!(out.unwrap_err(), "stopped");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn what_a_child_writes_is_all_read() {
        // More than a pipe holds, which `output` must read as it comes.
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "for /L %i in (1,1,20000) do @echo line %i"]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args([
                "-c",
                "i=0; while [ $i -lt 20000 ]; do echo line $i; i=$((i+1)); done",
            ]);
            c
        };
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let out = output(child, None).unwrap();
        assert!(out.status.success());
        assert!(out.stdout.len() > 100_000, "{}", out.stdout.len());
    }

    #[test]
    fn a_file_downloaded_on_its_own_is_held_to_a_size() {
        let args = |max| -> Vec<String> {
            download_command(Path::new("x.vsix"), "https://example.com/x.vsix", max)
                .unwrap()
                .get_args()
                .map(|a| a.to_string_lossy().to_string())
                .collect()
        };
        let capped = args(Some(MAX_FILE));
        assert!(
            capped
                .windows(2)
                .any(|w| w == ["--max-filesize", &MAX_FILE.to_string()]),
            "{capped:?}"
        );
        assert_eq!(capped.last().unwrap(), "https://example.com/x.vsix");
        // A toolchain's archive is not.
        assert!(!args(None).iter().any(|a| a == "--max-filesize"));
        assert!(too_big("x.vsix", MAX_FILE).contains("100.0 MiB"));
    }

    /// A file holding `content`, in a scratch directory of its own.
    fn file_of(content: &[u8]) -> (crate::Scratch, PathBuf) {
        let dir = crate::scratch_dir("idyllup-sums").unwrap();
        let file = dir.join("glade-x86_64-unknown-linux-gnu.tar.gz");
        std::fs::write(&file, content).unwrap();
        (dir, file)
    }

    // `printf abc | sha256sum`, and of nothing.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const ASSET: &str = "glade-x86_64-unknown-linux-gnu.tar.gz";
    const REPO: &str = "idyll-org/Glade";

    #[test]
    fn a_file_is_hashed_as_sha256sum_hashes_it() {
        let (_d, file) = file_of(b"abc");
        assert_eq!(sha256_of(&file).unwrap(), ABC);
        let (_d, file) = file_of(b"");
        assert_eq!(sha256_of(&file).unwrap(), EMPTY);
        // Longer than one read, so that the reads are put together.
        let (_d, file) = file_of(&vec![b'a'; 1_000_000]);
        assert_eq!(
            sha256_of(&file).unwrap(),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        assert!(sha256_of(Path::new("/no/such/file")).is_err());
    }

    #[test]
    fn a_download_that_is_what_the_release_says_is_let_through() {
        let (_d, file) = file_of(b"abc");
        let sums = format!("{EMPTY}  glade-x86_64-pc-windows-msvc.zip\n{ABC}  {ASSET}\n");
        assert_eq!(
            matches_sums(&file, ASSET, &sums, REPO, "v0.1.0"),
            Ok(ABC.to_string())
        );
        // `sha256sum -b`'s `*`, upper-case hex, and Windows line ends too.
        let sums = format!("{} *{ASSET}\r\n", ABC.to_ascii_uppercase());
        assert_eq!(
            matches_sums(&file, ASSET, &sums, REPO, "v0.1.0"),
            Ok(ABC.to_string())
        );
    }

    #[test]
    fn a_download_that_is_not_what_the_release_says_is_refused() {
        let (_d, file) = file_of(b"abd");
        let sums = format!("{ABC}  {ASSET}\n");
        let e = matches_sums(&file, ASSET, &sums, REPO, "v0.1.0").unwrap_err();
        assert!(
            e.contains("is not what the release's SHA256SUMS says"),
            "{e}"
        );
        assert!(e.contains(&format!("expected sha256 {ABC}")), "{e}");
        assert!(!e.contains("run this again"), "{e}");
        // A moving tag may have moved in between.
        let e = matches_sums(&file, ASSET, &sums, REPO, "nightly").unwrap_err();
        assert!(e.contains("run this again"), "{e}");
    }

    #[test]
    fn a_download_the_release_does_not_list_is_refused() {
        let (_d, file) = file_of(b"abc");
        // Another file's line, one whose name only begins or ends as this
        // one's does, and a line with no name, list nothing for it.
        let sums = format!(
            "{ABC}  glade-x86_64-pc-windows-msvc.zip\n{ABC}  {ASSET}.sig\n{ABC}  x{ASSET}\n{ABC}\n\n"
        );
        assert_eq!(listed(&sums, ASSET), Ok(None));
        let e = matches_sums(&file, ASSET, &sums, REPO, "v0.1.0").unwrap_err();
        assert!(
            e.contains("does not list glade-x86_64-unknown-linux-gnu.tar.gz"),
            "{e}"
        );
        assert!(matches_sums(&file, ASSET, "", REPO, "v0.1.0").is_err());
    }

    #[test]
    fn a_sums_file_that_says_nothing_sure_of_a_download_is_refused() {
        // Not a SHA-256.
        assert!(listed(&format!("{}  {ASSET}", &ABC[..63]), ASSET).is_err());
        assert!(listed(&format!("{}g  {ASSET}", &ABC[..63]), ASSET).is_err());
        // Two that differ; the same twice is no contradiction.
        assert!(listed(&format!("{ABC}  {ASSET}\n{EMPTY}  {ASSET}\n"), ASSET).is_err());
        assert_eq!(
            listed(&format!("{ABC}  {ASSET}\n{ABC}  {ASSET}\n"), ASSET),
            Ok(Some(ABC.to_string()))
        );
    }

    #[test]
    fn a_release_with_no_sums_is_let_through_unless_they_are_required() {
        assert_eq!(unchecked(REPO, "v0.1.0-alpha", ASSET, false), Ok(()));
        let e = unchecked(REPO, "v0.1.0-alpha", ASSET, true).unwrap_err();
        assert!(e.contains("lists no SHA256SUMS"), "{e}");
        assert!(e.contains("IDYLLUP_REQUIRE_CHECKSUMS"), "{e}");
        // idyllup's own releases always list them.
        assert!(required_for("idyll-org/Idyllup"));
        assert!(required_for("idyll-org/idyllup"));
        let e = unchecked(
            "idyll-org/Idyllup",
            "v0.1.0",
            "idyllup-x86_64-unknown-linux-gnu",
            true,
        )
        .unwrap_err();
        assert!(e.contains("every release of idyllup lists one"), "{e}");
    }

    #[test]
    fn only_a_404_says_a_release_has_no_sums() {
        let said = "curl: (22) The requested URL returned error: 404";
        assert_eq!(sums_failure(said, REPO, "v0.1.0"), Ok(None));
        for said in [
            "curl: (22) The requested URL returned error: 503",
            "curl: (6) Could not resolve host: github.com",
            "",
        ] {
            let e = sums_failure(said, REPO, "v0.1.0").unwrap_err();
            assert!(e.contains("could not download the SHA256SUMS"), "{e}");
        }
    }

    #[test]
    fn a_sums_file_is_held_to_a_size_and_to_text() {
        assert_eq!(
            sums_text(b"x".to_vec(), REPO, "v0.1.0"),
            Ok("x".to_string())
        );
        assert!(sums_text(vec![b'x'; MAX_SUMS as usize + 1], REPO, "v0.1.0").is_err());
        assert!(sums_text(vec![0xff, 0xfe], REPO, "v0.1.0").is_err());
    }

    #[test]
    fn a_file_that_ended_up_too_large_is_refused_once_it_is_done() {
        // As a `curl` that was not told the length leaves it, the last of it
        // arriving after the last look at it.
        let dir = crate::scratch_dir("idyllup-too-large").unwrap();
        let file = dir.join("x.vsix");
        std::fs::write(&file, [0u8; 2048]).unwrap();
        let e = finished("x.vsix", Some(1024), &file).unwrap_err();
        assert!(e.contains("x.vsix is larger than 1.0 KiB"), "{e}");
        assert_eq!(finished("x.vsix", Some(4096), &file), Ok(2048));
        assert_eq!(finished("x.vsix", None, &file), Ok(2048));
        // At the limit is within it; a byte over is not.
        assert_eq!(finished("x.vsix", Some(2048), &file), Ok(2048));
        std::fs::write(&file, [0u8; 2049]).unwrap();
        assert!(finished("x.vsix", Some(2048), &file).is_err());
    }

    #[test]
    fn a_download_ended_by_a_signal_is_stopped_not_missing() {
        let (repo, tag, asset) = ("idyll-org/Idyll", "v0.4.0", "idyll-0.4.0.vsix");
        // Ctrl-C ends curl saying nothing, which is not a 404.
        let said = failed_download(Some(2), "", repo, tag, asset);
        assert!(said.contains("was stopped"), "{said}");
        assert!(!said.contains("no build"), "{said}");
        let said = failed_download(None, "", repo, tag, asset);
        assert!(said.contains("no build of v0.4.0"), "{said}");
        let said = failed_download(None, "curl: (6) Could not resolve host", repo, tag, asset);
        assert!(said.contains("could not download"), "{said}");
    }

    #[test]
    fn how_curl_ended_is_what_a_failed_download_says() {
        let (repo, tag, asset) = ("idyll-org/Idyll", "v0.4.0", "idyll-0.4.0.vsix");
        // A program that exits with an error says nothing of a signal.
        let failed = if cfg!(windows) {
            Command::new("cmd").args(["/C", "exit 22"]).status()
        } else {
            Command::new("sh").args(["-c", "exit 22"]).status()
        }
        .unwrap();
        assert!(curl_failed(&failed, "", repo, tag, asset).contains("no build"));
        // One ended by Ctrl-C was stopped, whatever it said.
        #[cfg(unix)]
        {
            let interrupted = Command::new("sh")
                .args(["-c", "kill -INT $$"])
                .status()
                .unwrap();
            assert_eq!(signal_of(&interrupted), Some(2));
            let said = curl_failed(&interrupted, "", repo, tag, asset);
            assert!(said.contains("was stopped"), "{said}");
        }
    }

    #[test]
    fn a_field_that_is_not_there_is_none() {
        assert_eq!(field(r#"{"a":"b"}"#, "tag_name"), None);
    }

    #[test]
    fn a_tag_that_could_reach_elsewhere_is_refused() {
        assert!(valid_tag("v0.2.0"));
        assert!(valid_tag("v1.2.3"));
        assert!(!valid_tag("../../etc/passwd"));
        assert!(!valid_tag("v1/../v2"));
        assert!(!valid_tag(""));
        assert!(!valid_tag("v1 v2"));
    }
}
