//! The TUI's model, against releases faked from directories: what each key
//! asks for, what a change does to a home, and what is drawn.

use super::*;
use crate::toolchains::tests::{Fake, TARGET};
use crate::{Scratch, scratch_dir};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

const NIGHTLY: &str = "nightly 2026-11-28 84c9bd8";
const NO_FINISH: Finish = Finish {
    place_self: false,
    modify_path: false,
    editors: Editors::Nowhere,
    cancel: None,
};

fn fake() -> Fake {
    let fake = Fake::new();
    fake.idyll("v0.5.0", "v0.5.0", None);
    fake.idyll("nightly", NIGHTLY, None);
    fake
}

fn press(app: &mut App, code: KeyCode) -> Option<Op> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        assert_eq!(press(app, KeyCode::Char(c)), None);
    }
}

fn run(home: &Path, fake: &Fake, op: Op) -> (Result<String, String>, Vec<Note>) {
    let mut notes = Vec::new();
    let done = perform(home, TARGET, fake, &op, NO_FINISH, &mut |n| notes.push(n));
    (done, notes)
}

/// A home with idyll's stable and nightly installed, stable the default.
fn home_with_two(fake: &Fake) -> Scratch {
    let home = scratch_dir("idyllup-tui-home").unwrap();
    for wanted in ["nightly", "stable"] {
        let op = Op::Install {
            lang: Lang::Idyll,
            wanted: Some(wanted.to_string()),
        };
        run(&home, fake, op).0.unwrap();
    }
    home
}

fn screen(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    text
}

fn names(home: &Path) -> Vec<String> {
    toolchains::installed(home, Lang::Idyll)
        .into_iter()
        .map(|b| b.name)
        .collect()
}

#[test]
fn an_install_says_how_its_download_goes_and_what_it_did() {
    let fake = fake();
    let home = scratch_dir("idyllup-tui-install").unwrap();
    let op = Op::Install {
        lang: Lang::Idyll,
        wanted: Some("stable".to_string()),
    };
    let (done, notes) = run(&home, &fake, op);
    // The first install ends, as the command line's does, with how to start
    // using it: here, with the PATH left alone, by putting `bin` on it.
    let bin = crate::bin_dir(&home);
    assert_eq!(
        done.unwrap(),
        format!(
            "idyll installed - 0.5.0\nAdd this to your PATH: {}",
            bin.display()
        )
    );
    assert!(
        notes.contains(&Note::Download(
            "idyll".to_string(),
            Download::Started(Some(100))
        )),
        "{notes:?}"
    );
    assert!(
        notes.contains(&Note::Download(
            "idyll".to_string(),
            Download::Finished(100)
        )),
        "{notes:?}"
    );
    assert_eq!(names(&home), ["stable-0.5.0"]);
}

#[test]
fn the_default_is_changed_and_a_toolchain_removed_as_the_command_line_would() {
    let fake = fake();
    let home = home_with_two(&fake);
    let nightly = "nightly-2026-11-28-84c9bd8";
    assert_eq!(names(&home), [nightly, "stable-0.5.0"]);

    let op = Op::Default {
        lang: Lang::Idyll,
        name: nightly.to_string(),
    };
    assert_eq!(
        run(&home, &fake, op).0.unwrap(),
        format!("{nightly} is the default idyll now")
    );
    let default = toolchains::default_build(&home, Lang::Idyll).unwrap();
    assert_eq!(default.name, nightly);

    let op = Op::Remove {
        lang: Lang::Idyll,
        name: "stable-0.5.0".to_string(),
    };
    assert_eq!(
        run(&home, &fake, op).0.unwrap(),
        "removed idyll stable-0.5.0"
    );
    assert_eq!(names(&home), [nightly]);

    // The last goes, and out of bin with it, as on the command line.
    let op = Op::Remove {
        lang: Lang::Idyll,
        name: nightly.to_string(),
    };
    run(&home, &fake, op).0.unwrap();
    assert!(names(&home).is_empty());
    assert!(!crate::bin_dir(&home).join(Lang::Idyll.exe()).exists());
}

#[test]
fn a_change_waits_its_turn_behind_another_idyllup() {
    let fake = fake();
    let home = home_with_two(&fake);
    let held = crate::lock(&home, false).unwrap();
    let op = Op::Remove {
        lang: Lang::Idyll,
        name: "nightly-2026-11-28-84c9bd8".to_string(),
    };
    let e = run(&home, &fake, op.clone()).0.unwrap_err();
    assert!(e.contains("another idyllup"), "{e}");
    assert_eq!(names(&home).len(), 2);
    drop(held);
    run(&home, &fake, op).0.unwrap();
    assert_eq!(names(&home), ["stable-0.5.0"]);
}

#[test]
fn a_failed_install_into_a_new_home_leaves_no_home_behind() {
    let fake = Fake::new();
    let parent = scratch_dir("idyllup-tui-new").unwrap();
    let home = parent.join("home");
    let op = Op::Install {
        lang: Lang::Idyll,
        wanted: Some("stable".to_string()),
    };
    assert!(run(&home, &fake, op).0.is_err());
    assert!(!home.exists());
}

#[test]
fn removing_asks_first() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    // The first line selected is the first toolchain: the nightly.
    assert!(matches!(&app.rows[app.at], Row::Build(b, _) if b.name.starts_with("nightly")));

    assert_eq!(press(&mut app, KeyCode::Char('x')), None);
    assert!(matches!(app.mode, Mode::Confirm(_)));
    assert_eq!(press(&mut app, KeyCode::Char('n')), None);
    assert_eq!(app.mode, Mode::Browse);

    press(&mut app, KeyCode::Char('x'));
    let op = press(&mut app, KeyCode::Char('y'));
    assert_eq!(
        op,
        Some(Op::Remove {
            lang: Lang::Idyll,
            name: "nightly-2026-11-28-84c9bd8".to_string()
        })
    );
}

