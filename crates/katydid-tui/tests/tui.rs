//! The TUI, driven by key presses and read back off an in-memory terminal.

use std::path::Path;

use katydid_fixtures::{decode_as, max_difference, pixels, workdir, ImageFormat, COVER_SIZE};
use katydid_tui::app::{FieldId, Tone};
use katydid_tui::{ui, App, Tab};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn ctrl(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// Type with real key events, one per character.
fn type_keys(app: &mut App, s: &str) {
    for c in s.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// Move focus to a field by tabbing, as a user would.
fn focus(app: &mut App, id: FieldId) {
    for _ in 0..40 {
        if app.focused().id == id {
            return;
        }
        press(app, KeyCode::Tab);
    }
    panic!("{id:?} is not reachable on this tab");
}

fn fill(app: &mut App, id: FieldId, text: &str) {
    focus(app, id);
    ctrl(app, 'u');
    type_keys(app, text);
}

/// Cycle a choice field with the right arrow until it shows `want`.
fn choose(app: &mut App, id: FieldId, want: &str) {
    focus(app, id);
    for _ in 0..20 {
        if app.value(id).contains(want) {
            return;
        }
        press(app, KeyCode::Right);
    }
    panic!("{id:?} never offered {want:?}");
}

/// Press Enter and wait for the background job.
fn run(app: &mut App) {
    press(app, KeyCode::Enter);
    app.wait();
}

fn screen(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 34)).unwrap();
    terminal.draw(|frame| ui::render(app, frame)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn headline(app: &App) -> (Tone, String) {
    app.output().lines.first().cloned().expect("a result line")
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).display().to_string()
}

#[test]
fn it_opens_on_the_hide_form_with_the_engine_defaults() {
    let app = App::new();
    assert_eq!(app.tab(), Tab::Hide);
    assert_eq!(app.focused().id, FieldId::Cover);
    assert_eq!(app.value(FieldId::Format), "WebP");
    assert_eq!(app.value(FieldId::Mode), "Lossless (pixel LSB)");
    assert_eq!(app.value(FieldId::Cipher), "AES-256-GCM (standard)");
    assert_eq!(app.value(FieldId::Kdf), "standard");

    let s = screen(&app);
    for text in [
        "katydid",
        "F1 Hide",
        "F2 Reveal",
        "F3 Remove",
        "F4 Inspect",
        "Cover image",
        "Note text",
        "Cipher",
        "Argon2id cost",
        "Bits per sample",
        "Fill in the form and press Enter.",
        "Esc quit",
    ] {
        assert!(s.contains(text), "missing {text:?} in:\n{s}");
    }
    // The focused field's hint is on screen.
    assert!(s.contains("The image to hide in"), "{s}");
}

#[test]
fn hide_then_reveal_a_text_note_entirely_by_keyboard() {
    let dir = workdir();
    let mut app = App::new();
    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteText, "meet at noon");
    fill(&mut app, FieldId::Password, "hunter2");
    choose(&mut app, FieldId::Kdf, "light");
    run(&mut app);

    let (tone, line) = headline(&app);
    assert_eq!(tone, Tone::Good, "{line}");
    assert!(line.contains("cover-copy.png"), "{line}");
    // The image itself, opened independently: a real WebP of the cover's
    // size, showing the cover with each sample within one.
    let image = decode_as(
        &dir.path().join("cover-copy.png"),
        ImageFormat::Png,
        COVER_SIZE,
    );
    let difference = max_difference(&pixels(COVER_SIZE.0, COVER_SIZE.1), &image);
    assert!(
        (1..=1).contains(&difference),
        "samples moved by up to {difference}"
    );
    let s = screen(&app);
    assert!(
        s.contains("Hidden in") && s.contains("Used 85 of 28800 bytes"),
        "{s}"
    );

    press(&mut app, KeyCode::F(2));
    assert_eq!(app.tab(), Tab::Reveal);
    fill(
        &mut app,
        FieldId::Image,
        &path(dir.path(), "cover-copy.png"),
    );
    fill(&mut app, FieldId::Password, "hunter2");
    run(&mut app);

    assert_eq!(app.output().note.as_deref(), Some("meet at noon"));
    let s = screen(&app);
    assert!(
        s.contains("Found a note: Lossless (pixel LSB), 1 bit(s) per sample, AES-256-GCM"),
        "{s}"
    );
    assert!(s.contains("meet at noon"), "{s}");
}

