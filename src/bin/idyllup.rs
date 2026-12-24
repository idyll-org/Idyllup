//! `idyllup` — installs and updates Idyll, its tools and its runtimes.
//!
//! The division is rustup's, and for rustup's reasons:
//!
//! * **`idyllup`** looks after the *toolchains* — which versions of Idyll,
//!   and of the runtimes it runs programs on, are on this machine, and
//!   where. It is a program of its own with no Idyll behind it, because it
//!   has to work before Idyll is installed at all.
//! * **`idyll`** is the build system, the way `cargo` is. It builds packages
//!   and knows nothing about installing itself.
//!
//! ```text
//! idyllup install              put the latest Idyll on this machine
//! idyllup install nightly      that channel, `stable`, `nightly` or `edge`, or a version
//! idyllup install idyll edge   Idyll's edge build: master, each time it moves
//! idyllup install idyll-fmt    any tool on its own, at any version
//! idyllup install glade        a runtime on its own (an Idyll brings what it needs)
//! idyllup install bundle       every language and tool at once
//! idyllup install idyllup      replace this program with a release's
//! idyllup update               bring everything, and idyllup itself, up to date
//! idyllup default nightly      follow the nightly builds from now on
//! idyllup default idyll <tc>   make a toolchain the one on the PATH
//! idyllup list                 every toolchain installed
//! idyllup remove idyll <tc>    take one away
//! idyllup show                 what is installed, and where
//! idyllup which                the path to the idyll binary
//! idyllup uninstall            remove it all and undo the PATH entry
//! idyllup vscode               the VS Code extension, and the server it runs
//! idyllup tui                  install, update, default and remove, in a window
//! ```
//!
//! A channel or a version with no tool before it is Idyll's; the tools are
//! `idyllup::lang::TOOLS`. Everything lives under `$IDYLL_HOME`
//! (`~/.idyll`), and `bin` inside it is what joins the `PATH`, holding each
//! tool's default toolchain: see `idyllup::toolchains` for where the others
//! are kept.

use idyllup::lang::{self, Kind, Lang};
use idyllup::release::{Download, GitHub};
use idyllup::toolchains::{self, Build, Came, Manager, Note, Outcome, Request, Step, number};
use idyllup::ui::{self, bold};
use idyllup::vscode::{Failure, Stop};
use idyllup::{
    OnPath, Provenance, bin_dir, closing_hint, exe_name, home, path, uninstall, up_name, version_of,
};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicI32, Ordering};

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // Double-clicked with no arguments is someone who downloaded this to
    // install Idyll, so that is what it does -- and the window is held open
    // afterwards, or everything printed would vanish with it.
    let clicked = idyllup::launched_by_double_click();
    let pause = should_pause(
        clicked,
        argv.is_empty(),
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
    );
    let argv = if pause {
        vec!["install".to_string()]
    } else {
        argv
    };

    let code = match run(&argv) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            ui::error(e);
            ExitCode::FAILURE
        }
    };
    if pause {
        idyllup::wait_for_enter();
    }
    // Stopped by a signal: ended as it would have been, for the shell.
    let signal = INTERRUPTED.load(Ordering::SeqCst);
    if signal != 0 {
        idyllup::vscode::end_by(signal);
    }
    code
}

/// What was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    /// `install [tool] [channel|version]`.
    Install {
        lang: Lang,
        wanted: Option<String>,
    },
    /// `install bundle [channel|version]`: every tool of
    /// [`lang::bundle`], each language's from one release.
    Bundle {
        wanted: Option<String>,
    },
    /// `update [lang] [channel|version]`: with no language, every language
    /// installed, Idyll first.
    Update {
        lang: Option<Lang>,
        wanted: Option<String>,
    },
    /// `default [lang] [toolchain|channel]`: with nothing after, the channel
    /// followed.
    Default {
        lang: Lang,
        which: Option<String>,
    },
    List,
    /// `remove [lang] <toolchain>`.
    Remove {
        lang: Lang,
        name: String,
    },
    Show,
    Which {
        lang: Lang,
    },
    Uninstall,
    /// `vscode [lang]`: the language's VS Code extension, and its toolchain
    /// first if it is not installed, for the server it runs.
    Vscode {
        lang: Lang,
    },
    /// `tui`: the toolchains in a window, and keys to change them.
    Tui,
    Help,
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    /// A release tag, rather than the newest: `--version`.
    version: Option<String>,
    /// Re-install even when this version is already here; remove a runtime
    /// even when an Idyll needs it.
    force: bool,
    /// Leave shell profiles and the registry alone.
    modify_path: bool,
    /// `$IDYLL_HOME`: filled in by `run` for a command that needs it, so
    /// that `help` works whatever it is set to.
    home: PathBuf,
    /// Take the binaries from this directory instead of fetching a release:
    /// what `scripts/install.sh` passes after building them from source.
    from: Option<PathBuf>,
}

fn run(argv: &[String]) -> Result<(), String> {
    let (command, mut opts) = parse(argv)?;
    if matches!(command, Command::Help | Command::Version) {
        return run_in(command, &opts);
    }
    opts.home = home()?;
    // What changes a home is done by one idyllup at a time. `uninstall`
    // takes the lock itself, as it takes the lock file away. Only an
    // install makes a home that is not there.
    let (changes, installs) = match &command {
        // `vscode` installs the language's toolchain, where it is not.
        Command::Install { .. }
        | Command::Bundle { .. }
        | Command::Update { .. }
        | Command::Vscode { .. } => (true, true),
        Command::Remove { .. } => (true, false),
        Command::Default { which, .. } => (which.is_some(), false),
        _ => (false, false),
    };
    if !changes {
        return run_in(command, &opts);
    }
    let home = opts.home.clone();
    idyllup::changing(&home, installs, &mut |w| ui::warn(w), || {
        run_in(command, &opts)
    })
}