#[test]
fn only_one_change_runs_at_a_time_and_quitting_waits_for_it() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    let op = press(&mut app, KeyCode::Char('u')).unwrap();
    assert_eq!(op, Op::Update { lang: Lang::Idyll });

    // Another change is refused while it runs.
    assert_eq!(press(&mut app, KeyCode::Char('u')), None);
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(press(&mut app, KeyCode::Char('y')), None);
    assert!(
        app.log
            .iter()
            .any(|(_, s)| s.contains("one change at a time"))
    );

    press(&mut app, KeyCode::Char('q'));
    assert!(!app.done());
    app.finished(Ok("idyll unchanged - 0.5.0".to_string()));
    assert!(app.done());
}

#[test]
fn install_offers_the_channels_or_a_version_typed_in() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    let install = |wanted: &str| {
        Some(Op::Install {
            lang: Lang::Idyll,
            wanted: Some(wanted.to_string()),
        })
    };

    press(&mut app, KeyCode::Char('i'));
    assert_eq!(press(&mut app, KeyCode::Enter), install("stable"));
    app.finished(Ok(String::new()));

    press(&mut app, KeyCode::Char('i'));
    press(&mut app, KeyCode::Down);
    assert_eq!(press(&mut app, KeyCode::Enter), install("nightly"));
    app.finished(Ok(String::new()));

    press(&mut app, KeyCode::Char('i'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_eq!(press(&mut app, KeyCode::Enter), install("edge"));
    app.finished(Ok(String::new()));

    // Typing goes to the version, and what a tag cannot hold is not taken.
    press(&mut app, KeyCode::Char('i'));
    typed(&mut app, "0.4/.0 ");
    assert_eq!(press(&mut app, KeyCode::Enter), install("0.4.0"));
    app.finished(Ok(String::new()));

    // Nothing typed is not an install; Esc goes back.
    press(&mut app, KeyCode::Char('i'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    assert_eq!(press(&mut app, KeyCode::Esc), None);
    assert_eq!(app.mode, Mode::Browse);
}

#[test]
fn a_language_not_built_here_is_not_offered() {
    let home = scratch_dir("idyllup-tui-unsupported").unwrap();
    let mut app = App::new(&home, Some("aarch64-pc-windows-msvc"));
    let idyll = app
        .rows
        .iter()
        .position(|r| matches!(r, Row::Nothing(Lang::Idyll)))
        .unwrap();
    app.at = idyll;
    assert_eq!(press(&mut app, KeyCode::Char('i')), None);
    assert_eq!(app.mode, Mode::Browse);
    assert!(screen(&app).contains("not built for this machine"));
}

#[test]
fn the_window_shows_each_toolchain_and_marks_the_default() {
    let fake = fake();
    let home = home_with_two(&fake);
    let app = App::new(&home, Some(TARGET));
    let text = screen(&app);
    assert!(text.contains("idyll  the language"), "{text}");
    assert!(text.contains("follows stable"), "{text}");
    assert!(text.contains("✔✔ stable-0.5.0"), "{text}");
    assert!(text.contains(" ✔  nightly-2026-11-28-84c9bd8"), "{text}");
    assert!(text.contains(NIGHTLY), "{text}");
    // A runtime no release publishes yet, with nothing of it installed.
    assert!(text.contains("glade  a runtime"), "{text}");
}

#[test]
fn a_download_is_drawn_as_it_goes_and_logged_when_done() {
    let home = scratch_dir("idyllup-tui-download").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    app.running = Some(Op::Update { lang: Lang::Idyll });
    app.note(Note::Download(
        "idyll".to_string(),
        Download::Started(Some(4 * 1024 * 1024)),
    ));
    app.note(Note::Download(
        "idyll".to_string(),
        Download::Got(1024 * 1024),
    ));
    assert_eq!(app.download, Some((1024 * 1024, Some(4 * 1024 * 1024))));
    let text = screen(&app);
    assert!(text.contains("1.0 MiB / 4.0 MiB"), "{text}");
    assert!(text.contains("updating idyll..."), "{text}");

    app.note(Note::Download(
        "idyll".to_string(),
        Download::Finished(4 * 1024 * 1024),
    ));
    assert_eq!(app.download, None);
    assert!(
        app.log.iter().any(|(_, s)| s == "downloaded 4.0 MiB"),
        "{:?}",
        app.log
    );
}

#[test]
fn what_is_said_is_drawn_without_escapes() {
    let home = scratch_dir("idyllup-tui-plain").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    app.note(Note::Info(
        "latest release is \x1b[1mv0.5.0\x1b[0m\r\x07".to_string(),
    ));
    assert_eq!(app.log.last().unwrap().1, "latest release is v0.5.0");
}

#[test]
fn a_selected_toolchain_stays_selected_when_the_list_is_read_again() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    press(&mut app, KeyCode::Down);
    assert!(matches!(&app.rows[app.at], Row::Build(b, _) if b.name == "stable-0.5.0"));
    // Another toolchain installed above it moves it down a line.
    fake.idyll("v0.4.0", "v0.4.0", None);
    let op = Op::Install {
        lang: Lang::Idyll,
        wanted: Some("0.4.0".to_string()),
    };
    run(&home, &fake, op).0.unwrap();
    app.refresh();
    assert!(matches!(&app.rows[app.at], Row::Build(b, _) if b.name == "stable-0.5.0"));
    // A toolchain removed leaves the selection on its language.
    app.at = app
        .rows
        .iter()
        .position(|r| matches!(r, Row::Build(b, _) if b.name.starts_with("nightly")))
        .unwrap();
    assert!(matches!(&app.rows[app.at], Row::Build(b, _) if b.name.starts_with("nightly")));
    let op = Op::Remove {
        lang: Lang::Idyll,
        name: "nightly-2026-11-28-84c9bd8".to_string(),
    };
    run(&home, &fake, op).0.unwrap();
    app.refresh();
    assert!(matches!(&app.rows[app.at], Row::Build(b, _) if b.lang == Lang::Idyll));
}

#[test]
fn a_key_let_go_of_or_held_with_ctrl_does_nothing() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    let at = app.at;
    // Windows tells of each key twice: pressed, and let go of.
    let mut up = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
    up.kind = KeyEventKind::Release;
    assert_eq!(app.key(up), None);
    assert_eq!(app.at, at);
    let mut x = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
    x.kind = KeyEventKind::Release;
    app.key(x);
    assert_eq!(app.mode, Mode::Browse);
    // Ctrl-D is not `d`, nor Alt-I `i`.
    press(&mut app, KeyCode::Down);
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(app.key(ctrl_d), None);
    assert!(app.running.is_none());
    let alt_i = KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT);
    app.key(alt_i);
    assert_eq!(app.mode, Mode::Browse);
    // Nor, typing a version, Ctrl-A an `a`; and `+` is a tag's.
    press(&mut app, KeyCode::Char('i'));
    app.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    typed(&mut app, "1.0.0+b1");
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Op::Install {
            lang: Lang::Idyll,
            wanted: Some("1.0.0+b1".to_string())
        })
    );
}