#[test]
fn the_password_is_never_drawn() {
    let mut app = App::new();
    fill(&mut app, FieldId::Password, "hunter2");
    let s = screen(&app);
    assert!(!s.contains("hunter2"), "{s}");
    assert!(
        s.contains("\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}"),
        "{s}"
    );
    // Still hidden once focus moves away.
    press(&mut app, KeyCode::Tab);
    assert!(!screen(&app).contains("hunter2"));
}

#[test]
fn the_form_shows_only_the_options_the_chosen_mode_uses() {
    let mut app = App::new();
    let ids = |app: &App| app.fields().iter().map(|f| f.id).collect::<Vec<_>>();
    assert!(ids(&app).contains(&FieldId::Bits));
    assert!(!ids(&app).contains(&FieldId::Quality) && !ids(&app).contains(&FieldId::Strength));

    choose(&mut app, FieldId::Mode, "Lossy");
    assert!(ids(&app).contains(&FieldId::Quality) && ids(&app).contains(&FieldId::Strength));
    assert!(!ids(&app).contains(&FieldId::Bits));
    assert!(!screen(&app).contains("Bits per sample"));

    choose(&mut app, FieldId::Mode, "Container");
    assert!(
        !ids(&app).contains(&FieldId::Quality),
        "WebP converts losslessly in container mode"
    );
    choose(&mut app, FieldId::Format, "AVIF");
    assert!(
        ids(&app).contains(&FieldId::Quality),
        "AVIF has to encode lossily"
    );

    choose(&mut app, FieldId::Cipher, "None");
    assert!(!ids(&app).contains(&FieldId::Kdf));
    assert!(
        !ids(&app).contains(&FieldId::Password),
        "without a cipher a password would protect nothing"
    );
}

#[test]
fn format_and_mode_cannot_be_left_in_an_unsupported_pair() {
    let mut app = App::new();
    // On lossless, switch to AVIF: the mode has to move off lossless.
    choose(&mut app, FieldId::Format, "AVIF");
    assert_eq!(app.value(FieldId::Mode), "Lossy (robust)");
    // Now pick lossless: the format has to move back to one that can do it.
    choose(&mut app, FieldId::Mode, "Lossless");
    assert_eq!(app.value(FieldId::Format), "WebP");
}

#[test]
fn focus_wraps_and_skips_hidden_fields() {
    let mut app = App::new();
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.focused().id, FieldId::Overwrite);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.focused().id, FieldId::Cover);

    focus(&mut app, FieldId::Kdf);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.focused().id, FieldId::Compression);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.focused().id, FieldId::MediaType);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.focused().id, FieldId::Bits);
    press(&mut app, KeyCode::Tab);
    assert_eq!(
        app.focused().id,
        FieldId::Overwrite,
        "quality and strength are hidden in lossless mode"
    );
    press(&mut app, KeyCode::Up);
    assert_eq!(app.focused().id, FieldId::Bits);
}

#[test]
fn text_editing_keys() {
    let mut app = App::new();
    type_keys(&mut app, "abc");
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.value(FieldId::Cover), "ab");
    app.type_str("/pasted");
    assert_eq!(app.value(FieldId::Cover), "ab/pasted");
    ctrl(&mut app, 'u');
    assert_eq!(app.value(FieldId::Cover), "");
    // Arrow keys do not scribble on a text field, and typing does not change a choice.
    press(&mut app, KeyCode::Right);
    assert_eq!(app.value(FieldId::Cover), "");
    focus(&mut app, FieldId::Format);
    type_keys(&mut app, "x");
    assert_eq!(app.value(FieldId::Format), "WebP");
    press(&mut app, KeyCode::Left);
    let last = katydid_core::Format::writable().last().unwrap().to_string();
    assert_eq!(app.value(FieldId::Format), last, "choices wrap");
}

#[test]
fn tabs_switch_and_keep_their_own_state() {
    let mut app = App::new();
    type_keys(&mut app, "cover-here");
    ctrl(&mut app, 'n');
    assert_eq!(app.tab(), Tab::Reveal);
    type_keys(&mut app, "image-there");
    ctrl(&mut app, 'n');
    assert_eq!(app.tab(), Tab::Remove);
    ctrl(&mut app, 'n');
    assert_eq!(app.tab(), Tab::Inspect);
    ctrl(&mut app, 'n');
    assert_eq!(app.tab(), Tab::Hide);
    assert_eq!(app.value(FieldId::Cover), "cover-here");
    ctrl(&mut app, 'p');
    assert_eq!(app.tab(), Tab::Inspect);
    press(&mut app, KeyCode::F(2));
    assert_eq!(app.value(FieldId::Image), "image-there");
    assert!(screen(&app).contains("Save to"));
}