fn run_in(command: Command, opts: &Options) -> Result<(), String> {
    match command {
        Command::Install { lang, wanted } => install(lang, wanted, false, opts),
        Command::Bundle { wanted } => bundle(wanted, opts),
        Command::Update { lang, wanted } => update(lang, wanted, opts),
        Command::Default { lang, which } => default(lang, which, opts),
        Command::List => list(opts),
        Command::Remove { lang, name } => remove(lang, &name, opts),
        Command::Show => show(opts),
        Command::Which { lang } => which(lang, opts),
        Command::Uninstall => uninstall(opts),
        Command::Vscode { lang } => vscode(lang, opts),
        // It locks the home for each change it makes, not while it is open.
        Command::Tui => idyllup::tui::run(&opts.home, opts.modify_path),
        Command::Help => {
            help();
            Ok(())
        }
        Command::Version => {
            println!("idyllup {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}

/// Read the command line: the command, then options and the words after it.
fn parse(argv: &[String]) -> Result<(Command, Options), String> {
    let mut opts = Options {
        version: None,
        force: false,
        modify_path: true,
        home: PathBuf::new(),
        from: None,
    };
    let Some((command, rest)) = argv.split_first() else {
        return Ok((Command::Help, opts));
    };
    let mut words: Vec<String> = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--version" => {
                opts.version = Some(
                    it.next()
                        .ok_or("`--version` needs a tag, e.g. `--version v0.2.0`")?
                        .clone(),
                );
            }
            "--force" => opts.force = true,
            "--no-modify-path" => opts.modify_path = false,
            "--from" => {
                opts.from = Some(PathBuf::from(
                    it.next()
                        .ok_or("`--from` needs a directory holding the binaries")?,
                ));
            }
            other if !other.starts_with('-') => words.push(other.to_string()),
            other => return Err(format!("`{other}` is not an option here")),
        }
    }
    // A tool first, if one is named; then at most one word more.
    let lang = words.first().and_then(|w| Lang::named(w));
    if command == "install" && words.first().is_some_and(|w| w == "bundle") {
        if let Some(extra) = words.get(2) {
            return Err(format!("`{extra}` is not an option here"));
        }
        if opts.from.is_some() {
            return Err(
                "`--from` holds one toolchain's binaries, not a bundle's: install the bundle \
                 from releases, and the build with `idyllup install --from <dir>`"
                    .to_string(),
            );
        }
        if let (Some(word), Some(tag)) = (words.get(1), &opts.version) {
            return Err(format!(
                "`{word}` and `--version {tag}` both say which bundle: give one of them"
            ));
        }
        let wanted = opts.version.clone().or(words.get(1).cloned());
        return Ok((Command::Bundle { wanted }, opts));
    }
    // The bundle is a way to install, not a tool: what is installed of it is
    // updated, made the default and removed tool by tool.
    if command != "install" && words.first().is_some_and(|w| w == "bundle") {
        return Err(match command.as_str() {
            "update" => "the bundle is not kept as one: `idyllup update` updates every tool \
                         installed, and `idyllup install bundle` installs what is missing"
                .to_string(),
            other => format!(
                "the bundle is not a tool: it is installed with `idyllup install bundle`, \
                 and `idyllup {other}` takes a tool, such as `idyll` or `idyll-fmt`"
            ),
        });
    }
    let after: &[String] = if lang.is_some() { &words[1..] } else { &words };
    let at_most = |n: usize| match after.get(n) {
        Some(extra) => Err(format!("`{extra}` is not an option here")),
        None => Ok(()),
    };
    let one = after.first().cloned();
    let cmd = match command.as_str() {
        "install" => {
            at_most(1)?;
            Command::Install {
                lang: lang.unwrap_or(Lang::Idyll),
                wanted: opts.version.clone().or(one),
            }
        }
        "update" => {
            at_most(1)?;
            Command::Update {
                lang,
                wanted: opts.version.clone().or(one),
            }
        }
        "default" => {
            at_most(1)?;
            Command::Default {
                lang: lang.unwrap_or(Lang::Idyll),
                which: one,
            }
        }
        "remove" => {
            at_most(1)?;
            let lang = lang.unwrap_or(Lang::Idyll);
            let name = one.ok_or_else(|| {
                format!(
                    "which {} toolchain? `idyllup list` says what is installed",
                    lang.name()
                )
            })?;
            Command::Remove { lang, name }
        }
        "vscode" => {
            at_most(0)?;
            // The extension is the release's its toolchain came from: a
            // version of its own, or binaries from elsewhere, would be
            // taken and then not used.
            for (given, option) in [
                (opts.version.is_some(), "--version"),
                (opts.from.is_some(), "--from"),
            ] {
                if given {
                    return Err(format!(
                        "`{option}` is not an option of `idyllup vscode`: it installs the \
                         extension of the release the language's toolchain came from. Install \
                         that toolchain first: `idyllup install`"
                    ));
                }
            }
            Command::Vscode {
                lang: lang.unwrap_or(Lang::Idyll),
            }
        }
        "which" => {
            at_most(0)?;
            Command::Which {
                lang: lang.unwrap_or(Lang::Idyll),
            }
        }
        "list" | "show" | "uninstall" | "tui" => {
            if let Some(extra) = words.first() {
                return Err(format!("`{extra}` is not an option here"));
            }
            match command.as_str() {
                "list" => Command::List,
                "show" => Command::Show,
                "tui" => Command::Tui,
                _ => Command::Uninstall,
            }
        }
        "help" | "--help" | "-h" => Command::Help,
        "--version" | "-V" => Command::Version,
        other => {
            return Err(format!(
                "`{other}` is not a idyllup command. Try `idyllup help`."
            ));
        }
    };
    Ok((cmd, opts))
}

/// What says notes as rustup would: on stderr, with a download drawn as a
/// progress bar.
fn sayer() -> impl FnMut(Note) {
    let mut bar: Option<ui::Progress> = None;
    move |note| match note {
        Note::Info(s) => ui::info(s),
        Note::Warn(s) => ui::warn(s),
        Note::Download(Download::Started(total)) => bar = Some(ui::Progress::new(total)),
        Note::Download(Download::Got(n)) => {
            if let Some(b) = &mut bar {
                b.update(n);
            }
        }
        Note::Download(Download::Finished(n)) => {
            if let Some(b) = bar.take() {
                b.finish(n);
            }
        }
        Note::Download(Download::Abandoned) => {
            if let Some(b) = bar.take() {
                b.abandon();
            }
        }
        Note::Download(Download::Unchecked) => ui::warn(idyllup::release::UNCHECKED),
    }
}

/// `idyllup update`: the tool named, or every one installed, Idyll first
/// -- which is installed if it is not, as `update` always has -- and then
/// idyllup itself, from its own releases. One that fails is said, and the
/// rest are updated still: idyllup above all, as a newer one may be what
/// puts the failure right.
fn update(lang: Option<Lang>, wanted: Option<String>, opts: &Options) -> Result<(), String> {
    if let Some(lang) = lang {
        return install(lang, wanted, true, opts);
    }
    let idyll = install(Lang::Idyll, wanted.clone(), true, opts);
    // A channel or version named is Idyll's, and `--from` holds one
    // language's binaries.
    let mut failed = Vec::new();
    if wanted.is_some() || opts.from.is_some() {
        idyll?;
    } else {
        if let Err(e) = idyll {
            ui::warn(format!("could not update {}: {e}", Lang::Idyll.name()));
            failed.push(Lang::Idyll.name());
        }
        for lang in Lang::all().filter(|l| *l != Lang::Idyll) {
            if toolchains::installed(&opts.home, lang).is_empty() {
                continue;
            }
            if let Err(e) = install(lang, None, true, opts) {
                ui::warn(format!("could not update {}: {e}", lang.name()));
                failed.push(lang.name());
            }
        }
        // idyllup is not in Idyll's releases, but its own: brought up to
        // date last, and only said where that cannot be done, as it is not
        // what was asked to be updated.
        if let Err(e) = install_idyllup(None, opts) {
            ui::warn(format!("could not update idyllup: {e}"));
        }
    }
    match failed.as_slice() {
        [] => Ok(()),
        names => Err(format!("could not update {}", names.join(", "))),
    }
}

/// `idyllup default [lang] [toolchain|channel]`.
fn default(lang: Lang, which: Option<String>, opts: &Options) -> Result<(), String> {
    if !lang.has_toolchains() {
        return Err(format!(
            "{0} has no toolchains to choose from: `idyllup install {0} <version>` puts that \
             version in bin, and it follows its own stable releases",
            lang.name()
        ));
    }
    let Some(which) = which else {
        println!("{}", toolchains::channel(&opts.home, lang).name());
        return Ok(());
    };
    let target = idyllup::target_triple().unwrap_or("unknown");
    let github = GitHub::new(&opts.home);
    let mut note = sayer();
    let mut m = Manager::new(opts.home.clone(), target, &github, &mut note);
    m.set_default(lang, &which)?;
    drop(m);
    warn_if_hidden(lang, &opts.home);
    Ok(())
}

/// Put a toolchain in place.
///
/// `updating` changes what is *said*, and that the default it replaces is
/// taken away rather than kept beside it.
///
/// What it says follows rustup: what it is about to do, the download as a
/// progress bar, each component as it goes in, and a line at the end saying
/// what changed.
fn install(
    lang: Lang,
    wanted: Option<String>,
    updating: bool,
    opts: &Options,
) -> Result<(), String> {
    if !lang.has_toolchains() {
        return install_idyllup(wanted, opts);
    }
    let bin = bin_dir(&opts.home);
    let exe = bin.join(lang.exe());
    let before = version_of(&exe);
    let first = !bin.join(exe_name()).exists();
    // Whether this puts the language in `bin` for the first time.
    let new_here = std::fs::symlink_metadata(&exe).is_err();
    // `--from` fetches nothing, so it needs no published build for here.
    let target = match &opts.from {
        Some(_) => idyllup::target_triple().unwrap_or("unknown"),
        None => idyllup::target_triple()?,
    };
    let req = Request {
        lang,
        wanted,
        from: opts.from.clone(),
        force: opts.force,
        updating,
    };
    let github = GitHub::new(&opts.home);
    let mut note = sayer();
    let mut m = Manager::new(opts.home.clone(), target, &github, &mut note);
    let out = m.install(&req)?;
    drop(m);

    let was = Before {
        version: before,
        first,
        new_here,
        hint: true,
    };
    let mut add = path::add;
    let mut place_self = install_self;
    let mut say = sayer();
    let mut fx = Effects {
        add: &mut add,
        place_self: &mut place_self,
        say: &mut say,
    };
    for line in after_install(lang, &out, &was, updating, opts, &mut fx)? {
        println!("{line}");
    }
    warn_if_hidden(lang, &opts.home);
    Ok(())
}

/// What is said where the `lang` a shell would run is not the one in `home`'s
/// `bin` (see [`idyllup::hidden_by`]): `None` where it is, or `PATH` is not
/// set.
fn hidden_note(lang: Lang, home: &Path) -> Option<String> {
    let bin = bin_dir(home);
    let path = std::env::var_os("PATH")?;
    let other = idyllup::hidden_by(&path, &bin, &lang.exe())?;
    let said = version_of(&other)
        .map(|v| format!(", which says it is {v}"))
        .unwrap_or_default();
    Some(format!(
        "the `{name}` your shell runs is {}{said}: it comes before {} on your PATH, so \
         it is not the {name} idyllup installs and updates. Remove it, or put {} first \
         on your PATH",
        other.display(),
        bin.display(),
        bin.display(),
        name = lang.name()
    ))
}

/// Warn where the `lang` a shell would run is not the one idyllup put in
/// `bin`: an update would seem to have changed nothing.
fn warn_if_hidden(lang: Lang, home: &Path) {
    if let Some(note) = hidden_note(lang, home) {
        ui::warn(note);
    }
}

/// What `install` saw before it put anything in place.
struct Before {
    /// What the language's executable in `bin` said of its version.
    version: Option<String>,
    /// Whether `bin` held no `idyll`.
    first: bool,
    /// Whether `bin` held nothing of the language's.
    new_here: bool,
    /// Whether to end, where it is new here, with how to start using it:
    /// in a bundle, only after the first tool.
    hint: bool,
}

/// What [`after_install`] does to the machine: [`path::add`] and
/// [`install_self`], but in a test what stands in for them.
struct Effects<'a> {
    add: &'a mut dyn FnMut(&Path) -> Result<OnPath, String>,
    place_self: &'a mut dyn FnMut(&Path) -> Result<(), String>,
    say: &'a mut dyn FnMut(Note),
}