#[test]
fn ctrl_c_twice_stops_a_change_that_will_not_finish() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Char('u')).unwrap();
    app.key(ctrl_c);
    assert!(!app.done() && !app.stopped());
    assert!(
        app.log
            .iter()
            .any(|(_, s)| s.contains("Ctrl-C again stops it now"))
    );
    app.key(ctrl_c);
    assert!(app.done() && app.stopped());

    // With nothing running, once is enough, and nothing is stopped.
    let mut app = App::new(&home, Some(TARGET));
    app.key(ctrl_c);
    assert!(app.done() && !app.stopped());
}

#[test]
fn a_language_selected_stays_selected_when_its_channel_changes() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    // Below the bundle's line.
    assert_eq!(app.rows[0], Row::Bundle);
    app.at = 1;
    assert!(matches!(
        app.rows[1],
        Row::Lang {
            follows: "stable",
            ..
        }
    ));
    crate::toolchains::set_channel(&home, Lang::Idyll, crate::Channel::Nightly).unwrap();
    app.refresh();
    assert_eq!(app.at, 1);
    assert!(matches!(
        app.rows[1],
        Row::Lang {
            follows: "nightly",
            ..
        }
    ));
}

#[test]
fn what_a_change_said_last_is_not_said_twice() {
    let home = scratch_dir("idyllup-tui-twice").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    app.running = Some(Op::Remove {
        lang: Lang::Idyll,
        name: "x".to_string(),
    });
    app.note(Note::Info("removed idyll x".to_string()));
    app.finished(Ok("removed idyll x".to_string()));
    let said: Vec<_> = app
        .log
        .iter()
        .filter(|(_, s)| s == "removed idyll x")
        .collect();
    assert_eq!(said, [&(Level::Done, "removed idyll x".to_string())]);
}

#[test]
fn a_change_that_was_drawn_is_what_a_key_acts_on() {
    // What a change ending says is handed over before the window is drawn,
    // and keys are read only after: `drain` runs whatever is waiting, and
    // says when the change is over.
    let home = scratch_dir("idyllup-tui-drain").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    app.running = Some(Op::Update { lang: Lang::Idyll });
    let (tx, rx) = mpsc::channel();
    tx.send(Msg::Note(Note::Info("one".to_string()))).unwrap();
    assert!(!drain(&mut app, &rx, Wait::No));
    tx.send(Msg::Done(Ok("done".to_string()))).unwrap();
    assert!(drain(&mut app, &rx, Wait::No));
    assert!(app.running.is_none());
    // A thread that ends without saying is over too.
    app.running = Some(Op::Update { lang: Lang::Idyll });
    let (tx, rx) = mpsc::channel::<Msg>();
    drop(tx);
    assert!(drain(&mut app, &rx, Wait::Forever));
    assert!(
        app.log
            .last()
            .unwrap()
            .1
            .contains("stopped before it was done")
    );
}

#[test]
fn what_is_typed_with_altgr_is_typed() {
    // Windows tells of AltGr as Ctrl and Alt at once, and some keyboards
    // need it for a digit or a `.`.
    let home = scratch_dir("idyllup-tui-altgr").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    press(&mut app, KeyCode::Char('i'));
    let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
    for c in "0.4.0".chars() {
        app.key(KeyEvent::new(KeyCode::Char(c), altgr));
    }
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Op::Install {
            lang: Lang::Idyll,
            wanted: Some("0.4.0".to_string())
        })
    );
    // Nor is Alt-C, or AltGr-C, Ctrl-C.
    for m in [KeyModifiers::ALT, altgr] {
        let mut app = App::new(&home, Some(TARGET));
        app.key(KeyEvent::new(KeyCode::Char('c'), m));
        assert!(!app.done());
    }
    // AltGr never types an ASCII letter, nor Enter: Ctrl-Alt-U is a chord,
    // not `u`, and starts no update; Ctrl-Alt-Q does not quit.
    let mut app = App::new(&home, Some(TARGET));
    for code in [
        KeyCode::Char('u'),
        KeyCode::Char('U'),
        KeyCode::Char('q'),
        KeyCode::Enter,
    ] {
        assert_eq!(app.key(KeyEvent::new(code, altgr)), None);
    }
    assert!(app.running.is_none() && !app.done());
    press(&mut app, KeyCode::Char('i'));
    app.key(KeyEvent::new(KeyCode::Enter, altgr));
    assert!(app.running.is_none());
}