#[test]
fn quitting() {
    for quit in [
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
    ] {
        let mut app = App::new();
        assert!(!app.should_quit());
        app.handle_key(quit);
        assert!(app.should_quit());
    }
    // A plain q is just a letter.
    let mut app = App::new();
    press(&mut app, KeyCode::Char('q'));
    assert!(!app.should_quit());
    assert_eq!(app.value(FieldId::Cover), "q");
}

#[test]
fn mistakes_are_explained_in_the_result_panel() {
    let dir = workdir();
    let mut app = App::new();
    run(&mut app);
    assert_eq!(headline(&app), (Tone::Bad, "Choose a cover image.".into()));

    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    run(&mut app);
    assert!(
        headline(&app).1.contains("needs a password"),
        "{:?}",
        headline(&app)
    );

    fill(&mut app, FieldId::Password, "pw");
    fill(&mut app, FieldId::Output, &path(dir.path(), "out.avif"));
    run(&mut app);
    assert!(
        headline(&app).1.contains("must end in .png"),
        "{:?}",
        headline(&app)
    );

    fill(&mut app, FieldId::Output, "");
    fill(&mut app, FieldId::Cover, &path(dir.path(), "missing.png"));
    run(&mut app);
    let (tone, line) = headline(&app);
    assert_eq!(tone, Tone::Bad);
    assert!(line.contains("missing.png"), "{line}");
    assert!(screen(&app).contains("missing.png"));

    press(&mut app, KeyCode::F(2));
    run(&mut app);
    assert_eq!(headline(&app).1, "Choose an image to read.");
    press(&mut app, KeyCode::F(4));
    run(&mut app);
    assert_eq!(headline(&app).1, "Choose an image to examine.");
}

#[test]
fn a_wrong_password_finds_nothing() {
    let dir = workdir();
    let mut app = App::new();
    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteText, "x");
    fill(&mut app, FieldId::Password, "right");
    choose(&mut app, FieldId::Kdf, "light");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Good);

    press(&mut app, KeyCode::F(2));
    fill(
        &mut app,
        FieldId::Image,
        &path(dir.path(), "cover-copy.png"),
    );
    fill(&mut app, FieldId::Password, "wrong");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Bad);
    assert!(headline(&app).1.contains("no hidden note found"));
    assert_eq!(app.output().note, None);
}

#[test]
fn existing_output_needs_the_overwrite_switch() {
    let dir = workdir();
    let mut app = App::new();
    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteText, "one");
    choose(&mut app, FieldId::Cipher, "None");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Good);
    run(&mut app);
    assert!(
        headline(&app).1.contains("already exists"),
        "{:?}",
        headline(&app)
    );
    choose(&mut app, FieldId::Overwrite, "Yes");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Good);
}

#[test]
fn a_hidden_file_is_saved_beside_the_image_under_its_own_name() {
    let dir = workdir();
    std::fs::write(dir.path().join("plans.txt"), b"the plans").unwrap();
    let mut app = App::new();
    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteFile, &path(dir.path(), "plans.txt"));
    fill(&mut app, FieldId::Output, &path(dir.path(), "carrier.avif"));
    choose(&mut app, FieldId::Format, "AVIF");
    choose(&mut app, FieldId::Cipher, "XChaCha20");
    fill(&mut app, FieldId::Password, "pw");
    choose(&mut app, FieldId::Kdf, "light");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Good, "{:?}", headline(&app));
    let s = screen(&app);
    assert!(s.contains("Written at quality 90, strength 1"), "{s}");
    std::fs::remove_file(dir.path().join("plans.txt")).unwrap();

    press(&mut app, KeyCode::F(2));
    fill(&mut app, FieldId::Image, &path(dir.path(), "carrier.avif"));
    fill(&mut app, FieldId::Password, "pw");
    run(&mut app);
    assert_eq!(
        std::fs::read(dir.path().join("plans.txt")).unwrap(),
        b"the plans"
    );
    let lines: Vec<String> = app.output().lines.iter().map(|(_, l)| l.clone()).collect();
    assert!(
        lines[0].contains("Lossy (robust), strength 1, XChaCha20-Poly1305 (foxtrot)"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Saved 9 bytes to") && l.contains("plans.txt")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "It is a file: plans.txt (9 bytes)"),
        "{lines:?}"
    );

    // A second reveal will not clobber it; an explicit destination works.
    run(&mut app);
    assert!(headline(&app).1.contains("already exists"));
    fill(&mut app, FieldId::SaveTo, &path(dir.path(), "copy.txt"));
    run(&mut app);
    assert_eq!(
        std::fs::read(dir.path().join("copy.txt")).unwrap(),
        b"the plans"
    );
}