/// What the command line does after `Manager::install` did `out`: the rest
/// of an install -- idyllup in `bin`, `bin` on the PATH -- where there is
/// a rest, and the lines it ends with, to be printed.
fn after_install(
    lang: Lang,
    out: &Outcome,
    was: &Before,
    updating: bool,
    opts: &Options,
    fx: &mut Effects,
) -> Result<Vec<String>, String> {
    let bin = bin_dir(&opts.home);
    let exe = bin.join(lang.exe());
    let mut lines = Vec::new();
    if !out.changed {
        let hint = unchanged_path(lang, updating, opts, fx.add, fx.say);
        let have = was.version.clone().unwrap_or_else(|| out.build.describe());
        lines.push(String::new());
        lines.push(format!("  {} unchanged - {have}", bold(lang.name())));
        for n in &out.notes {
            (fx.say)(Note::Info(n.clone()));
        }
        lines.push(String::new());
        lines.extend(hint);
        return Ok(lines);
    }
    // Only the default put in `bin`, which held another build: not an
    // update, nor an install, of anything. Nothing more is put in place.
    if out.repaired {
        let hint = unchanged_path(lang, updating, opts, fx.add, fx.say);
        lines.push(String::new());
        lines.push(format!("  {}", repaired_line(lang, &out.build)));
        lines.push(String::new());
        lines.extend(hint);
        return Ok(lines);
    }

    // idyllup itself. The release's copy is preferred over the running one
    // (see `Manager::install`). A release that predates idyllup carries
    // none, and then the program that is running puts itself in place
    // instead, which is what makes a downloaded idyllup all anyone needs to
    // fetch.
    if !out.idyllup {
        (fx.place_self)(&bin)?;
    }
    // Whether `bin` was put on the PATH, or was there already: if not,
    // what is said at the end says to put it there, and not to source an
    // `env` that may not be idyllup's. `None` where the PATH was left alone.
    let on_path = changed_path(updating, was.new_here, opts, fx.add, fx.say);
    for name in &out.removed {
        (fx.say)(Note::Info(format!(
            "removed {} {name}, which this replaces",
            lang.name()
        )));
    }

    // What changed, in one line, as rustup ends.
    let after = version_of(&exe);
    let from = match out.build.record.as_ref().map(|r| &r.provenance) {
        Some(Provenance::Local) => " (local build)",
        _ => "",
    };
    let lname = bold(lang.name());
    lines.push(String::new());
    lines.push(match (&was.version, &after) {
        (Some(b), Some(a)) if b != a => {
            format!("  {lname} updated - {a}{from} (from {})", number(b))
        }
        (Some(_), Some(a)) => format!("  {lname} reinstalled - {a}{from}"),
        (None, Some(a)) => format!("  {lname} installed - {a}{from}"),
        (_, None) => format!("  {lname} installed - {}", out.build.name),
    });
    for b in &out.also {
        lines.push(format!(
            "  {} installed - {} ({})",
            bold(b.lang.name()),
            b.describe(),
            if b.default {
                "the default"
            } else {
                "beside the default, for this"
            }
        ));
    }
    lines.push(String::new());
    if was.first && bin.join(exe_name()).exists() {
        lines.extend(
            [
                "  idyll new <name>         start a package",
                "  idyll build              build the package here",
                "  idyll run                build and run it",
                "  idyll test               run its @test functions",
                "  idyllup update           bring the toolchain up to date",
                "",
            ]
            .map(str::to_string),
        );
    }
    if was.version.is_none()
        && was.hint
        && let Some(on_path) = on_path
    {
        lines.push(closing_hint(
            on_path,
            cfg!(windows),
            lang.name(),
            &idyllup::env_file(&opts.home),
            &bin,
        ));
    }
    Ok(lines)
}

/// `idyllup install idyllup [wanted]`, and `update idyllup`: the
/// idyllup of a release put in `bin`, in place of the one there.
fn install_idyllup(wanted: Option<String>, opts: &Options) -> Result<(), String> {
    if opts.from.is_some() {
        return Err(
            "`--from` holds a toolchain's binaries: idyllup is put in bin by \
             `idyllup install idyllup [version]`"
                .to_string(),
        );
    }
    let target = idyllup::target_triple()?;
    let github = GitHub::new(&opts.home);
    let mut note = sayer();
    let mut m = Manager::new(opts.home.clone(), target, &github, &mut note);
    let out = m.install_idyllup(wanted.as_deref(), opts.force)?;
    drop(m);
    println!();
    println!("  {}", out.said().replacen("idyllup", &bold("idyllup"), 1));
    println!();
    Ok(())
}