#[test]
fn a_change_that_finishes_as_it_is_stopped_was_not_stopped() {
    let home = scratch_dir("idyllup-tui-late-stop").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    press(&mut app, KeyCode::Char('u')).unwrap();
    app.key(ctrl_c);
    app.key(ctrl_c);
    assert!(app.stopped());
    app.finished(Ok("idyll updated - 0.5.0".to_string()));
    assert!(!app.stopped() && app.done());
    // Failing, it was stopped part way.
    let mut app = App::new(&home, Some(TARGET));
    press(&mut app, KeyCode::Char('u')).unwrap();
    app.key(ctrl_c);
    app.key(ctrl_c);
    app.finished(Err("the download was stopped".to_string()));
    assert!(app.stopped());
}

#[test]
fn what_the_window_said_of_its_keys_is_not_said_after_it() {
    let home = scratch_dir("idyllup-tui-after").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    press(&mut app, KeyCode::Char('u')).unwrap();
    press(&mut app, KeyCode::Char('u'));
    press(&mut app, KeyCode::Char('q'));
    app.note(Note::Warn("could not update PATH: denied".to_string()));
    app.finished(Ok("idyll updated - 0.5.0".to_string()));
    let after: Vec<&str> = app.after().map(|(_, s)| s.as_str()).collect();
    assert_eq!(
        after,
        [
            "updating idyll...",
            "could not update PATH: denied",
            "idyll updated - 0.5.0"
        ]
    );
}

#[test]
fn a_wait_for_a_change_ends_when_its_time_is_up() {
    let home = scratch_dir("idyllup-tui-wait").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    app.running = Some(Op::Update { lang: Lang::Idyll });
    let (_tx, rx) = mpsc::channel::<Msg>();
    let started = std::time::Instant::now();
    assert!(!drain(&mut app, &rx, Wait::For(Duration::from_millis(200))));
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(200) && took < Duration::from_secs(5),
        "{took:?}"
    );
    assert!(app.running.is_some());
}

#[test]
fn e_offers_the_extension_as_idyllup_vscode_does() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    assert_eq!(press(&mut app, KeyCode::Char('e')), None);
    assert_eq!(
        app.mode,
        Mode::Vscode {
            lang: Lang::Idyll,
            choice: 0
        }
    );
    let text = screen(&app);
    assert!(text.contains("VS Code for idyll"), "{text}");
    assert!(text.contains("the extension"), "{text}");
    assert!(text.contains("Enter install  Esc back"), "{text}");
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Op::Vscode { lang: Lang::Idyll })
    );
    assert_eq!(
        app.running.as_ref().unwrap().doing(),
        "installing the VS Code extension for idyll"
    );
    app.finished(Ok(String::new()));

    // Esc goes back.
    press(&mut app, KeyCode::Char('e'));
    press(&mut app, KeyCode::Down);
    assert_eq!(press(&mut app, KeyCode::Esc), None);
    assert_eq!(app.mode, Mode::Browse);
}

#[test]
fn each_language_says_whether_its_server_and_extension_are_there() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    // Last of each language's lines: Idyll's is the one language.
    let editor_rows: Vec<&Row> = app
        .rows
        .iter()
        .filter(|r| matches!(r, Row::Editor { .. }))
        .collect();
    assert_eq!(
        editor_rows,
        [&Row::Editor {
            lang: Lang::Idyll,
            server: true
        }]
    );
    let text = screen(&app);
    assert!(
        text.contains("language server: idyll lsp   VS Code: asking..."),
        "{text}"
    );

    app.listed(Extensions::NoEditor);
    assert!(screen(&app).contains("no VS Code command found: e downloads the extension"));

    app.listed(Extensions::Listed {
        editor: "VS Code",
        list: Some(vec![(
            "chrismcdearman.idyll".to_string(),
            "0.5.0".to_string(),
        )]),
    });
    let text = screen(&app);
    assert!(
        text.contains("language server: idyll lsp   VS Code: extension 0.5.0"),
        "{text}"
    );

    app.listed(Extensions::Listed {
        editor: "VS Code",
        list: Some(Vec::new()),
    });
    assert!(screen(&app).contains("VS Code: no extension: press e"));

    app.listed(Extensions::Listed {
        editor: "Cursor",
        list: None,
    });
    assert!(screen(&app).contains("Cursor: would not list its extensions"));
}

#[test]
fn the_keys_say_e_installs_the_extension() {
    let home = scratch_dir("idyllup-tui-keys").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    assert!(screen(&app).contains("e VS Code"));
    press(&mut app, KeyCode::Char('?'));
    let text = screen(&app);
    assert!(
        text.contains("install this language's VS Code extension, and its language server"),
        "{text}"
    );
}

#[test]
fn the_editor_is_asked_again_once_the_extensions_have_changed() {
    let home = scratch_dir("idyllup-tui-relist").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    app.running = Some(Op::Update { lang: Lang::Idyll });
    app.finished(Ok(String::new()));
    assert!(!app.take_relist());
    app.running = Some(Op::Vscode { lang: Lang::Idyll });
    app.finished(Err("no editor".to_string()));
    assert!(app.take_relist());
    assert!(!app.take_relist());
}