#[test]
fn compression_is_a_choice_and_its_effect_is_reported() {
    let dir = workdir();
    let prose = "It was the best of times, it was the worst of times. ".repeat(40);
    let mut app = App::new();
    assert_eq!(app.value(FieldId::Compression), "Default (Brotli)");
    assert!(screen(&app).contains("Compression"));

    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteText, &prose);
    choose(&mut app, FieldId::Cipher, "None");
    choose(&mut app, FieldId::Compression, "Brotli");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Good, "{:?}", headline(&app));
    let lines: Vec<String> = app.output().lines.iter().map(|(_, l)| l.clone()).collect();
    let note = lines
        .iter()
        .find(|l| l.starts_with("Note: plain text (text/plain), "))
        .expect("a compression line");
    assert!(
        note.contains(", 2120 bytes, ")
            && note.contains("after Brotli")
            && note.ends_with("% smaller)"),
        "{note}"
    );

    press(&mut app, KeyCode::F(2));
    fill(
        &mut app,
        FieldId::Image,
        &path(dir.path(), "cover-copy.png"),
    );
    run(&mut app);
    assert!(
        screen(&app).contains("compressed with Brotli"),
        "{}",
        screen(&app)
    );

    // Turned off, it says so, and the same note takes far more room.
    press(&mut app, KeyCode::F(1));
    choose(&mut app, FieldId::Compression, "None");
    choose(&mut app, FieldId::Overwrite, "Yes");
    run(&mut app);
    assert!(
        screen(&app).contains("Note: plain text (text/plain), 2120 bytes, stored uncompressed"),
        "{}",
        screen(&app)
    );
}

#[test]
fn the_note_type_is_detected_or_stated_and_shown_on_reveal() {
    let dir = workdir();
    let mut app = App::new();
    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteText, r#"{"to":"oak","at":12}"#);
    choose(&mut app, FieldId::Cipher, "None");
    run(&mut app);
    assert!(
        screen(&app).contains("Note: JSON (application/json), 20 bytes"),
        "{}",
        screen(&app)
    );

    press(&mut app, KeyCode::F(2));
    fill(
        &mut app,
        FieldId::Image,
        &path(dir.path(), "cover-copy.png"),
    );
    run(&mut app);
    assert!(
        screen(&app).contains("JSON (application/json), stored uncompressed"),
        "{}",
        screen(&app)
    );
    // A text note saved without a name takes its type's extension.
    fill(&mut app, FieldId::SaveTo, &path(dir.path(), "kept.json"));
    run(&mut app);
    assert!(dir.path().join("kept.json").exists());

    // Stated by hand, it overrides detection; nonsense is refused up front.
    press(&mut app, KeyCode::F(1));
    choose(&mut app, FieldId::Overwrite, "Yes");
    fill(&mut app, FieldId::MediaType, "application/x-ledger");
    run(&mut app);
    assert!(
        screen(&app).contains("Note: application/x-ledger (application/x-ledger)"),
        "{}",
        screen(&app)
    );
    fill(&mut app, FieldId::MediaType, "not a type");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Bad);
    assert!(
        headline(&app).1.contains("is not a media type"),
        "{:?}",
        headline(&app)
    );
}