/// `idyllup install bundle [wanted]`: every tool of [`lang::bundle`], and
/// a line for each of what became of it -- installed, passed over as not
/// published yet, or failed -- then the rest of an install, once.
fn bundle(wanted: Option<String>, opts: &Options) -> Result<(), String> {
    let target = idyllup::target_triple()?;
    let bin = bin_dir(&opts.home);
    let first = !bin.join(exe_name()).exists();
    let before: Vec<(Lang, Option<String>, bool)> = lang::bundle()
        .into_iter()
        .map(|l| {
            let exe = bin.join(l.exe());
            (
                l,
                version_of(&exe),
                std::fs::symlink_metadata(&exe).is_err(),
            )
        })
        .collect();
    ui::info(format!("installing the bundle: {}", lang::bundle_names()));
    let github = GitHub::new(&opts.home);
    let mut note = sayer();
    let mut m = Manager::new(opts.home.clone(), target, &github, &mut note);
    let done = m.install_bundle(wanted.as_deref(), opts.force)?;
    drop(m);

    // idyllup goes in `bin` once: the release's, where it brought one, and
    // this program where none did.
    let mut placed = done
        .steps
        .iter()
        .any(|(_, s)| matches!(s, Step::Installed(out) if out.idyllup));
    let mut hinted = false;
    let mut lines = Vec::new();
    for (lang, step) in &done.steps {
        let name = bold(lang.name());
        match step {
            Step::Installed(out) => {
                let (version, new_here) = before
                    .iter()
                    .find(|(l, _, _)| l == lang)
                    .map(|(_, v, n)| (v.clone(), *n))
                    .unwrap_or((None, true));
                let was = Before {
                    version,
                    first: first && *lang == Lang::Idyll,
                    new_here,
                    hint: !hinted,
                };
                let mut add = path::add;
                let mut place_self = |bin: &Path| {
                    if placed {
                        return Ok(());
                    }
                    placed = true;
                    install_self(bin)
                };
                let mut say = sayer();
                let mut fx = Effects {
                    add: &mut add,
                    place_self: &mut place_self,
                    say: &mut say,
                };
                let hint = was.hint && was.version.is_none();
                let said = after_install(*lang, out, &was, false, opts, &mut fx)?;
                hinted |= hint;
                lines.extend(said.into_iter().filter(|l| !l.is_empty()));
            }
            Step::WithLanguage(Came::Placed) => {
                lines.push(format!("  {name} installed with idyll, from its release"))
            }
            Step::WithLanguage(Came::Unchanged) => {
                lines.push(format!("  {name} unchanged, as idyll is"))
            }
            Step::WithLanguage(Came::NotPlaced) => lines.push(format!(
                "  {name} kept - the release's is older than this one, or it has none"
            )),
            Step::Skipped(why) => lines.push(format!("  {name} passed over - {why}")),
            Step::Failed(e) => lines.push(format!("  {name} failed - {e}")),
        }
    }
    println!();
    for line in lines {
        println!("{line}");
    }
    println!();
    for lang in Lang::tools() {
        if bin_dir(&opts.home).join(lang.exe()).is_file() {
            warn_if_hidden(lang, &opts.home);
        }
    }
    let failed: Vec<&str> = done.failed().iter().map(|l| l.name()).collect();
    match failed.as_slice() {
        [] => Ok(()),
        names => Err(format!("could not install {}", names.join(", "))),
    }
}

/// What is said of an install or update whose only change was to put the
/// default in `bin`, which held another build.
fn repaired_line(lang: Lang, b: &Build) -> String {
    format!(
        "{} {} put in bin, which held another build",
        bold(lang.name()),
        b.describe()
    )
}

/// The signal that stopped `idyllup vscode` while it ran the editor, if
/// one did: what `main` ends by, once what was done is said.
static INTERRUPTED: AtomicI32 = AtomicI32::new(0);

/// `idyllup vscode [lang]`: the extension that runs `lang`'s
/// language server, put in VS Code -- and `lang`'s toolchain installed
/// first, as `idyllup install` installs it, where it is not in `bin`, for
/// that server is part of it.
fn vscode(lang: Lang, opts: &Options) -> Result<(), String> {
    if idyllup::vscode::of(lang).is_none() {
        return Err(idyllup::vscode::none_for(lang));
    }
    if !bin_dir(&opts.home).join(lang.exe()).is_file() {
        ui::info(format!(
            "{0} is not installed: installing it first, for `{0} lsp`, the language server",
            lang.name()
        ));
        install(lang, None, false, opts)?;
    }
    let github = GitHub::new(&opts.home);
    let editor = idyllup::vscode::editor();
    let mut note = sayer();
    // Ctrl-C while the editor runs stops it, and what it started, rather
    // than leaving them running: on Unix they are not sent the terminal's.
    // And then this ends as the signal would have ended it, once the home
    // is unlocked ([`INTERRUPTED`]).
    let said = idyllup::vscode::install(
        &opts.home,
        &github,
        lang,
        editor.as_ref(),
        Stop::OnInterrupt,
        &mut note,
    )
    .map_err(|f| {
        if let Failure::Stopped {
            signal: Some(s), ..
        } = &f
        {
            INTERRUPTED.store(*s, Ordering::SeqCst);
        }
        f.to_string()
    })?;
    println!();
    for line in said.lines() {
        println!("  {line}");
    }
    println!();
    Ok(())
}

/// After an install that put something in place: `bin` on the PATH --
/// through `add`, which is [`path::add`] but in a test -- unless this is an
/// update of a language already in `bin` (`new_here` says it was not), which
/// leaves the PATH as the person left it ([`idyllup::changes_path`]).
/// Answers whether `bin` is on the PATH, or `None` where it was left alone.
fn changed_path(
    updating: bool,
    new_here: bool,
    opts: &Options,
    add: &mut dyn FnMut(&Path) -> Result<OnPath, String>,
    say: &mut dyn FnMut(Note),
) -> Option<bool> {
    if !idyllup::changes_path(updating, new_here) {
        return None;
    }
    let bin = bin_dir(&opts.home);
    Some(idyllup::put_on_path_with(&bin, opts.modify_path, add, say).is_on())
}

/// After an install that found everything in place: nothing to put there,
/// but `bin` still goes on the PATH where it is not -- through `add`, which
/// is [`path::add`] but in a test -- as an install leaves the language on it,
/// whatever an earlier one did. Not on an update, which leaves the PATH as
/// the person left it ([`idyllup::changes_path`]: what is unchanged was in
/// `bin` already). Answers what is said last, where `bin` was put on the
/// PATH just now.
fn unchanged_path(
    lang: Lang,
    updating: bool,
    opts: &Options,
    add: &mut dyn FnMut(&Path) -> Result<OnPath, String>,
    say: &mut dyn FnMut(Note),
) -> Option<String> {
    if !idyllup::changes_path(updating, false) {
        return None;
    }
    let bin = bin_dir(&opts.home);
    match idyllup::put_on_path_with(&bin, opts.modify_path, add, say) {
        OnPath::Added => Some(closing_hint(
            true,
            cfg!(windows),
            lang.name(),
            &idyllup::env_file(&opts.home),
            &bin,
        )),
        _ => None,
    }
}

/// Put the running program in `bin` ([`idyllup::install_self`]), saying so.
fn install_self(bin: &Path) -> Result<(), String> {
    if idyllup::install_self(bin)? {
        ui::info(format!("installing component '{}'", bold("idyllup")));
    }
    Ok(())
}

/// A toolchain's line in `list` and `show`.
fn line(b: &Build, home: &Path) -> String {
    let mut said = vec![b.describe()];
    if b.default {
        said.push("default".to_string());
    }
    if b.legacy() {
        said.push("in bin only".to_string());
    }
    let mut text = format!("  {:<40} {}", b.name, said.join(", "));
    if let Some(dir) = &b.dir {
        for runtime in Lang::runtimes() {
            let Some(linked) = toolchains::linked_runtime(dir, b.lang, runtime) else {
                continue;
            };
            let in_bin = bin_dir(home).join(runtime.exe());
            if std::path::absolute(&in_bin).ok() != Some(linked.clone()) {
                text.push_str(&format!("\n  {:<40} runs {}", "", linked.display()));
            }
        }
    }
    text
}

/// `idyllup list`: every toolchain of every language.
fn list(opts: &Options) -> Result<(), String> {
    let mut any = false;
    for lang in Lang::all() {
        let builds = toolchains::installed(&opts.home, lang);
        if builds.is_empty() {
            continue;
        }
        any = true;
        println!("{}", bold(lang.name()));
        for b in &builds {
            println!("{}", line(b, &opts.home));
        }
    }
    if !any {
        println!(
            "nothing is installed in {}. Run `idyllup install`.",
            opts.home.display()
        );
    }
    Ok(())
}

/// `idyllup remove [lang] <toolchain>`.
fn remove(lang: Lang, name: &str, opts: &Options) -> Result<(), String> {
    let target = idyllup::target_triple().unwrap_or("unknown");
    let github = GitHub::new(&opts.home);
    let mut note = sayer();
    let mut m = Manager::new(opts.home.clone(), target, &github, &mut note);
    m.remove(lang, name, opts.force)
}