#[test]
fn e_on_a_language_not_built_here_and_not_installed_is_refused() {
    let home = scratch_dir("idyllup-tui-vscode-unsupported").unwrap();
    let mut app = App::new(&home, Some("aarch64-pc-windows-msvc"));
    app.at = app
        .rows
        .iter()
        .position(|r| {
            matches!(
                r,
                Row::Editor {
                    lang: Lang::Idyll,
                    ..
                }
            )
        })
        .unwrap();
    assert_eq!(press(&mut app, KeyCode::Char('e')), None);
    assert_eq!(app.mode, Mode::Browse);
    assert_eq!(app.log.last().unwrap().0, Level::Error);
}

#[test]
fn an_editors_line_stays_selected_when_what_it_says_changes() {
    let fake = fake();
    let home = home_with_two(&fake);
    let mut app = App::new(&home, Some(TARGET));
    let at = app
        .rows
        .iter()
        .position(|r| {
            matches!(
                r,
                Row::Editor {
                    lang: Lang::Idyll,
                    ..
                }
            )
        })
        .unwrap();
    app.at = at;
    // Idyll installed: its server is there now, and its toolchain's line
    // takes the place of `nothing installed`.
    let fake_idyll = Fake::new();
    fake_idyll.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-12-03 e680379",
        None,
    );
    let op = Op::Install {
        lang: Lang::Idyll,
        wanted: None,
    };
    run(&home, &fake_idyll, op).0.unwrap();
    app.refresh();
    assert_eq!(
        app.rows[app.at],
        Row::Editor {
            lang: Lang::Idyll,
            server: true
        }
    );
}

/// What an install does beyond the toolchain, with the PATH a test's own
/// ([`crate::path::fake`]).
const ON_PATH: Finish = Finish {
    place_self: false,
    modify_path: true,
    editors: Editors::Nowhere,
    cancel: None,
};

fn run_on_path(home: &Path, fake: &Fake, op: Op) -> Result<String, String> {
    perform(home, TARGET, fake, &op, ON_PATH, &mut |_| {})
}

fn install_idyll(wanted: Option<&str>) -> Op {
    Op::Install {
        lang: Lang::Idyll,
        wanted: wanted.map(str::to_string),
    }
}

#[test]
fn idyll_installed_alone_is_put_in_bin_and_bin_on_the_path() {
    // An Idyll that asks for no runtime, in a home that has never had
    // anything: Idyll is all there is.
    let fake = Fake::new();
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        None,
    );
    let user = scratch_dir("idyllup-tui-idyll-user").unwrap();
    let home = user.join(".idyll");
    let bin = crate::bin_dir(&home);
    crate::path::fake::set_up("", &user, Some("/bin/sh"));

    let done = run_on_path(&home, &fake, install_idyll(None)).unwrap();
    assert!(bin.join(crate::lang::exe("idyll")).is_file());
    for rt in Lang::runtimes() {
        assert!(!bin.join(rt.exe()).exists(), "{} was installed", rt.name());
    }
    assert!(crate::path::fake::finds(&bin), "bin is not on the PATH");
    let hint = crate::closing_hint(true, cfg!(windows), "idyll", &crate::env_file(&home), &bin);
    assert_eq!(
        done,
        format!("idyll installed - stable 0.1.0-alpha 2026-11-30 1234abc\n{hint}")
    );

    // A PATH that lost it since gets it back from an install that finds
    // everything else in place, and says how to start using it again.
    let elsewhere = scratch_dir("idyllup-tui-idyll-user2").unwrap();
    crate::path::fake::set_up("", &elsewhere, Some("/bin/sh"));
    assert!(!crate::path::fake::finds(&bin));
    let done = run_on_path(&home, &fake, install_idyll(None)).unwrap();
    assert!(crate::path::fake::finds(&bin), "bin was not put back");
    assert_eq!(
        done,
        format!("idyll unchanged - stable 0.1.0-alpha 2026-11-30 1234abc\n{hint}")
    );
    // With it there, nothing more is said.
    let done = run_on_path(&home, &fake, install_idyll(None)).unwrap();
    assert_eq!(
        done,
        "idyll unchanged - stable 0.1.0-alpha 2026-11-30 1234abc"
    );
}

#[test]
fn e_needs_this_machine_known_only_where_it_installs_a_toolchain() {
    let fake = fake();
    let home = home_with_two(&fake);
    let unknown = || Err("this machine is not one idyllup knows".to_string());
    let vscode = |lang| Op::Vscode { lang };
    // Idyll is in bin: only its extension is installed, for any machine.
    assert_eq!(
        target_for(&vscode(Lang::Idyll), &home, unknown()),
        Ok("unknown")
    );
    // In a home with no Idyll, its toolchain must be built for this one.
    let empty = scratch_dir("idyllup-tui-e-empty").unwrap();
    assert!(target_for(&vscode(Lang::Idyll), &empty, unknown()).is_err());
    assert!(target_for(&Op::Update { lang: Lang::Idyll }, &home, unknown()).is_err());
    let remove = Op::Remove {
        lang: Lang::Idyll,
        name: "x".to_string(),
    };
    assert_eq!(target_for(&remove, &home, unknown()), Ok("unknown"));
    assert_eq!(
        target_for(&vscode(Lang::Idyll), &home, Ok(TARGET)),
        Ok(TARGET)
    );
}