#[test]
fn a_note_is_removed_to_a_copy_or_over_the_original() {
    let dir = workdir();
    let mut app = App::new();
    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteText, "to be removed");
    fill(&mut app, FieldId::Password, "pw");
    choose(&mut app, FieldId::Kdf, "light");
    run(&mut app);
    assert_eq!(headline(&app).0, Tone::Good);

    // The Remove form: a copy by default, with the copy's fields on show.
    press(&mut app, KeyCode::F(3));
    assert_eq!(app.tab(), Tab::Remove);
    assert_eq!(app.value(FieldId::Destination), "A new image");
    let ids = |app: &App| app.fields().iter().map(|f| f.id).collect::<Vec<_>>();
    assert!(ids(&app).contains(&FieldId::Output) && ids(&app).contains(&FieldId::Overwrite));

    run(&mut app);
    assert_eq!(
        headline(&app),
        (Tone::Bad, "Choose an image to remove the note from.".into())
    );
    fill(
        &mut app,
        FieldId::Image,
        &path(dir.path(), "cover-copy.png"),
    );
    fill(&mut app, FieldId::Password, "wrong");
    run(&mut app);
    assert!(
        headline(&app).1.contains("no hidden note found"),
        "{:?}",
        headline(&app)
    );
    assert!(!dir.path().join("cover-copy-clean.png").exists());

    fill(&mut app, FieldId::Password, "pw");
    run(&mut app);
    let s = screen(&app);
    assert!(s.contains("Removed the note; saved a clean copy to"), "{s}");
    assert!(s.contains("It was hidden in: Lossless (pixel LSB)"), "{s}");
    assert!(
        s.contains("Only the bits that carried the note were changed."),
        "{s}"
    );
    // A real image of the cover's picture, with the original left as it was.
    let clean = decode_as(
        &dir.path().join("cover-copy-clean.png"),
        ImageFormat::Png,
        COVER_SIZE,
    );
    assert!(max_difference(&pixels(COVER_SIZE.0, COVER_SIZE.1), &clean) <= 1);

    // Over the original: the copy's fields go away, and the file is replaced.
    choose(&mut app, FieldId::Destination, "Overwrite");
    assert!(!ids(&app).contains(&FieldId::Output) && !ids(&app).contains(&FieldId::Overwrite));
    run(&mut app);
    assert!(
        headline(&app).1.starts_with("Removed the note from"),
        "{:?}",
        headline(&app)
    );

    // Neither image gives the note up now.
    press(&mut app, KeyCode::F(2));
    for name in ["cover-copy.png", "cover-copy-clean.png"] {
        fill(&mut app, FieldId::Image, &path(dir.path(), name));
        fill(&mut app, FieldId::Password, "pw");
        run(&mut app);
        assert!(
            headline(&app).1.contains("no hidden note found"),
            "{name}: {:?}",
            headline(&app)
        );
    }
}

#[test]
fn the_format_follows_the_cover_until_it_is_changed() {
    let mut app = App::new();
    assert_eq!(app.value(FieldId::Format), "WebP");
    fill(&mut app, FieldId::Cover, "pics/photo.png");
    assert_eq!(app.value(FieldId::Format), "PNG");
    fill(&mut app, FieldId::Cover, "pics/photo.jpg");
    assert_eq!(app.value(FieldId::Format), "JPEG");
    assert_eq!(
        app.value(FieldId::Mode),
        katydid_core::Mode::Robust.label(),
        "JPEG has no lossless mode"
    );
    fill(&mut app, FieldId::Cover, "pics/photo.gif");
    assert_eq!(app.value(FieldId::Format), "WebP", "not a format it writes");
    // Chosen by hand, it stays.
    choose(&mut app, FieldId::Format, "AVIF");
    fill(&mut app, FieldId::Cover, "pics/photo.png");
    assert_eq!(app.value(FieldId::Format), "AVIF");
}

#[test]
fn inspect_lists_capacities() {
    let dir = workdir();
    let mut app = App::new();
    press(&mut app, KeyCode::F(4));
    fill(&mut app, FieldId::Image, &path(dir.path(), "cover.png"));
    run(&mut app);
    let s = screen(&app);
    assert!(s.contains("PNG  320 x 240"), "{s}");
    assert!(
        s.contains("Lossless, 1 bit(s) per sample")
            && s.contains("28800")
            && s.contains("unlimited"),
        "{s}"
    );
}

#[test]
fn the_ui_stays_responsive_while_working_and_ignores_a_second_enter() {
    let dir = workdir();
    let mut app = App::new();
    fill(&mut app, FieldId::Cover, &path(dir.path(), "cover.png"));
    fill(&mut app, FieldId::NoteText, "x");
    fill(&mut app, FieldId::Password, "pw");
    choose(&mut app, FieldId::Kdf, "strong"); // slow enough to observe
    press(&mut app, KeyCode::Enter);
    assert!(app.busy());
    assert!(screen(&app).contains("Working..."));
    press(&mut app, KeyCode::Enter); // must not start a second job
    press(&mut app, KeyCode::F(4)); // switching tabs mid-job is fine
    assert!(app.output().lines.is_empty());

    // The interactive loop's own path: poll with tick() until it lands.
    let started = std::time::Instant::now();
    while !app.tick() {
        assert!(started.elapsed().as_secs() < 60, "job never finished");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!app.busy());
    // The result lands on the tab that started it, not the one in view.
    assert!(app.output().lines.is_empty());
    press(&mut app, KeyCode::F(1));
    assert_eq!(headline(&app).0, Tone::Good);
}

#[test]
fn it_draws_without_panicking_at_awkward_sizes() {
    let mut app = App::new();
    app.type_str(&"long/".repeat(60));
    for (w, h) in [(1, 1), (10, 3), (20, 8), (40, 12), (80, 24), (200, 60)] {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|frame| ui::render(&app, frame)).unwrap();
    }
}