fn show(opts: &Options) -> Result<(), String> {
    let bin = bin_dir(&opts.home);
    println!("home       {}", opts.home.display());
    println!("binaries   {}", bin.display());
    println!(
        "target     {}",
        idyllup::target_triple().unwrap_or("unknown")
    );
    println!(
        "channel    {}",
        toolchains::channel(&opts.home, Lang::Idyll).name()
    );
    println!(
        "source     {}",
        match toolchains::default_build(&opts.home, Lang::Idyll).and_then(|b| b.record) {
            Some(r) => match r.provenance {
                Provenance::Release(tag) => format!("release {tag}"),
                Provenance::Local => "a local build".to_string(),
            },
            None => "unknown".to_string(),
        }
    );
    println!();
    println!("{}", bold("installed components"));
    println!("--------------------");
    for (component, file) in components() {
        let at = bin.join(&file);
        match version_of(&at) {
            Some(v) => println!("{v}"),
            None if at.exists() => println!("{component} (would not say its version)"),
            // Only idyll and idyllup are always there.
            None if component != "idyll" && component != "idyllup" => {}
            None => println!("{component} (not installed)"),
        }
    }
    for lang in Lang::tools() {
        if bin.join(lang.exe()).is_file() {
            warn_if_hidden(lang, &opts.home);
        }
    }
    let all = toolchains::list(&opts.home);
    if !all.is_empty() {
        println!();
        println!("{}", bold("installed toolchains"));
        println!("--------------------");
        for lang in Lang::all() {
            for b in all.iter().filter(|b| b.lang == lang) {
                println!("{} {}", lang.name(), line(b, &opts.home).trim_start());
            }
            if lang != Lang::Idyll && all.iter().any(|b| b.lang == lang) {
                println!(
                    "{} follows {}",
                    lang.name(),
                    toolchains::channel(&opts.home, lang).name()
                );
            }
        }
    }
    Ok(())
}

/// What an install puts in `bin` that says its version: `idyll`, idyllup,
/// and the other tools' executables.
fn components() -> Vec<(&'static str, String)> {
    let mut all = vec![
        ("idyll", exe_name().to_string()),
        ("idyllup", up_name().to_string()),
    ];
    for lang in Lang::all().filter(|l| *l != Lang::Idyll) {
        all.push((lang.name(), lang.exe()));
    }
    all
}

fn which(lang: Lang, opts: &Options) -> Result<(), String> {
    let at = bin_dir(&opts.home).join(lang.exe());
    if !at.exists() {
        return Err(format!(
            "{} is not installed at {}. Run `idyllup install{}`.",
            lang.name(),
            at.display(),
            if lang == Lang::Idyll {
                String::new()
            } else {
                format!(" {}", lang.name())
            }
        ));
    }
    println!("{}", at.display());
    Ok(())
}

fn uninstall(opts: &Options) -> Result<(), String> {
    let as_given = &opts.home;
    let Ok(meta) = std::fs::symlink_metadata(as_given) else {
        return Err(format!("idyll is not installed at {}", as_given.display()));
    };
    // A home that is a link is cleared where it points, and then the link
    // is what goes.
    let linked = meta.file_type().is_symlink();
    let home = if linked {
        let real = std::fs::canonicalize(as_given)
            .map_err(|e| format!("could not follow the link {}: {e}", as_given.display()))?;
        idyllup::simplified(&real)
    } else {
        as_given.clone()
    };
    if !uninstall::is_idyll_home(&home) {
        return Err(format!(
            "{} does not look like a home idyllup made -- it has no {}, nor a toolchain's \
             file moved aside in bin -- so nothing was taken away",
            as_given.display(),
            uninstall::MARKER
        ));
    }
    let lock = idyllup::lock(&home, false)?;
    if let Some(w) = &lock.warning {
        ui::warn(w);
    }
    // Where a profile could not be changed it still sources `env`, which is
    // then kept: every new shell would say it is missing.
    let mut keep = Vec::new();
    if opts.modify_path {
        match path::remove(&bin_dir(as_given)) {
            Ok(true) => ui::info("removing the PATH entry"),
            Ok(false) => {}
            Err(e) => {
                ui::warn(format!("could not update PATH: {e}"));
                keep.push("env");
            }
        }
    }
    let langs: Vec<Lang> = Lang::all()
        .filter(|l| *l == Lang::Idyll || !toolchains::installed(&home, *l).is_empty())
        .collect();
    for (component, file) in components() {
        if bin_dir(&home).join(file).exists() {
            ui::info(format!("removing component '{}'", bold(component)));
        }
    }
    // Only what idyllup made: a home may be a directory with
    // other things in it, and those are not this program's to take away.
    let cleared = uninstall::clear_except(&home, &keep)?;
    for k in &cleared.kept {
        ui::warn(k);
    }
    // While it is still locked, where the system lets an open file go.
    lock.remove_file(&home);
    drop(lock);
    let _ = std::fs::remove_file(home.join(idyllup::LOCK));
    if cleared.left.is_empty() {
        std::fs::remove_dir(&home)
            .map_err(|e| format!("could not remove {}: {e}", home.display()))?;
        ui::info(format!("removing {}", home.display()));
        if linked {
            uninstall::remove_link(as_given)
                .map_err(|e| format!("could not remove the link {}: {e}", as_given.display()))?;
            ui::info(format!("removing {}, the link to it", as_given.display()));
        }
    } else if !cleared.running.is_empty() {
        // On Windows a running program -- this one, run from `bin` -- can
        // only be moved aside. It is left, named, and the home keeps its
        // mark, so that a second uninstall knows it for idyllup's: deleting
        // it later, from a program left waiting, would delete whatever had
        // been put at that path in the meantime.
        let names: Vec<String> = cleared
            .running
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        let others: Vec<&str> = cleared
            .left
            .iter()
            .map(String::as_str)
            .filter(|n| *n != uninstall::MARKER && *n != "bin")
            .collect();
        let then = if others.is_empty() {
            format!(", and then {}", home.display())
        } else {
            String::new()
        };
        ui::warn(format!(
            "{} is still running, so it is left: once it has exited, delete {}{then}",
            names.join(", "),
            if names.len() == 1 { "it" } else { "them" }
        ));
        if !others.is_empty() {
            ui::warn(format!(
                "{} also holds what idyllup did not put there, which is left: {}",
                home.display(),
                others.join(", ")
            ));
        }
    } else {
        ui::warn(format!(
            "left {}, as it still holds: {}",
            home.display(),
            cleared.left.join(", ")
        ));
    }
    println!();
    for lang in langs {
        println!("  {} uninstalled", bold(lang.name()));
    }
    println!();
    if opts.modify_path {
        println!("Open a new shell for the PATH change to take.");
    }
    Ok(())
}

/// Whether to hold the window open at the end, for what was printed to be
/// read: for a idyllup that has its console to itself (`clicked`), was
/// given no command (`no_args`) -- as a double-click gives none -- and has
/// someone at that console (`at_console`). Started by a script, or hidden,
/// nothing waits for a key no one will press.
fn should_pause(clicked: bool, no_args: bool, at_console: bool) -> bool {
    clicked && no_args && at_console
}

fn help() {
    print!("{}", help_text());
    println!(
        "Every download is checked against its release's SHA256SUMS; \
         IDYLLUP_REQUIRE_CHECKSUMS=1 refuses one from a release that lists none."
    );
    println!(
        "IDYLL_HOME overrides where everything goes (now: {}).",
        match home() {
            Ok(home) => home.display().to_string(),
            Err(e) => e,
        }
    );
}