#[test]
fn idyll_that_brings_its_runtime_puts_both_in_bin_and_bin_on_the_path() {
    let fake = fake();
    fake.idyll(
        "nightly",
        "nightly 2026-11-30 1234abc",
        Some("glade nightly 2026-11-27\n"),
    );
    fake.glade("nightly", Some("nightly 2026-11-28 84c9bd8"), false);
    let user = scratch_dir("idyllup-tui-idyll-glade").unwrap();
    let home = user.join(".idyll");
    let bin = crate::bin_dir(&home);
    crate::path::fake::set_up("", &user, Some("/bin/sh"));
    let done = run_on_path(&home, &fake, install_idyll(Some("nightly"))).unwrap();
    assert!(bin.join(crate::lang::exe("idyll")).is_file());
    assert!(bin.join("idyll.glade").is_file());
    assert!(bin.join(crate::lang::exe("glade")).is_file());
    assert!(crate::path::fake::finds(&bin));
    assert!(
        done.contains("run `idyll`") || done.contains("run:  . "),
        "{done}"
    );
}

#[test]
fn idyll_in_bin_follows_the_default_and_goes_with_the_last_toolchain() {
    let fake = fake();
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        None,
    );
    fake.idyll("nightly", "nightly 2026-12-01 5678def", None);
    let home = scratch_dir("idyllup-tui-idyll-default").unwrap();
    let bin = crate::bin_dir(&home);
    let in_bin = || std::fs::read_to_string(bin.join(crate::lang::exe("idyll"))).ok();
    let stable = "stable-0.1.0-alpha-2026-11-30-1234abc";
    let nightly = "nightly-2026-12-01-5678def";

    run(&home, &fake, install_idyll(None)).0.unwrap();
    run(&home, &fake, install_idyll(Some("nightly"))).0.unwrap();
    assert_eq!(
        in_bin().as_deref(),
        Some("idyll nightly 2026-12-01 5678def")
    );

    let op = Op::Default {
        lang: Lang::Idyll,
        name: stable.to_string(),
    };
    run(&home, &fake, op).0.unwrap();
    assert_eq!(
        in_bin().as_deref(),
        Some("idyll stable 0.1.0-alpha 2026-11-30 1234abc")
    );

    // Removing the default leaves the other on the PATH in its place.
    let op = Op::Remove {
        lang: Lang::Idyll,
        name: stable.to_string(),
    };
    run(&home, &fake, op).0.unwrap();
    assert_eq!(
        in_bin().as_deref(),
        Some("idyll nightly 2026-12-01 5678def")
    );
    let default = toolchains::default_build(&home, Lang::Idyll).unwrap();
    assert_eq!(default.name, nightly);

    // And the last takes `idyll` out of bin.
    let op = Op::Remove {
        lang: Lang::Idyll,
        name: nightly.to_string(),
    };
    run(&home, &fake, op).0.unwrap();
    assert_eq!(in_bin(), None);
    assert!(!bin.join("idyll.glade").exists());
}

#[test]
fn an_update_that_changes_nothing_leaves_the_path_as_it_is() {
    // A person who took `bin` off their PATH is not given it back by an
    // update that finds nothing newer: only an install puts it there.
    let fake = Fake::new();
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        None,
    );
    let user = scratch_dir("idyllup-tui-update-path").unwrap();
    let home = user.join(".idyll");
    let bin = crate::bin_dir(&home);
    crate::path::fake::set_up("", &user, Some("/bin/sh"));
    run_on_path(&home, &fake, install_idyll(None)).unwrap();
    let elsewhere = scratch_dir("idyllup-tui-update-path2").unwrap();
    crate::path::fake::set_up("", &elsewhere, Some("/bin/sh"));
    let done = run_on_path(&home, &fake, Op::Update { lang: Lang::Idyll }).unwrap();
    assert_eq!(
        done,
        "idyll unchanged - stable 0.1.0-alpha 2026-11-30 1234abc"
    );
    assert!(!crate::path::fake::finds(&bin), "an update put bin back");
    assert!(!elsewhere.join(".profile").exists());
}

#[test]
fn an_update_that_brings_a_newer_build_leaves_the_path_as_it_is() {
    let fake = Fake::new();
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-11-30 1234abc",
        None,
    );
    let user = scratch_dir("idyllup-tui-update-newer").unwrap();
    let home = user.join(".idyll");
    let bin = crate::bin_dir(&home);
    crate::path::fake::set_up("", &user, Some("/bin/sh"));
    run_on_path(&home, &fake, install_idyll(None)).unwrap();
    // Taken off the PATH since; then a newer build is published.
    let elsewhere = scratch_dir("idyllup-tui-update-newer2").unwrap();
    crate::path::fake::set_up("", &elsewhere, Some("/bin/sh"));
    fake.idyll(
        "v0.1.0-alpha",
        "stable 0.1.0-alpha 2026-12-02 5678def",
        None,
    );
    let done = run_on_path(&home, &fake, Op::Update { lang: Lang::Idyll }).unwrap();
    assert_eq!(
        done,
        "idyll updated - stable 0.1.0-alpha 2026-12-02 5678def"
    );
    assert!(!crate::path::fake::finds(&bin), "an update put bin back");
    assert!(!elsewhere.join(".profile").exists());

    // An update into a home with nothing in it installs, and that does.
    let fresh = scratch_dir("idyllup-tui-update-fresh").unwrap();
    let home = fresh.join(".idyll");
    crate::path::fake::set_up("", &fresh, Some("/bin/sh"));
    run_on_path(&home, &fake, Op::Update { lang: Lang::Idyll }).unwrap();
    assert!(crate::path::fake::finds(&crate::bin_dir(&home)));
}

#[test]
fn an_update_that_only_put_the_default_in_bin_is_said_to_be_that() {
    let home = scratch_dir("idyllup-tui-repaired").unwrap();
    let build = Build {
        lang: Lang::Idyll,
        name: "stable-0.1.0-alpha-2026-11-30-1234abc".to_string(),
        record: Some(crate::Record {
            provenance: crate::Provenance::Release("v0.1.0-alpha".into()),
            name: Some("stable 0.1.0-alpha 2026-11-30 1234abc".into()),
        }),
        dir: None,
        default: true,
    };
    let out = toolchains::Outcome {
        build,
        changed: true,
        idyllup: false,
        also: Vec::new(),
        removed: Vec::new(),
        notes: Vec::new(),
        repaired: true,
    };
    let said = installed(
        &home,
        Lang::Idyll,
        out,
        true,
        false,
        &NO_FINISH,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        said,
        "idyll stable 0.1.0-alpha 2026-11-30 1234abc put in bin, which held another build"
    );
}

/// The screen's cells, for what colour each is drawn in.
fn cells(app: &App) -> Vec<ratatui::buffer::Cell> {
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    terminal.backend().buffer().content().to_vec()
}

fn row_of(app: &App, wanted: impl Fn(&Row) -> bool) -> usize {
    app.rows.iter().position(wanted).expect("no such row")
}

#[test]
fn every_tool_is_listed_and_the_bundle_above_them() {
    let home = scratch_dir("idyllup-tui-tools").unwrap();
    let app = App::new(&home, Some(TARGET));
    assert_eq!(app.rows[0], Row::Bundle);
    let listed: Vec<Lang> = app
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Lang { lang, .. } => Some(*lang),
            _ => None,
        })
        .collect();
    assert_eq!(listed, Lang::tools().collect::<Vec<_>>());
    let text = screen(&app);
    for lang in Lang::tools() {
        assert!(
            text.contains(lang.name()),
            "{} is not drawn:\n{text}",
            lang.name()
        );
    }
    assert!(text.contains("everything at once"), "{text}");
    assert!(text.contains(&lang::bundle_names()), "{text}");
    // The formatter, which no release publishes yet, is said to be that;
    // the runtimes, published from their own repositories, are not.
    assert!(app.rows.contains(&Row::NotYet(Lang::IdyllFmt)));
    assert!(!app.rows.contains(&Row::NotYet(Lang::Glade)));
    assert!(!app.rows.contains(&Row::NotYet(Lang::Silo)));
    assert!(text.contains("not yet available: `idyll fmt`"), "{text}");
    // Nothing installed: the selection starts on idyll's line.
    assert!(matches!(
        app.rows[app.at],
        Row::Lang {
            lang: Lang::Idyll,
            ..
        }
    ));
}

#[test]
fn i_on_a_tool_installs_that_tool_and_one_not_published_yet_is_refused() {
    let home = scratch_dir("idyllup-tui-pick").unwrap();
    let mut app = App::new(&home, Some(TARGET));

    app.at = row_of(&app, |r| *r == Row::NotYet(Lang::IdyllFmt));
    assert_eq!(press(&mut app, KeyCode::Char('i')), None);
    assert_eq!(app.mode, Mode::Browse);
    assert!(
        app.log
            .iter()
            .any(|(l, s)| *l == Level::Error && s.contains("idyll-fmt is not yet available")),
        "{:?}",
        app.log
    );
    assert_eq!(press(&mut app, KeyCode::Char('u')), None);

    app.at = row_of(&app, |r| {
        matches!(
            r,
            Row::Lang {
                lang: Lang::Idyll,
                ..
            }
        )
    });
    assert_eq!(press(&mut app, KeyCode::Char('i')), None);
    assert_eq!(
        app.mode,
        Mode::Install {
            pick: Pick::Tool(Lang::Idyll),
            choice: 0,
            typed: String::new()
        }
    );
    assert!(screen(&app).contains("install idyll"));
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Op::Install {
            lang: Lang::Idyll,
            wanted: Some("stable".to_string())
        })
    );
    app.finished(Ok(String::new()));

    // idyllup, pinned to a version typed in.
    app.at = row_of(&app, |r| matches!(r, Row::Idyllup(..)));
    press(&mut app, KeyCode::Char('i'));
    typed(&mut app, "0.4.0");
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Op::Install {
            lang: Lang::Idyllup,
            wanted: Some("0.4.0".to_string())
        })
    );
    app.finished(Ok(String::new()));
    // Which is not removed on its own.
    assert_eq!(press(&mut app, KeyCode::Char('x')), None);
    assert_eq!(app.mode, Mode::Browse);
    // Nor has a VS Code extension.
    assert_eq!(press(&mut app, KeyCode::Char('e')), None);
    assert!(app.log.last().unwrap().1.contains("no VS Code extension"));
}

#[test]
fn b_offers_the_bundle_by_channel_or_version() {
    let home = scratch_dir("idyllup-tui-bundle-key").unwrap();
    let mut app = App::new(&home, Some(TARGET));
    assert_eq!(press(&mut app, KeyCode::Char('b')), None);
    assert!(matches!(
        app.mode,
        Mode::Install {
            pick: Pick::Bundle,
            ..
        }
    ));
    let text = screen(&app);
    assert!(text.contains("install the bundle"), "{text}");
    assert!(text.contains(&lang::bundle_names()), "{text}");
    press(&mut app, KeyCode::Down);
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Op::Bundle {
            wanted: Some("nightly".to_string())
        })
    );
    app.finished(Ok(String::new()));
    // And Enter on the bundle's own line.
    app.at = 0;
    press(&mut app, KeyCode::Enter);
    assert!(matches!(
        app.mode,
        Mode::Install {
            pick: Pick::Bundle,
            ..
        }
    ));
}