/// What `idyllup help` says, but for the home at its end. The tools, and
/// what the bundle holds, are read from `idyllup::lang::TOOLS`.
fn help_text() -> String {
    let mut out = String::new();
    let mut say = |line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    say(&format!(
        "idyllup {} — installs and updates Idyll, its tools and its runtimes",
        env!("CARGO_PKG_VERSION")
    ));
    say("");
    say("USAGE");
    say("  idyllup <command> [tool] [options]");
    say("");
    say("COMMANDS");
    for line in [
        "  install      put the latest Idyll on this machine, or the version",
        "               or channel named: `install 0.1.0`, `install nightly`,",
        "               with the runtimes it needs where none installed will",
        "               do; `install idyll-fmt 0.5.0` any tool, at any",
        "               version, on its own",
        "  install bundle",
        "               every language and tool at once (see BUNDLE)",
        "  update       bring every tool installed, and idyllup itself, up",
        "               to date; `update idyll` just that one",
        "  default      the channel `update` follows, `stable`, `nightly` or",
        "               `edge`, or the toolchain on the PATH:",
        "               `default idyll <toolchain>`",
        "  list         every toolchain installed, and which is the default",
        "  remove       take a toolchain away: `remove idyll <toolchain>`",
        "  show         what is installed, and where",
        "  which        the path to the idyll binary, or `which glade`",
        "  uninstall    remove everything idyllup put in place and undo the",
        "               PATH entry; what idyll keeps (git, cache, learn) stays",
        "  vscode       put Idyll's VS Code extension in VS Code, and Idyll's",
        "               toolchain first, for the server it runs",
        "  tui          every tool in a window: install, update, set the default",
        "               and remove each with a key, the bundle, and the VS Code",
        "               extension",
    ] {
        say(line);
    }
    say("");
    say("TOOLS");
    for t in lang::TOOLS {
        let mut what = t.summary.to_string();
        if t.lang == Lang::Idyll {
            what.push_str("; the default when none is named");
        }
        if t.kind == Kind::Installer {
            what.push_str(". `install idyllup <version>` pins it");
        }
        if t.lang.not_yet().is_some() {
            what.push_str(" (not yet published)");
        }
        say(&format!("  {:<12} {what}", t.name));
        say(&format!("  {:<12} from {}", "", t.repo));
    }
    say("");
    say("BUNDLE");
    say(&format!(
        "  `install bundle` installs {}.",
        lang::bundle_names()
    ));
    for line in [
        "  Each tool comes from the release its language came from, so the two",
        "  are one build. A language's `requires` keeps it and its runtimes",
        "  agreed: an Idyll the runtimes installed will not do for brings ones",
        "  that will, beside them. `install bundle nightly` takes every",
        "  language's nightly; a version, `install bundle 0.1.0`, is Idyll's.",
        "  A tool no release publishes yet is passed over, and said to be.",
        "  The VS Code extension is not in it: `idyllup vscode` adds it.",
    ] {
        say(line);
    }
    say("");
    say("CHANNELS");
    for line in [
        "  stable       the newest release with a version",
        "  nightly      the build of master, published each night",
        "  edge         master, published each time it moves; it may be",
        "               wrong. `install edge` or `default edge` follow it,",
        "               and `install nightly` goes back",
    ] {
        say(line);
    }
    say("");
    say("OPTIONS");
    for line in [
        "  --version <TAG>      a particular release, not the newest",
        "  --from <DIR>         take the binaries from here, fetching nothing",
        "  --force              install again even if it is already here, or",
        "                       remove a runtime an installed Idyll needs",
        "  --no-modify-path     leave shell profiles and the registry alone",
    ] {
        say(line);
    }
    say("");
    say("`idyll` itself is the build system: `idyll build`, `idyll run`,");
    say("`idyll test`. This program only looks after which version of it");
    say("you have.");
    say("");
    say("NO_COLOR turns colour off, and CLICOLOR_FORCE on, as for `idyll`.");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(args: &[&str]) -> Result<Command, String> {
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse(&argv).map(|(c, _)| c)
    }

    fn install(lang: Lang, wanted: Option<&str>) -> Command {
        Command::Install {
            lang,
            wanted: wanted.map(str::to_string),
        }
    }

    #[test]
    fn a_bare_channel_or_version_is_idylls() {
        assert_eq!(cmd(&["install"]), Ok(install(Lang::Idyll, None)));
        assert_eq!(
            cmd(&["install", "nightly"]),
            Ok(install(Lang::Idyll, Some("nightly")))
        );
        assert_eq!(
            cmd(&["install", "0.2.0"]),
            Ok(install(Lang::Idyll, Some("0.2.0")))
        );
        assert_eq!(
            cmd(&["install", "edge"]),
            Ok(install(Lang::Idyll, Some("edge")))
        );
        assert_eq!(
            cmd(&["install", "idyll", "edge"]),
            Ok(install(Lang::Idyll, Some("edge")))
        );
        assert_eq!(
            cmd(&["install", "--version", "v0.2.0"]),
            Ok(install(Lang::Idyll, Some("v0.2.0")))
        );
        assert_eq!(
            cmd(&["default", "nightly"]),
            Ok(Command::Default {
                lang: Lang::Idyll,
                which: Some("nightly".into())
            })
        );
        assert_eq!(
            cmd(&["default"]),
            Ok(Command::Default {
                lang: Lang::Idyll,
                which: None
            })
        );
        assert_eq!(
            cmd(&["update"]),
            Ok(Command::Update {
                lang: None,
                wanted: None
            })
        );
        assert_eq!(
            cmd(&["update", "nightly"]),
            Ok(Command::Update {
                lang: None,
                wanted: Some("nightly".into())
            })
        );
        assert_eq!(cmd(&["which"]), Ok(Command::Which { lang: Lang::Idyll }));
    }

    #[test]
    fn a_language_comes_first_and_the_rest_follows_it() {
        assert_eq!(cmd(&["install", "idyll"]), Ok(install(Lang::Idyll, None)));
        assert_eq!(
            cmd(&["install", "idyll", "nightly"]),
            Ok(install(Lang::Idyll, Some("nightly")))
        );
        assert_eq!(
            cmd(&["install", "glade", "0.4.0"]),
            Ok(install(Lang::Glade, Some("0.4.0")))
        );
        assert_eq!(
            cmd(&["default", "idyll", "stable"]),
            Ok(Command::Default {
                lang: Lang::Idyll,
                which: Some("stable".into())
            })
        );
        assert_eq!(
            cmd(&["default", "silo", "nightly-2026-11-28-84c9bd8"]),
            Ok(Command::Default {
                lang: Lang::Silo,
                which: Some("nightly-2026-11-28-84c9bd8".into())
            })
        );
        assert_eq!(
            cmd(&["update", "idyll"]),
            Ok(Command::Update {
                lang: Some(Lang::Idyll),
                wanted: None
            })
        );
        assert_eq!(
            cmd(&["remove", "idyll", "stable-0.1.0-alpha-2026-11-30-0adc4ed"]),
            Ok(Command::Remove {
                lang: Lang::Idyll,
                name: "stable-0.1.0-alpha-2026-11-30-0adc4ed".into()
            })
        );
        assert_eq!(
            cmd(&["remove", "stable-0.4.0"]),
            Ok(Command::Remove {
                lang: Lang::Idyll,
                name: "stable-0.4.0".into()
            })
        );
        assert_eq!(
            cmd(&["which", "idyll"]),
            Ok(Command::Which { lang: Lang::Idyll })
        );
        assert_eq!(cmd(&["list"]), Ok(Command::List));
    }

    #[test]
    fn options_are_read_wherever_they_are() {
        let argv: Vec<String> = [
            "install",
            "--force",
            "idyll",
            "--no-modify-path",
            "--from",
            "x",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (c, o) = parse(&argv).unwrap();
        assert_eq!(c, install(Lang::Idyll, None));
        assert!(o.force && !o.modify_path);
        assert_eq!(o.from, Some(PathBuf::from("x")));
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        assert!(cmd(&["install", "idyll", "nightly", "extra"]).is_err());
        assert!(cmd(&["install", "nightly", "extra"]).is_err());
        assert!(
            cmd(&["remove", "idyll"])
                .unwrap_err()
                .contains("which idyll toolchain")
        );
        assert!(cmd(&["list", "idyll"]).is_err());
        assert!(cmd(&["install", "--bogus"]).is_err());
        assert!(
            cmd(&["frobnicate"])
                .unwrap_err()
                .contains("not a idyllup command")
        );
        assert_eq!(cmd(&[]), Ok(Command::Help));
        assert_eq!(cmd(&["--version"]), Ok(Command::Version));
    }

    #[test]
    fn vscode_names_a_language_or_is_idylls() {
        let vscode = |lang| Ok(Command::Vscode { lang });
        assert_eq!(cmd(&["vscode"]), vscode(Lang::Idyll));
        assert_eq!(cmd(&["vscode", "idyll"]), vscode(Lang::Idyll));
        // Nothing after the language, and no theme.
        assert!(cmd(&["vscode", "idyll", "nightly"]).is_err());
        assert!(cmd(&["vscode", "emacs"]).is_err());
        assert!(cmd(&["vscode", "--theme"]).is_err());
        // Nor a version of its own, or binaries from elsewhere, which it
        // would not use.
        for args in [
            &["vscode", "--version", "v0.2.0"][..],
            &["vscode", "idyll", "--from", "x"],
        ] {
            let e = cmd(args).unwrap_err();
            assert!(e.contains("not an option of `idyllup vscode`"), "{e}");
        }
    }

    #[test]
    fn every_tool_is_named_on_its_own_and_the_bundle_by_its_word() {
        assert_eq!(
            cmd(&["install", "idyll-fmt", "0.5.0"]),
            Ok(install(Lang::IdyllFmt, Some("0.5.0")))
        );
        assert_eq!(
            cmd(&["install", "idyll-fmt"]),
            Ok(install(Lang::IdyllFmt, None))
        );
        assert_eq!(
            cmd(&["install", "idyllup", "nightly"]),
            Ok(install(Lang::Idyllup, Some("nightly")))
        );
        assert_eq!(
            cmd(&["update", "idyllup"]),
            Ok(Command::Update {
                lang: Some(Lang::Idyllup),
                wanted: None
            })
        );
        assert_eq!(
            cmd(&["remove", "idyll-fmt", "stable-0.5.0"]),
            Ok(Command::Remove {
                lang: Lang::IdyllFmt,
                name: "stable-0.5.0".into()
            })
        );
        assert_eq!(
            cmd(&["default", "idyll-fmt", "nightly"]),
            Ok(Command::Default {
                lang: Lang::IdyllFmt,
                which: Some("nightly".into())
            })
        );
        assert_eq!(
            cmd(&["install", "bundle"]),
            Ok(Command::Bundle { wanted: None })
        );
        assert_eq!(
            cmd(&["install", "bundle", "nightly"]),
            Ok(Command::Bundle {
                wanted: Some("nightly".into())
            })
        );
        assert_eq!(
            cmd(&["install", "bundle", "--version", "v0.5.0"]),
            Ok(Command::Bundle {
                wanted: Some("v0.5.0".into())
            })
        );
        assert!(cmd(&["install", "bundle", "nightly", "extra"]).is_err());
        let e = cmd(&["install", "bundle", "--from", "x"]).unwrap_err();
        assert!(e.contains("not a bundle's"), "{e}");
        // A channel and a version both: neither is quietly dropped.
        let e = cmd(&["install", "bundle", "stable", "--version", "v0.5.0"]).unwrap_err();
        assert!(e.contains("give one of them"), "{e}");
    }

    #[test]
    fn the_bundle_is_only_installed_and_the_other_commands_say_so() {
        let e = cmd(&["update", "bundle"]).unwrap_err();
        assert!(e.contains("`idyllup update` updates every tool"), "{e}");
        for command in ["remove", "default", "which", "vscode"] {
            let e = cmd(&[command, "bundle"]).unwrap_err();
            assert!(e.contains("`idyllup install bundle`"), "{command}: {e}");
        }
    }

    #[test]
    fn help_lists_every_tool_where_it_comes_from_and_what_the_bundle_holds() {
        let said = help_text();
        for t in lang::TOOLS {
            assert!(said.contains(&format!("  {:<12} ", t.name)), "{}", t.name);
            assert!(said.contains(&format!("from {}", t.repo)), "{}", t.repo);
        }
        assert!(said.contains(&format!(
            "`install bundle` installs {}.",
            lang::bundle_names()
        )));
        assert!(said.contains("(not yet published)"), "{said}");
        assert!(said.contains("NO_COLOR"), "{said}");
    }

    #[test]
    fn a_tool_with_no_extension_is_refused_by_vscode_before_anything_is_done() {
        let home = idyllup::scratch_dir("idyllup-vscode-fmt").unwrap();
        for lang in [Lang::IdyllFmt, Lang::Glade, Lang::Idyllup] {
            let e = vscode(lang, &options(&home)).unwrap_err();
            assert!(e.contains("no VS Code extension"), "{e}");
        }
        assert!(!bin_dir(&home).exists());
    }

    #[test]
    fn uninstall_leaves_a_home_holding_what_idyllup_did_not_put_there() {
        let home = idyllup::scratch_dir("idyllup-uninstall").unwrap();
        let opts = options(&home);
        let make = || {
            std::fs::create_dir_all(bin_dir(&home)).unwrap();
            std::fs::write(bin_dir(&home).join(exe_name()), "idyll").unwrap();
            uninstall::mark(&home).unwrap();
        };
        make();
        std::fs::write(home.join("mine.txt"), "keep").unwrap();
        uninstall(&opts).unwrap();
        assert_eq!(
            std::fs::read_to_string(home.join("mine.txt")).unwrap(),
            "keep"
        );
        for gone in ["bin", idyllup::LOCK, uninstall::MARKER] {
            assert!(!home.join(gone).exists(), "{gone} was left");
        }

        // With nothing of anyone else's in it, the home goes too.
        std::fs::remove_file(home.join("mine.txt")).unwrap();
        make();
        uninstall(&opts).unwrap();
        assert!(!home.exists());
    }

    #[test]
    fn uninstall_takes_idyll_away_with_the_rest() {
        let home = idyllup::scratch_dir("idyllup-uninstall-idyll").unwrap();
        let bin = bin_dir(&home);
        let idyll = Lang::Idyll.exe();
        let kept = toolchains::toolchain_dir(&home, Lang::Idyll, "nightly-2026-12-03-e680379");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(bin.join(&idyll), "idyll").unwrap();
        std::fs::write(bin.join("idyll.glade"), "/x/glade\n").unwrap();
        std::fs::write(bin.join(up_name()), "idyllup").unwrap();
        std::fs::write(kept.join(&idyll), "idyll").unwrap();
        uninstall::mark(&home).unwrap();
        uninstall(&options(&home)).unwrap();
        assert!(!home.exists(), "the home was left");
    }

    #[test]
    fn uninstall_takes_a_formatter_away_with_the_rest() {
        let home = idyllup::scratch_dir("idyllup-uninstall-fmt").unwrap();
        let bin = bin_dir(&home);
        let fmt = Lang::IdyllFmt.exe();
        let kept = toolchains::toolchain_dir(&home, Lang::IdyllFmt, "stable-0.5.0");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(bin.join(&fmt), "idyll-fmt").unwrap();
        std::fs::write(bin.join(up_name()), "idyllup").unwrap();
        std::fs::write(kept.join(&fmt), "idyll-fmt").unwrap();
        uninstall::mark(&home).unwrap();
        uninstall(&options(&home)).unwrap();
        assert!(!home.exists(), "the home was left");
    }

    fn options(home: &Path) -> Options {
        Options {
            version: None,
            force: false,
            modify_path: false,
            home: home.to_path_buf(),
            from: None,
        }
    }

    #[test]
    fn uninstall_takes_nothing_from_a_directory_idyllup_did_not_make() {
        let home = idyllup::scratch_dir("idyllup-uninstall-other").unwrap();
        for (file, text) in [
            ("git/myrepo/README", "mine"),
            ("bin/myscript.sh", "mine"),
            ("lib/python/mod.py", "mine"),
            ("notes.txt", "mine"),
        ] {
            let path = home.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let err = uninstall(&options(&home)).unwrap_err();
        assert!(
            err.contains("does not look like a home idyllup made"),
            "{err}"
        );
        for file in [
            "git/myrepo/README",
            "bin/myscript.sh",
            "lib/python/mod.py",
            "notes.txt",
        ] {
            assert!(home.join(file).is_file(), "{file} was taken");
        }
        assert!(!home.join(idyllup::LOCK).exists());
    }

    #[cfg(unix)]
    #[test]
    fn uninstall_through_a_home_that_is_a_link_clears_it_and_takes_the_link() {
        let base = idyllup::scratch_dir("idyllup-uninstall-link").unwrap();
        let real = base.join("real");
        std::fs::create_dir_all(bin_dir(&real)).unwrap();
        std::fs::write(bin_dir(&real).join(exe_name()), "idyll").unwrap();
        uninstall::mark(&real).unwrap();
        let link = base.join("home");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        uninstall(&options(&link)).unwrap();
        assert!(
            std::fs::symlink_metadata(&link).is_err(),
            "the link was left"
        );
        assert!(!real.exists());
    }

    #[test]
    fn the_window_is_held_open_only_for_a_run_with_nothing_asked_of_it() {
        // Double-clicked: its own console, no arguments, and someone at it.
        assert!(should_pause(true, true, true));
        // A command was given, as a script gives one: no one is waiting.
        assert!(!should_pause(true, false, true));
        // No one at the console: started hidden.
        assert!(!should_pause(true, true, false));
        assert!(!should_pause(false, true, true));
    }

    #[test]
    fn what_is_said_at_the_end_follows_whether_bin_went_on_the_path() {
        let env = Path::new("/h/env");
        let bin = Path::new("/h/bin");
        // Put there just now, or there already: Windows' registry, or a
        // profile. Not asked to, or it could not be.
        assert!(OnPath::Added.is_on());
        assert!(OnPath::Already.is_on());
        assert!(!OnPath::Not.is_on());
        let said = closing_hint(true, true, "idyll", env, bin);
        assert!(said.contains("Open a new terminal"), "{said}");
        let said = closing_hint(true, false, "idyll", env, bin);
        assert!(said.contains(". '/h/env'"), "{said}");
        for windows in [true, false] {
            let said = closing_hint(false, windows, "idyll", env, bin);
            assert!(said.contains("Add this to your PATH"), "{said}");
            assert!(!said.contains("env"), "{said}");
        }
        // A home's path is one word to the shell, whatever is in it.
        let odd = Path::new("/h/it's $(x)/env");
        let said = closing_hint(true, false, "idyll", odd, bin);
        assert!(said.ends_with(r"'/h/it'\''s $(x)/env'"), "{said}");
    }

    #[test]
    fn an_install_that_changes_nothing_still_puts_bin_on_the_path() {
        let home = idyllup::scratch_dir("idyllup-unchanged-path").unwrap();
        let bin = bin_dir(&home);
        let on = |opts: &Options, updating: bool, answer: Result<OnPath, String>| {
            let mut asked = Vec::new();
            let mut said = Vec::new();
            let hint = unchanged_path(
                Lang::Idyll,
                updating,
                opts,
                &mut |dir: &Path| {
                    asked.push(dir.to_path_buf());
                    answer.clone()
                },
                &mut |n| said.push(n),
            );
            (hint, asked, said)
        };
        let opts = Options {
            modify_path: true,
            ..options(&home)
        };

        // Not on the PATH: put there, and how to start said.
        let (hint, asked, said) = on(&opts, false, Ok(OnPath::Added));
        assert_eq!(asked, std::slice::from_ref(&bin));
        let hint = hint.expect("no closing hint");
        assert_eq!(
            hint,
            closing_hint(
                true,
                cfg!(windows),
                "idyll",
                &idyllup::env_file(&home),
                &bin
            )
        );
        assert!(format!("{said:?}").contains("to your PATH"), "{said:?}");

        // There already: nothing more said.
        let (hint, asked, _) = on(&opts, false, Ok(OnPath::Already));
        assert_eq!(asked, std::slice::from_ref(&bin));
        assert_eq!(hint, None);

        // An update, or `--no-modify-path`, leaves the PATH alone.
        let (hint, asked, _) = on(&opts, true, Ok(OnPath::Added));
        assert!(asked.is_empty(), "an update changed the PATH");
        assert_eq!(hint, None);
        let (hint, asked, _) = on(&options(&home), false, Ok(OnPath::Added));
        assert!(asked.is_empty());
        assert_eq!(hint, None);

        // Where it cannot be put there, that is said.
        let (hint, _, said) = on(&opts, false, Err("no".into()));
        assert_eq!(hint, None);
        assert!(
            format!("{said:?}").contains("could not update PATH"),
            "{said:?}"
        );
    }

    #[test]
    fn an_update_leaves_the_path_alone_unless_it_is_the_first_install() {
        let home = idyllup::scratch_dir("idyllup-changed-path").unwrap();
        let opts = Options {
            modify_path: true,
            ..options(&home)
        };
        let on = |updating: bool, new_here: bool| {
            let mut asked = 0;
            let on_path = changed_path(
                updating,
                new_here,
                &opts,
                &mut |_: &Path| {
                    asked += 1;
                    Ok(OnPath::Added)
                },
                &mut |_| {},
            );
            (on_path, asked)
        };
        // An install, first or not, puts `bin` on the PATH.
        assert_eq!(on(false, true), (Some(true), 1));
        assert_eq!(on(false, false), (Some(true), 1));
        // An update of what was in bin already leaves it alone.
        assert_eq!(on(true, false), (None, 0));
        // `idyllup update` in an empty home installs: that does.
        assert_eq!(on(true, true), (Some(true), 1));
    }

    #[test]
    fn an_update_that_only_put_the_default_in_bin_is_said_to_be_that() {
        let b = Build {
            lang: Lang::Idyll,
            name: "stable-0.1.0-alpha-2026-11-30-1234abc".to_string(),
            record: Some(idyllup::Record {
                provenance: Provenance::Release("v0.1.0-alpha".into()),
                name: Some("stable 0.1.0-alpha 2026-11-30 1234abc".into()),
            }),
            dir: None,
            default: true,
        };
        let said = repaired_line(Lang::Idyll, &b);
        assert!(
            said.ends_with(
                "stable 0.1.0-alpha 2026-11-30 1234abc put in bin, which held another build"
            ),
            "{said}"
        );
        assert!(!said.contains("updated"), "{said}");
    }

    fn stable_build() -> Build {
        Build {
            lang: Lang::Idyll,
            name: "stable-0.1.0-alpha-2026-11-30-1234abc".to_string(),
            record: Some(idyllup::Record {
                provenance: Provenance::Release("v0.1.0-alpha".into()),
                name: Some("stable 0.1.0-alpha 2026-11-30 1234abc".into()),
            }),
            dir: None,
            default: true,
        }
    }

    /// `after_install` of `out`, answering what it printed, how often it
    /// changed the PATH, and how often it put itself in `bin`.
    fn after(out: &Outcome, updating: bool) -> (Vec<String>, usize, usize) {
        let home = idyllup::scratch_dir("idyllup-after-install").unwrap();
        let opts = Options {
            modify_path: true,
            ..options(&home)
        };
        let was = Before {
            version: Some("idyll 0.1.0-alpha-nightly (2026-12-01 5678def)".into()),
            first: false,
            new_here: false,
            hint: true,
        };
        let (mut added, mut placed) = (0, 0);
        let mut add = |_: &Path| {
            added += 1;
            Ok(OnPath::Already)
        };
        let mut place_self = |_: &Path| {
            placed += 1;
            Ok(())
        };
        let mut say = |_: Note| {};
        let mut fx = Effects {
            add: &mut add,
            place_self: &mut place_self,
            say: &mut say,
        };
        let lines = after_install(Lang::Idyll, out, &was, updating, &opts, &mut fx).unwrap();
        (lines, added, placed)
    }

    fn outcome(changed: bool, repaired: bool) -> Outcome {
        Outcome {
            build: stable_build(),
            changed,
            idyllup: false,
            also: Vec::new(),
            removed: Vec::new(),
            notes: Vec::new(),
            repaired,
        }
    }

    #[test]
    fn an_update_that_only_put_the_default_in_bin_says_so_and_does_nothing_more() {
        let (lines, added, placed) = after(&outcome(true, true), true);
        let said = lines.join("\n");
        assert!(
            said.contains(
                "stable 0.1.0-alpha 2026-11-30 1234abc put in bin, which held another build"
            ),
            "{said}"
        );
        assert!(!said.contains("updated"), "{said}");
        assert_eq!(added, 0, "an update changed the PATH");
        assert_eq!(placed, 0, "idyllup put itself in bin");

        // An install that is only that puts `bin` on the PATH, as an
        // unchanged one does, and still puts nothing else in place.
        let (_, added, placed) = after(&outcome(true, true), false);
        assert_eq!((added, placed), (1, 0));
    }

    #[test]
    fn an_update_that_put_a_build_in_place_puts_idyllup_there_too() {
        let (lines, added, placed) = after(&outcome(true, false), true);
        assert_eq!(placed, 1);
        assert_eq!(added, 0, "an update of what was in bin changed the PATH");
        assert!(!lines.join("\n").contains("put in bin"));
    }
}