#[test]
fn the_bundle_from_the_window_says_what_became_of_each_tool() {
    let fake = crate::toolchains::tests::every_tool();
    let home = scratch_dir("idyllup-tui-bundle").unwrap();
    let (done, _) = run(&home, &fake, Op::Bundle { wanted: None });
    let done = done.unwrap();
    assert!(
        done.contains("idyll installed - stable 0.1.0-alpha 2026-12-03 e680379"),
        "{done}"
    );
    assert!(
        done.contains("idyll-fmt passed over: idyll-fmt is not yet available"),
        "{done}"
    );
    // How to start is said once.
    assert_eq!(done.matches("Add this to your PATH").count(), 1, "{done}");
}

#[test]
fn a_channel_with_no_build_here_yet_is_shown_as_the_newest_that_has_one() {
    let fake = Fake::new();
    fake.glade("edge", Some("nightly 2026-12-14 9fc9b24"), false);
    fake.lacks_build(Lang::Glade, "edge");
    let kept = crate::Channel::Edge.target_tag(TARGET).unwrap();
    fake.glade(&kept, Some("nightly 2026-12-12 8e4f814"), false);
    let Looked::Said { newest, .. } = newest(&fake, Some(TARGET)) else {
        panic!("nothing was looked up");
    };
    let edge = newest
        .iter()
        .find(|n| n.repo == Lang::Glade.repo() && n.channel == crate::Channel::Edge)
        .unwrap();
    assert_eq!(edge.release.tag, "edge");
    assert_eq!(
        edge.release.name.as_deref(),
        Some("nightly 2026-12-12 8e4f814")
    );
}

#[test]
fn newest_releases_are_marked_recommended_and_latest_and_offered_when_not_installed() {
    let fake = crate::toolchains::tests::every_tool();
    let home = scratch_dir("idyllup-tui-newest").unwrap();
    let op = Op::Install {
        lang: Lang::Idyll,
        wanted: Some("stable".to_string()),
    };
    run(&home, &fake, op).0.unwrap();
    let mut app = App::new(&home, Some(TARGET));
    app.looked(newest(&fake, Some(TARGET)));
    let stable = row_of(
        &app,
        |r| matches!(r, Row::Build(b, _) if b.lang == Lang::Idyll),
    );
    assert!(matches!(
        &app.rows[stable],
        Row::Build(
            _,
            Tags {
                recommended: true,
                latest: false,
                edge: false
            }
        )
    ));
    let nightly = row_of(&app, |r| {
        matches!(
            r,
            Row::Release {
                lang: Lang::Idyll,
                channel: Channel::Nightly,
                ..
            }
        )
    });
    let text = screen(&app);
    assert!(text.contains("recommended"), "{text}");
    assert!(text.contains("latest"), "{text}");
    assert!(text.contains(" ✗  nightly-2026-12-04-924dad4"), "{text}");
    // idyll-fmt is in none of these releases, so it is said not to be yet;
    // glade, installed for Idyll from them, is offered as any tool is.
    assert!(app.rows.contains(&Row::NotYet(Lang::IdyllFmt)));
    assert!(!app.rows.contains(&Row::NotYet(Lang::Glade)));
    // A release not installed is installed by its channel.
    app.at = nightly;
    assert_eq!(
        press(&mut app, KeyCode::Char('i')),
        Some(Op::Install {
            lang: Lang::Idyll,
            wanted: Some("nightly".to_string())
        })
    );
}

#[test]
fn colours_mark_what_is_installed_and_without_colour_no_cell_has_any() {
    let fake = fake();
    let home = home_with_two(&fake);
    let coloured = App::new(&home, Some(TARGET)).coloured(true);
    let cells = cells(&coloured);
    // The default is drawn in green, the bar in blue, a key in yellow.
    assert!(cells.iter().any(|c| c.fg == Color::Green));
    assert!(cells.iter().any(|c| c.bg == Color::Blue));
    assert!(cells.iter().any(|c| c.fg == Color::Yellow));

    // NO_COLOR: marks, bold and reversed say it all, and no colour is set.
    let plain = App::new(&home, Some(TARGET)).coloured(false);
    for c in super::tests::cells(&plain) {
        assert_eq!((c.fg, c.bg), (Color::Reset, Color::Reset), "{c:?}");
    }
    let text = screen(&plain);
    assert!(text.contains("✔✔ stable-0.5.0"), "{text}");
    assert!(text.contains("✔✔ default, on the PATH"), "{text}");
}

#[test]
fn where_it_cannot_draw_the_list_is_printed_as_plain_text() {
    let fake = fake();
    let home = home_with_two(&fake);
    let app = App::new(&home, Some(TARGET)).coloured(true);
    let text = app.snapshot(100);
    assert!(!text.contains('\x1b'), "{text:?}");
    for lang in Lang::tools() {
        assert!(text.contains(lang.name()), "{text}");
    }
    assert!(text.contains("✔✔ stable-0.5.0"), "{text}");
    assert!(text.contains("everything at once"), "{text}");
    // Nothing is selected, and no line has spaces left at its end.
    assert!(!text.lines().any(|l| l.starts_with("│>")), "{text}");
    assert!(!text.lines().any(|l| l.ends_with(' ')), "{text}");
    // Every row, and the bar and the box around them.
    assert_eq!(text.lines().count(), app.rows.len() + 3);
}

#[test]
fn a_bundle_from_the_window_whose_language_fails_fails_and_says_why() {
    let fake = crate::toolchains::tests::broken_idyll();
    let home = scratch_dir("idyllup-tui-bundle-fails").unwrap();
    let e = run(&home, &fake, Op::Bundle { wanted: None })
        .0
        .unwrap_err();
    assert!(e.contains("holds no idyll"), "{e}");
    assert!(!crate::bin_dir(&home).join(Lang::Idyll.exe()).exists());
}
