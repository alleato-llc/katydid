//! The GUI without a window: whole sessions through [`App::step`] with jobs
//! run inline and file dialogs answered by a script, plus the real widget
//! tree exercised through iced's headless simulator.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use iced::widget::text_editor;
use katydid_core::{Cipher, Compression, Format, Mode};
use katydid_fixtures::{encode, ImageFormat, Rgba, RgbaImage, TempDir};
use katydid_gui::app::{CostChoice, Job, NoteInput, Tone};
use katydid_gui::{view, App, Dialogs, Effect, Message, Tab};

/// A dialog that was shown: its title and, for Save, the suggested path.
type Asked = (String, Option<PathBuf>);

/// Answers dialogs from a queue and records what was asked.
#[derive(Clone, Default)]
struct Script {
    answers: Rc<RefCell<VecDeque<Option<PathBuf>>>>,
    asked: Rc<RefCell<Vec<Asked>>>,
}

impl Script {
    fn answer(&self, path: impl Into<PathBuf>) {
        self.answers.borrow_mut().push_back(Some(path.into()));
    }

    fn cancel(&self) {
        self.answers.borrow_mut().push_back(None);
    }
}

impl Dialogs for Script {
    fn open(&self, title: &str) -> Option<PathBuf> {
        self.asked.borrow_mut().push((title.to_string(), None));
        self.answers
            .borrow_mut()
            .pop_front()
            .expect("an unexpected Open dialog")
    }

    fn save(&self, title: &str, suggested: &Path) -> Option<PathBuf> {
        self.asked
            .borrow_mut()
            .push((title.to_string(), Some(suggested.to_path_buf())));
        self.answers
            .borrow_mut()
            .pop_front()
            .expect("an unexpected Save dialog")
    }
}

struct Session {
    app: App,
    dialogs: Script,
    dir: TempDir,
    copied: Vec<String>,
}

impl Session {
    fn new() -> Self {
        let dir = katydid_fixtures::workdir();
        let dialogs = Script::default();
        let mut app = App::new(Box::new(dialogs.clone()), None);
        // Keep Argon2 cheap; one test below covers the default.
        app.step(Message::Cost(CostChoice(0)));
        Session {
            app,
            dialogs,
            dir,
            copied: Vec::new(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Apply a message and everything it leads to: jobs run inline and their
    /// results are fed back, as the executor would.
    fn send(&mut self, message: Message) {
        let mut queue = VecDeque::from([message]);
        while let Some(message) = queue.pop_front() {
            for effect in self.app.step(message) {
                match effect {
                    Effect::Job(job) => queue.push_back(job.run()),
                    Effect::Copy(text) => self.copied.push(text),
                    Effect::Shot(_) | Effect::ApplyMaterial(_) | Effect::DragWindow(_) => {}
                }
            }
        }
    }

    fn type_note(&mut self, text: &str) {
        self.send(Message::NoteEdit(text_editor::Action::Edit(
            text_editor::Edit::Paste(Arc::new(text.to_string())),
        )));
    }

    fn pick_cover(&mut self) {
        self.dialogs.answer(self.path("cover.png"));
        self.send(Message::BrowseCover);
    }

    fn hide_lines(&self) -> (Tone, Vec<String>) {
        let f = self.app.hide_feedback.as_ref().expect("hide feedback");
        (f.tone, f.lines.clone())
    }

    fn reveal_lines(&self) -> (Tone, Vec<String>) {
        let f = self.app.reveal_feedback.as_ref().expect("reveal feedback");
        (f.tone, f.lines.clone())
    }

    /// Hide a text note with the form as it stands, asserting success.
    fn hide_ok(&mut self) {
        self.send(Message::Hide);
        let (tone, lines) = self.hide_lines();
        assert_eq!(tone, Tone::Good, "{lines:?}");
    }
}

#[test]
fn it_opens_on_hide_with_the_engine_defaults() {
    let app = App::new(Box::new(Script::default()), None);
    assert_eq!(app.tab, Tab::Hide);
    assert_eq!(
        (app.format, app.mode, app.cipher),
        (Format::WebP, Mode::Lsb, Cipher::Aes256Gcm)
    );
    assert_eq!(app.cost.cost(), katydid_core::KdfCost::STANDARD);
    assert_eq!(app.options(), katydid_core::HideOptions::default());
    assert_eq!(app.theme_name, "System", "follows the OS by default");
    assert!(app.cover_preview.is_none() && app.working.is_none());
}

#[test]
fn a_whole_session_hide_then_reveal_then_copy() {
    let mut s = Session::new();
    s.pick_cover();
    let preview = s
        .app
        .cover_preview
        .as_ref()
        .expect("the cover loads as soon as it is picked");
    assert_eq!(
        (
            preview.info.width,
            preview.info.height,
            preview.info.source_format
        ),
        (320, 240, "PNG")
    );
    assert_eq!(
        s.app.output,
        s.path("cover-copy.png").display().to_string(),
        "the output is suggested"
    );

    s.type_note("meet at noon");
    s.app.hide_password.push_str("hunter2");
    s.send(Message::PasswordEdited);
    s.hide_ok();
    assert!(s.app.working.is_none());
    let (_, lines) = s.hide_lines();
    assert!(lines[0].contains("cover-copy.png"), "{lines:?}");
    // The image itself, opened independently of katydid: a real WebP of the
    // cover's size, showing the cover with each sample within one.
    let image = katydid_fixtures::decode_as(
        &s.path("cover-copy.png"),
        katydid_fixtures::ImageFormat::Png,
        katydid_fixtures::COVER_SIZE,
    );
    let cover = katydid_fixtures::pixels(
        katydid_fixtures::COVER_SIZE.0,
        katydid_fixtures::COVER_SIZE.1,
    );
    assert_eq!(katydid_fixtures::max_difference(&cover, &image), 1);
    assert_eq!(
        lines[1],
        "Used 85 of 28800 bytes (Lossless (pixel LSB), AES-256-GCM (standard))"
    );

    s.send(Message::Tab(Tab::Reveal));
    s.dialogs.answer(s.path("cover-copy.png"));
    s.send(Message::BrowseImage);
    assert_eq!(
        s.app.image_preview.as_ref().unwrap().info.source_format,
        "PNG"
    );
    s.app.reveal_password.push_str("hunter2");
    s.send(Message::Reveal);
    let found = s.app.revealed.clone().expect("the note is found");
    assert_eq!(found.note.as_text(), Some("meet at noon"));
    assert_eq!(
        s.reveal_lines(),
        (
            Tone::Good,
            vec![
                "Found a note: Lossless (pixel LSB), 1 bit(s) per sample, AES-256-GCM (standard)"
                    .to_string(),
                // Twelve characters: Brotli cannot shrink them, so the
                // default stored the note plain.
                "plain text (text/plain), stored uncompressed".to_string(),
            ]
        )
    );

    s.send(Message::CopyNote);
    assert_eq!(s.copied, vec!["meet at noon"]);
    let titles: Vec<String> = s
        .dialogs
        .asked
        .borrow()
        .iter()
        .map(|(t, _)| t.clone())
        .collect();
    assert_eq!(titles, ["Choose a cover image", "Choose an image to read"]);
}

#[test]
fn the_default_argon2id_cost_works_end_to_end() {
    let mut s = Session::new();
    s.send(Message::Cost(CostChoice(1)));
    s.pick_cover();
    s.type_note("standard cost");
    s.app.hide_password.push_str("pw");
    s.hide_ok();
    s.send(Message::Image(
        s.path("cover-copy.png").display().to_string(),
    ));
    s.app.reveal_password.push_str("pw");
    s.send(Message::Reveal);
    assert_eq!(
        s.app.revealed.as_ref().unwrap().note.as_text(),
        Some("standard cost")
    );
}

#[test]
fn every_format_and_mode_the_form_offers_round_trips() {
    let mut s = Session::new();
    s.pick_cover();
    s.type_note("matrix");
    s.send(Message::Cipher(Cipher::XChaCha20Poly1305));
    s.app.hide_password.push_str("pw");
    s.app.reveal_password.push_str("pw");
    s.send(Message::Replace);
    let mut seen = 0;
    for format in Format::writable() {
        s.send(Message::Format(format));
        for mode in s.app.modes() {
            s.send(Message::Mode(mode));
            s.hide_ok();
            let out = s.app.output.clone();
            assert_eq!(Format::from_path(Path::new(&out)), Some(format));
            let expected = match format {
                Format::WebP => Some(katydid_fixtures::ImageFormat::WebP),
                Format::Avif => Some(katydid_fixtures::ImageFormat::Avif),
                Format::Png => Some(katydid_fixtures::ImageFormat::Png),
                Format::Jpeg => Some(katydid_fixtures::ImageFormat::Jpeg),
                Format::Tiff => Some(katydid_fixtures::ImageFormat::Tiff),
                // The `image` crate does not read JPEG XL.
                Format::Jxl => None,
            };
            match expected {
                Some(expected) => {
                    katydid_fixtures::decode_as(
                        Path::new(&out),
                        expected,
                        katydid_fixtures::COVER_SIZE,
                    );
                }
                None => {
                    katydid_fixtures::decode_jxl(Path::new(&out), katydid_fixtures::COVER_SIZE);
                }
            }
            s.send(Message::Image(out));
            s.send(Message::Reveal);
            let found = s
                .app
                .revealed
                .as_ref()
                .unwrap_or_else(|| panic!("{format:?} {mode:?}: {:?}", s.app.reveal_feedback));
            assert_eq!(
                (found.note.as_text(), found.mode, found.cipher),
                (Some("matrix"), mode, Cipher::XChaCha20Poly1305)
            );
            seen += 1;
        }
    }
    // JPEG XL adds its three modes on a machine where libjxl was found.
    let jxl = if Format::writable().contains(&Format::Jxl) {
        3
    } else {
        0
    };
    assert_eq!(seen, 11 + jxl);
}

#[test]
fn an_incomplete_form_says_what_is_missing() {
    let mut s = Session::new();
    let expect = |s: &mut Session, needle: &str| {
        s.send(Message::Hide);
        let (tone, lines) = s.hide_lines();
        assert_eq!(tone, Tone::Bad);
        assert!(
            lines[0].contains(needle),
            "wanted {needle:?}, got {lines:?}"
        );
        assert!(s.app.working.is_none());
    };
    expect(&mut s, "Choose a cover image.");
    s.pick_cover();
    expect(&mut s, "Type a note to hide.");
    s.send(Message::NoteInput(NoteInput::File));
    expect(&mut s, "Choose a file to hide.");
    s.send(Message::NoteInput(NoteInput::Text));
    s.type_note("x");
    expect(&mut s, "needs a password");
    s.app.hide_password.push_str("pw");
    s.send(Message::Output(s.path("out.avif").display().to_string()));
    expect(&mut s, "must end in .png");
    s.send(Message::Output(String::new()));
    assert_eq!(
        s.app.output,
        s.path("cover-copy.png").display().to_string(),
        "clearing the output restores the suggestion"
    );
    s.send(Message::Cover(s.path("missing.png").display().to_string()));
    expect(&mut s, "missing.png");

    s.send(Message::Reveal);
    assert_eq!(
        s.reveal_lines(),
        (Tone::Bad, vec!["Choose an image to read.".to_string()])
    );
}

#[test]
fn format_and_mode_stay_a_supported_pair() {
    let mut s = Session::new();
    assert_eq!(s.app.modes(), Mode::ALL);
    s.send(Message::Format(Format::Avif));
    assert_eq!(s.app.mode, Mode::Robust, "AVIF cannot stay on lossless");
    assert_eq!(s.app.modes(), [Mode::Robust, Mode::Meta]);
    s.send(Message::Mode(Mode::Lsb));
    assert_eq!(
        s.app.mode,
        Mode::Robust,
        "an unsupported mode is not accepted"
    );
    assert!(s.app.hide_request().is_err());

    assert!(s.app.uses_quality());
    s.send(Message::Mode(Mode::Meta));
    assert!(s.app.uses_quality(), "AVIF container mode encodes lossily");
    s.send(Message::Format(Format::WebP));
    assert_eq!(s.app.mode, Mode::Meta);
    assert!(
        !s.app.uses_quality(),
        "WebP container mode converts losslessly"
    );
}

#[test]
fn the_output_follows_the_cover_and_format_until_the_user_takes_over() {
    let mut s = Session::new();
    s.pick_cover();
    s.send(Message::Format(Format::Avif));
    assert_eq!(s.app.output, s.path("cover.avif").display().to_string());

    s.send(Message::Output(s.path("mine.avif").display().to_string()));
    s.send(Message::Format(Format::WebP));
    assert_eq!(
        s.app.output,
        s.path("mine.webp").display().to_string(),
        "name kept, extension corrected"
    );
    s.pick_cover();
    assert_eq!(
        s.app.output,
        s.path("mine.webp").display().to_string(),
        "a new cover does not clobber a chosen output"
    );

    // A dialog answer without the extension gets it.
    s.dialogs.answer(s.path("picked"));
    s.send(Message::BrowseOutput);
    assert_eq!(s.app.output, s.path("picked.webp").display().to_string());
    assert_eq!(
        s.dialogs.asked.borrow().last().unwrap().1,
        Some(s.path("mine.webp")),
        "the dialog starts from the current output"
    );
    s.dialogs.cancel();
    s.send(Message::BrowseOutput);
    assert_eq!(
        s.app.output,
        s.path("picked.webp").display().to_string(),
        "cancel changes nothing"
    );
}

#[test]
fn an_existing_file_is_only_replaced_when_the_user_said_so() {
    let mut s = Session::new();
    s.pick_cover();
    s.type_note("one");
    s.send(Message::Cipher(Cipher::None));
    s.hide_ok();
    s.send(Message::Hide);
    let (tone, lines) = s.hide_lines();
    assert_eq!(tone, Tone::Bad);
    assert!(lines[0].contains("already exists"), "{lines:?}");

    // Confirming the same path in the Save dialog is consent...
    s.dialogs.answer(s.path("cover-copy.png"));
    s.send(Message::BrowseOutput);
    s.hide_ok();
    // ...but only for that path: retyping it withdraws the confirmation.
    s.send(Message::Output(
        s.path("cover-copy.png").display().to_string(),
    ));
    s.send(Message::Hide);
    assert_eq!(s.hide_lines().0, Tone::Bad);
    // The switch is the standing form of the same consent.
    s.send(Message::Replace);
    s.hide_ok();

    // Never the cover itself.
    std::fs::copy(s.path("cover-copy.png"), s.path("again.webp")).unwrap();
    s.send(Message::Cover(s.path("again.webp").display().to_string()));
    s.send(Message::Output(s.path("again.webp").display().to_string()));
    s.send(Message::Hide);
    assert!(s.hide_lines().1[0].contains("overwrite the cover"));
}

#[test]
fn the_capacity_estimate_tracks_the_form() {
    let mut s = Session::new();
    assert_eq!(s.app.capacity(), None, "no cover, no capacity");
    s.pick_cover();
    assert_eq!(s.app.capacity(), Some(28800));
    let empty = s.app.estimated_bytes();
    assert_eq!(empty, katydid_core::overhead(Cipher::Aes256Gcm) as u64);
    s.type_note("twelve chars");
    assert_eq!(s.app.estimated_bytes(), empty + 12);
    s.send(Message::Cipher(Cipher::None));
    assert_eq!(
        s.app.estimated_bytes(),
        katydid_core::overhead(Cipher::None) as u64 + 12
    );

    s.send(Message::Bits(2));
    assert_eq!(s.app.capacity(), Some(57600));
    s.send(Message::Bits(9));
    assert_eq!(s.app.bits, 2, "clamped");
    s.send(Message::Bits(0));
    assert_eq!(s.app.bits, 1, "clamped");
    // The lossy mode needs a format that has one; PNG, the cover's, does not.
    s.send(Message::Format(Format::WebP));
    s.send(Message::Mode(Mode::Robust));
    let weak = s.app.capacity().unwrap();
    s.send(Message::Strength(3));
    assert!(s.app.capacity().unwrap() < weak);
    s.send(Message::Strength(200));
    assert_eq!(s.app.strength, 3);
    s.send(Message::Quality(250.0));
    assert_eq!(s.app.quality, 100);
    s.send(Message::Quality(72.4));
    assert_eq!(s.app.quality, 72);
    s.send(Message::Mode(Mode::Meta));
    assert_eq!(s.app.capacity(), None, "container mode has no limit");

    // A file note: its name counts, and so does what compression does to it.
    let noise = katydid_fixtures::noise(5000);
    std::fs::write(s.path("blob.bin"), &noise).unwrap();
    let base = katydid_core::overhead(Cipher::None) as u64 + "blob.bin".len() as u64;
    s.send(Message::NoteInput(NoteInput::File));
    s.send(Message::NoteFile(s.path("blob.bin").display().to_string()));
    assert_eq!(
        s.app.estimated_bytes(),
        base + 5000,
        "noise does not compress"
    );
    s.send(Message::NoteFile(s.path("nope.bin").display().to_string()));
    assert_eq!(
        s.app.estimated_bytes(),
        katydid_core::overhead(Cipher::None) as u64 + "nope.bin".len() as u64,
        "an unreadable file contributes only its name"
    );
}

#[test]
fn the_estimate_uses_the_compressed_size_and_follows_the_algorithm() {
    let mut s = Session::new();
    s.pick_cover();
    s.send(Message::Cipher(Cipher::None));
    let overhead = katydid_core::overhead(Cipher::None) as u64;
    let prose = "It was the best of times, it was the worst of times. ".repeat(40);
    s.type_note(&prose);

    // The default: one pass of Brotli, far below the raw size, and exactly
    // what hiding then reports.
    let (used, raw, packed) = s.app.packing().expect("text is measured as it is typed");
    assert_eq!(raw, prose.len() as u64);
    assert!(packed * 4 < raw, "{packed} of {raw}");
    assert_eq!(used, Compression::Brotli);
    assert_eq!(s.app.estimated_bytes(), overhead + packed);
    s.hide_ok();
    let (_, lines) = s.hide_lines();
    assert!(
        lines[1].starts_with(&format!("Used {} of 28800 bytes", overhead + packed)),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with("Note: plain text (text/plain), 2120 bytes, ")
            && lines[2].ends_with("% smaller)"),
        "{lines:?}"
    );

    // Each choice changes the estimate; None is the raw size.
    s.send(Message::Compression(Compression::None));
    assert_eq!(s.app.packing(), Some((Compression::None, raw, raw)));
    assert_eq!(s.app.estimated_bytes(), overhead + raw);
    for algorithm in [Compression::Deflate, Compression::Zstd, Compression::Brotli] {
        s.send(Message::Compression(algorithm));
        let (used, _, len) = s.app.packing().unwrap();
        assert_eq!(used, algorithm);
        if algorithm == Compression::Brotli {
            assert_eq!(len, packed, "the default is exactly this");
        }
        assert_eq!(s.app.options().compression, algorithm);
    }

    // A file is measured by a job, and a result for a stale form is dropped.
    std::fs::write(s.path("prose.txt"), &prose).unwrap();
    s.send(Message::Compression(Compression::Brotli));
    s.send(Message::NoteInput(NoteInput::File));
    assert_eq!(s.app.packing(), None, "no file chosen yet");
    s.send(Message::NoteFile(s.path("prose.txt").display().to_string()));
    let (used, raw, len) = s.app.packing().expect("the file was measured");
    assert_eq!((used, raw), (Compression::Brotli, prose.len() as u64));
    assert_eq!(
        s.app.estimated_bytes(),
        overhead + "prose.txt".len() as u64 + len
    );

    let stale = Job::Measure {
        path: s.path("prose.txt"),
        compression: Compression::Zstd,
    }
    .run();
    s.send(stale);
    assert_eq!(
        s.app.packing().unwrap().0,
        Compression::Brotli,
        "a zstd result must not replace the brotli one"
    );

    // And the reveal side says what it found.
    s.send(Message::Replace);
    s.hide_ok();
    s.send(Message::Image(
        s.path("cover-copy.png").display().to_string(),
    ));
    s.send(Message::Reveal);
    assert!(
        s.reveal_lines()
            .1
            .contains(&"plain text (text/plain), compressed with Brotli".to_string()),
        "{:?}",
        s.reveal_lines()
    );
}

#[test]
fn a_hidden_file_is_revealed_and_saved_through_the_dialog() {
    let mut s = Session::new();
    std::fs::write(s.path("plans.txt"), b"the plans").unwrap();
    s.pick_cover();
    s.send(Message::NoteInput(NoteInput::File));
    s.dialogs.answer(s.path("plans.txt"));
    s.send(Message::BrowseNoteFile);
    s.app.hide_password.push_str("pw");
    s.hide_ok();

    s.send(Message::Image(
        s.path("cover-copy.png").display().to_string(),
    ));
    s.app.reveal_password.push_str("pw");
    s.send(Message::Reveal);
    let (_, lines) = s.reveal_lines();
    assert!(
        lines[2].starts_with("It is a file: plans.txt (9 bytes)"),
        "{lines:?}"
    );
    s.send(Message::CopyNote);
    assert!(s.copied.is_empty(), "a file note is not text to copy");

    s.dialogs.cancel();
    s.send(Message::SaveNote);
    assert!(!s.path("restored.txt").exists());
    s.dialogs.answer(s.path("restored.txt"));
    s.send(Message::SaveNote);
    assert_eq!(std::fs::read(s.path("restored.txt")).unwrap(), b"the plans");
    assert_eq!(
        s.dialogs.asked.borrow().last().unwrap().1,
        Some(s.path("plans.txt")),
        "the dialog offers the note's own name beside the image"
    );
    assert!(s.reveal_lines().1.last().unwrap().contains("restored.txt"));
}

#[test]
fn a_wrong_password_finds_nothing_and_results_do_not_outlive_their_image() {
    let mut s = Session::new();
    s.pick_cover();
    s.type_note("x");
    s.app.hide_password.push_str("right");
    s.hide_ok();

    s.send(Message::Image(
        s.path("cover-copy.png").display().to_string(),
    ));
    s.app.reveal_password.push_str("wrong");
    s.send(Message::Reveal);
    assert!(s.app.revealed.is_none());
    let (tone, lines) = s.reveal_lines();
    assert_eq!(tone, Tone::Bad);
    assert!(lines[0].contains("no hidden note found"));
    s.send(Message::SaveNote); // nothing to save: no dialog, no panic

    s.app.reveal_password.clear();
    s.app.reveal_password.push_str("right");
    s.send(Message::Reveal);
    assert!(s.app.revealed.is_some());
    s.send(Message::Image(s.path("cover.png").display().to_string()));
    assert!(
        s.app.revealed.is_none() && s.app.reveal_feedback.is_none(),
        "a new image clears the old result"
    );
}

#[test]
fn previews_follow_the_path_field_and_ignore_stale_or_broken_loads() {
    let mut s = Session::new();
    // Typing passes through paths that are not files: nothing loads, nothing breaks.
    s.send(Message::Cover(s.path("cov").display().to_string()));
    assert!(s.app.cover_preview.is_none() && s.app.hide_feedback.is_none());
    s.send(Message::Cover(s.path("cover.png").display().to_string()));
    assert!(s.app.cover_preview.is_some());

    // A load that finishes after the field moved on is dropped.
    let stale = Job::Load {
        tab: Tab::Hide,
        path: s.path("cover.png"),
    }
    .run();
    s.send(Message::Cover(String::new()));
    s.send(stale);
    assert!(s.app.cover_preview.is_none());

    std::fs::write(s.path("junk.png"), b"not an image").unwrap();
    s.send(Message::Cover(s.path("junk.png").display().to_string()));
    assert!(s.app.cover_preview.is_none());
    assert_eq!(s.hide_lines().0, Tone::Bad);

    s.dialogs.cancel();
    s.send(Message::BrowseCover);
    assert_eq!(
        s.app.cover,
        s.path("junk.png").display().to_string(),
        "cancel changes nothing"
    );
}

#[test]
fn a_large_image_is_previewed_small_but_measured_whole() {
    let s = Session::new();
    let big = RgbaImage::from_pixel(3000, 1000, Rgba([9, 9, 9, 255]));
    std::fs::write(s.path("big.png"), encode(&big, ImageFormat::Png)).unwrap();
    let Message::Loaded(_, Ok(loaded)) = (Job::Load {
        tab: Tab::Hide,
        path: s.path("big.png"),
    })
    .run() else {
        panic!("load failed")
    };
    assert_eq!((loaded.info.width, loaded.info.height), (3000, 1000));
    assert_eq!(
        (loaded.width, loaded.height),
        (1400, 467),
        "downscaled, aspect kept"
    );
    assert_eq!(loaded.rgba.len(), 1400 * 467 * 4);
}

#[test]
fn without_a_cipher_there_is_no_password_to_give() {
    // A password with no cipher would only scatter an unencrypted note, so
    // the field goes away with the cipher; one typed before is not used.
    let mut s = Session::new();
    s.pick_cover();
    s.type_note("in the open");
    s.app.hide_password.push_str("typed before");
    s.send(Message::PasswordEdited);
    s.send(Message::Cipher(Cipher::None));
    s.hide_ok();
    assert_eq!(s.hide_lines().0, Tone::Good);
    let found = katydid_core::files::reveal_file(&s.path("cover-copy.png"), b"").unwrap();
    assert_eq!(found.note.as_text(), Some("in the open"));
}

#[test]
fn only_one_job_runs_at_a_time() {
    let mut s = Session::new();
    s.pick_cover();
    s.type_note("x");
    s.send(Message::Cipher(Cipher::None));
    // Step without running the job, as if the worker were still busy.
    let effects = s.app.step(Message::Hide);
    assert_eq!(effects.len(), 1);
    assert_eq!(s.app.working, Some(Tab::Hide));
    assert!(
        s.app.step(Message::Hide).is_empty(),
        "a second Hide is ignored"
    );
    assert!(s.app.step(Message::Reveal).is_empty(), "so is a Reveal");
    for effect in effects {
        if let Effect::Job(job) = effect {
            let done = job.run();
            s.send(done);
        }
    }
    assert!(s.app.working.is_none());
    assert_eq!(s.hide_lines().0, Tone::Good);
}

#[test]
fn the_system_theme_follows_the_os_appearance() {
    let mut app = App::new(Box::new(Script::default()), None);
    assert_eq!(app.palette().bg, rime::theme::MACOS_LIGHT.bg);
    app.step(Message::SystemAppearance(true));
    assert_eq!(app.palette().bg, rime::theme::MACOS_DARK.bg);
    assert_eq!(app.palette().accent, rime::theme::MACOS_DARK.accent);
    app.step(Message::SystemAppearance(false));
    assert_eq!(app.palette().bg, rime::theme::MACOS_LIGHT.bg);

    // A theme picked by name is not moved by the OS.
    app.step(Message::Theme("Nord"));
    app.step(Message::SystemAppearance(true));
    assert_eq!(app.palette().bg, rime::theme::NORD.bg);

    // The picker offers System first, then everything rime ships.
    let names = katydid_gui::app::theme_names();
    assert_eq!(names[0], "System");
    assert!(
        names.contains(&"macOS Light")
            && names.contains(&"macOS Dark")
            && names.contains(&"Dracula")
    );
    assert_eq!(names.len(), rime::theme::builtin_themes().len() + 1);
}

#[test]
fn the_native_material_is_requested_once_the_window_opens_and_used_only_by_the_system_theme() {
    let mut app = App::new(Box::new(Script::default()), None);
    assert!(
        !app.translucent(),
        "opaque until the platform says the material is in place"
    );

    let id = iced::window::Id::unique();
    let effects = app.step(Message::WindowOpened(id));
    assert!(matches!(effects.as_slice(), [Effect::ApplyMaterial(got)] if *got == id));

    // The platform declined (or this is not macOS): stay opaque.
    app.step(Message::Material(false));
    assert!(!app.translucent());

    app.step(Message::Material(true));
    assert!(app.translucent(), "System theme over the material");
    // A named theme paints its own background; it must not sit on a pane
    // whose light or dark tone it does not control.
    app.step(Message::Theme("Dracula"));
    assert!(!app.translucent());
    app.step(Message::Theme("System"));
    assert!(app.translucent());
}

#[test]
fn the_header_drags_the_window_once_there_is_one() {
    let mut app = App::new(Box::new(Script::default()), None);
    assert!(
        app.step(Message::DragWindow).is_empty(),
        "no window yet, nothing to drag"
    );
    let id = iced::window::Id::unique();
    app.step(Message::WindowOpened(id));
    let effects = app.step(Message::DragWindow);
    assert!(matches!(effects.as_slice(), [Effect::DragWindow(got)] if *got == id));
}

#[test]
fn the_unified_title_bar_header_still_works_as_a_header() {
    // With the title bar folded into the header, its controls must keep
    // taking their own clicks rather than starting a drag.
    let mut s = Session::new();
    s.app.unified_title_bar = true;
    click(&mut s, "Reveal");
    assert_eq!(s.app.tab, Tab::Reveal);
    s.app.unified_title_bar = false;
    click(&mut s, "Hide");
    assert_eq!(s.app.tab, Tab::Hide);
    for unified in [true, false] {
        s.app.unified_title_bar = unified;
        assert!(
            shows(&s, "katydid") && shows(&s, "Reveal"),
            "unified={unified}"
        );
    }
}

#[test]
fn the_note_type_is_shown_before_hiding_and_after_revealing() {
    let mut s = Session::new();
    s.pick_cover();
    s.send(Message::Cipher(Cipher::None));
    assert!(s.app.detected_type().is_none(), "nothing typed yet");

    s.type_note("meet at noon");
    assert_eq!(s.app.detected_type().unwrap().mime(), "text/plain");
    assert!(shows(&s, "Detected: plain text"));

    // It follows the text as it changes.
    s.send(Message::NoteEdit(text_editor::Action::SelectAll));
    s.type_note(r#"{"to":"oak","at":12}"#);
    assert_eq!(s.app.detected_type().unwrap().mime(), "application/json");
    assert!(shows(&s, "Detected: JSON"));

    s.hide_ok();
    let (_, lines) = s.hide_lines();
    assert!(
        lines[2].starts_with("Note: JSON (application/json), 20 bytes"),
        "{lines:?}"
    );

    s.send(Message::Image(
        s.path("cover-copy.png").display().to_string(),
    ));
    s.send(Message::Reveal);
    assert_eq!(
        s.app.revealed.as_ref().unwrap().media_type.mime(),
        "application/json"
    );
    assert!(
        s.reveal_lines().1[1].starts_with("JSON (application/json), "),
        "{:?}",
        s.reveal_lines()
    );
    // The Save dialog offers a name with the type's extension.
    s.dialogs.cancel();
    s.send(Message::SaveNote);
    assert_eq!(
        s.dialogs.asked.borrow().last().unwrap().1,
        Some(s.path("note.json"))
    );

    // A file is typed by a job, from its signature.
    s.send(Message::NoteInput(NoteInput::File));
    s.send(Message::NoteFile(s.path("cover.png").display().to_string()));
    assert_eq!(s.app.detected_type().unwrap().mime(), "image/png");
    assert!(shows(&s, "Detected: PNG image"));
}

#[test]
fn a_note_is_removed_to_a_copy_or_over_the_original() {
    let mut s = Session::new();
    s.pick_cover();
    s.type_note("to be removed");
    s.app.hide_password.push_str("pw");
    s.hide_ok();
    let stego = s.path("cover-copy.png");
    let original = std::fs::read(&stego).unwrap();
    let remove_lines = |s: &Session| {
        let f = s.app.remove_feedback.as_ref().expect("remove feedback");
        (f.tone, f.lines.clone())
    };

    s.send(Message::Tab(Tab::Remove));
    s.send(Message::Remove);
    assert_eq!(
        remove_lines(&s),
        (
            Tone::Bad,
            vec!["Choose an image to remove the note from.".to_string()]
        )
    );

    s.dialogs.answer(&stego);
    s.send(Message::BrowseRemoveImage);
    assert!(
        s.app.remove_preview.is_some(),
        "the image is shown once chosen"
    );

    // The wrong password touches nothing.
    s.app.remove_password.push_str("wrong");
    s.send(Message::Remove);
    assert_eq!(remove_lines(&s).0, Tone::Bad);
    assert_eq!(std::fs::read(&stego).unwrap(), original);
    assert!(!s.path("cover-copy-clean.png").exists());

    // A copy, under the default name: the original keeps its note.
    s.app.remove_password.clear();
    s.app.remove_password.push_str("pw");
    s.send(Message::Remove);
    let (tone, lines) = remove_lines(&s);
    assert_eq!(tone, Tone::Good, "{lines:?}");
    assert!(
        lines[0].starts_with("Removed the note; saved a clean copy to"),
        "{lines:?}"
    );
    assert_eq!(lines[1], "It was hidden in: Lossless (pixel LSB)");
    assert_eq!(std::fs::read(&stego).unwrap(), original);
    let clean = katydid_fixtures::decode_as(
        &s.path("cover-copy-clean.png"),
        katydid_fixtures::ImageFormat::Png,
        katydid_fixtures::COVER_SIZE,
    );
    let cover = katydid_fixtures::pixels(
        katydid_fixtures::COVER_SIZE.0,
        katydid_fixtures::COVER_SIZE.1,
    );
    assert!(katydid_fixtures::max_difference(&cover, &clean) <= 1);

    // Again: the copy exists now. The switch, or a path the Save dialog
    // confirmed, allows replacing it.
    s.send(Message::Remove);
    assert!(
        remove_lines(&s).1[0].contains("already exists"),
        "{:?}",
        remove_lines(&s)
    );
    s.dialogs.answer(s.path("cover-copy-clean.png"));
    s.send(Message::BrowseRemoveOutput);
    s.send(Message::Remove);
    assert_eq!(remove_lines(&s).0, Tone::Good);

    // Over the original: replaced, and the preview reloads from disk.
    s.send(Message::RemoveInPlace(true));
    s.send(Message::Remove);
    let (tone, lines) = remove_lines(&s);
    assert_eq!(tone, Tone::Good, "{lines:?}");
    assert!(lines[0].starts_with("Removed the note from"), "{lines:?}");
    assert_ne!(std::fs::read(&stego).unwrap(), original);
    assert!(s.app.remove_preview.is_some());
    assert!(s.app.working.is_none());

    // Nothing left to reveal, or to remove.
    s.send(Message::Image(stego.display().to_string()));
    s.app.reveal_password.push_str("pw");
    s.send(Message::Reveal);
    assert!(s.app.revealed.is_none());
    s.send(Message::Remove);
    assert!(remove_lines(&s).1[0].contains("no hidden note found"));
}

#[test]
fn the_remove_tab_is_reachable_and_its_form_follows_the_destination() {
    let mut s = Session::new();
    click(&mut s, "Remove");
    assert_eq!(s.app.tab, Tab::Remove);
    for label in [
        "Image",
        "Write the clean image",
        "As a new image",
        "Over the original",
        "Save as",
        "Remove note",
    ] {
        assert!(shows(&s, label), "missing {label:?}");
    }
    click(&mut s, "Over the original");
    assert!(s.app.remove_in_place);
    assert!(
        !shows(&s, "Save as") && !shows(&s, "Replace existing file"),
        "no copy, so no copy fields"
    );
    assert!(shows(
        &s,
        "The original file is replaced. It is written whole or not at all, but there is no undo."
    ));
    // The real button, with nothing filled in, gives the real complaint.
    click(&mut s, "Remove note");
    assert!(shows(&s, "Choose an image to remove the note from."));
    click(&mut s, "As a new image");
    assert!(!s.app.remove_in_place && shows(&s, "Save as"));
}

#[test]
fn a_dropped_image_is_ready_on_all_three_tabs() {
    let mut s = Session::new();
    // Make an image worth dropping: one with a note in it.
    s.pick_cover();
    s.type_note("dropped in");
    s.app.hide_password.push_str("pw");
    s.hide_ok();
    let stego = s.path("cover-copy.png");

    let mut s2 = Session::new();
    assert!(shows(
        &s2,
        "Choose a cover image, or drop one on the window"
    ));
    // While a file is over the window the status bar says what a drop does.
    s2.send(Message::FileHovered);
    assert!(s2.app.drop_hover && shows(&s2, "Drop the image to use it on every tab"));
    s2.send(Message::FileHoverEnded);
    assert!(!s2.app.drop_hover && shows(&s2, "Ready"));

    s2.send(Message::FileHovered);
    s2.send(Message::FileDropped(stego.clone()));
    assert!(!s2.app.drop_hover);
    let dropped = stego.display().to_string();
    assert_eq!(s2.app.cover, dropped);
    assert_eq!(s2.app.image, dropped);
    assert_eq!(s2.app.remove_image, dropped);
    // Decoded once per tab, and shown on each.
    assert!(s2.app.cover_preview.is_some());
    assert!(s2.app.image_preview.is_some());
    assert!(s2.app.remove_preview.is_some());
    assert!(s2.app.working.is_none());

    // It is usable as it lies: reveal it, hide in it again, remove from it.
    s2.send(Message::Tab(Tab::Reveal));
    s2.app.reveal_password.push_str("pw");
    s2.send(Message::Reveal);
    assert_eq!(
        s2.app.revealed.as_ref().unwrap().note.as_text(),
        Some("dropped in")
    );

    s2.send(Message::Tab(Tab::Hide));
    s2.type_note("a second note");
    s2.app.hide_password.push_str("pw");
    s2.hide_ok();
    assert_ne!(s2.app.output, dropped, "the cover is never the output");

    s2.send(Message::Tab(Tab::Remove));
    s2.app.remove_password.push_str("pw");
    s2.send(Message::RemoveInPlace(true));
    s2.send(Message::Remove);
    assert_eq!(s2.app.remove_feedback.as_ref().unwrap().tone, Tone::Good);

    // A second drop replaces the first, and clears what belonged to it.
    s2.send(Message::FileDropped(s.path("cover.png")));
    assert_eq!(s2.app.image, s.path("cover.png").display().to_string());
    assert!(s2.app.revealed.is_none() && s2.app.remove_feedback.is_none());

    // Something that is not an image is refused on the spot, not later.
    let text = s.path("notes.txt");
    std::fs::write(&text, "not a picture").unwrap();
    s2.send(Message::FileDropped(text));
    assert!(s2.app.cover_preview.is_none() && s2.app.image_preview.is_none());
    assert_eq!(
        s2.app.hide_feedback.as_ref().map(|f| f.tone),
        Some(Tone::Bad)
    );
    // A folder is ignored without complaint.
    s2.send(Message::FileDropped(s.path("")));
    assert!(s2.app.cover_preview.is_none());
}

#[test]
fn the_reveal_tab_says_what_an_image_gives_away_before_any_password() {
    use katydid_core::Probe;
    let mut s = Session::new();
    let probe = |s: &Session| s.app.image_preview.as_ref().and_then(|p| p.probe);

    // A clean image: nothing shows, and the text does not overclaim.
    s.send(Message::Tab(Tab::Reveal));
    s.send(Message::Image(s.path("cover.png").display().to_string()));
    assert_eq!(probe(&s), Some(Probe::NoSign));
    assert!(shows(&s, "Nothing shows"));
    assert!(shows(&s, "No sign of a note without a password. One hidden in the pixels only shows itself to the right password."));

    // A note in the container under a password: something is there.
    s.send(Message::Tab(Tab::Hide));
    s.pick_cover();
    s.type_note("in the container");
    s.app.hide_password.push_str("pw");
    s.send(Message::Mode(Mode::Meta));
    s.hide_ok();
    let locked = s.app.output.clone();
    s.send(Message::Tab(Tab::Reveal));
    s.send(Message::Image(locked));
    assert_eq!(probe(&s), Some(Probe::Attached));
    assert!(shows(&s, "Something is here"));
    // Revealing it replaces the hint with what was found.
    s.app.reveal_password.push_str("pw");
    s.send(Message::Reveal);
    assert!(s.app.revealed.is_some());
    assert!(!shows(&s, "Something is here"));

    // A note hidden with no password: it says so, and Reveal reads it.
    s.send(Message::Tab(Tab::Hide));
    s.send(Message::Cipher(Cipher::None));
    s.app.hide_password.clear();
    s.send(Message::Mode(Mode::Lsb));
    s.send(Message::Replace);
    s.hide_ok();
    let open = s.app.output.clone();
    s.send(Message::Tab(Tab::Reveal));
    s.send(Message::Image(open));
    assert_eq!(probe(&s), Some(Probe::OpenNote(Mode::Lsb)));
    assert!(shows(&s, "A note is here"));
    s.app.reveal_password.clear();
    s.send(Message::Reveal);
    assert_eq!(
        s.app.revealed.as_ref().unwrap().note.as_text(),
        Some("in the container")
    );

    // The other tabs do not probe: only Reveal asks the question.
    assert!(s
        .app
        .cover_preview
        .as_ref()
        .is_some_and(|p| p.probe.is_none()));
}

#[test]
fn the_output_format_follows_the_cover_until_the_user_chooses() {
    let mut s = Session::new();
    assert_eq!(s.app.format, Format::WebP, "nothing chosen yet");
    // A PNG cover: PNG out, under a name that is not the cover's.
    s.pick_cover();
    assert_eq!((s.app.format, s.app.mode), (Format::Png, Mode::Lsb));
    assert_eq!(s.app.output, s.path("cover-copy.png").display().to_string());
    // A JPEG cover: JPEG out, and the mode moves to one JPEG has.
    s.send(Message::Cover("pics/photo.jpg".into()));
    assert_eq!((s.app.format, s.app.mode), (Format::Jpeg, Mode::Robust));
    assert_eq!(s.app.output, "pics/photo-copy.jpg");
    // A cover katydid cannot write as: the default format.
    s.send(Message::Cover("pics/photo.gif".into()));
    assert_eq!(s.app.format, Format::WebP);
    assert_eq!(s.app.output, "pics/photo.webp");

    // Once the user picks a format, it stays picked whatever is opened.
    s.send(Message::Format(Format::Avif));
    s.send(Message::Cover("pics/other.png".into()));
    assert_eq!(s.app.format, Format::Avif);
    assert_eq!(s.app.output, "pics/other.avif");
    // And a dropped image follows the same rule.
    let mut fresh = Session::new();
    fresh.send(Message::FileDropped(fresh.path("cover.png")));
    assert_eq!(fresh.app.format, Format::Png);
}

#[test]
fn the_theme_is_remembered() {
    let dir = katydid_fixtures::tempdir().unwrap();
    let file = dir.path().join("nested").join("theme");
    let mut app = App::new(Box::new(Script::default()), Some(file.clone()));
    assert_eq!(app.theme_name, "System");
    let before = app.palette().bg;
    app.step(Message::Theme("Dracula"));
    assert_ne!(app.palette().bg, before);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "Dracula");

    assert_eq!(
        App::new(Box::new(Script::default()), Some(file.clone())).theme_name,
        "Dracula"
    );
    app.step(Message::Theme("System"));
    assert_eq!(
        App::new(Box::new(Script::default()), Some(file.clone())).theme_name,
        "System",
        "System is a saved choice too"
    );
    std::fs::write(&file, "Hot Dog Stand\n").unwrap();
    assert_eq!(
        App::new(Box::new(Script::default()), Some(file)).theme_name,
        "System",
        "an unknown name falls back"
    );
}

#[test]
fn numbers_are_grouped() {
    for (n, s) in [
        (0, "0"),
        (999, "999"),
        (1000, "1,000"),
        (28800, "28,800"),
        (1234567, "1,234,567"),
    ] {
        assert_eq!(view::grouped(n), s);
    }
}

// --- the real widget tree ---------------------------------------------------

/// Click the widget showing `label` and apply whatever it emits.
fn click(s: &mut Session, label: &str) {
    let messages: Vec<Message> = {
        let mut ui = iced_test::simulator(view::view(&s.app));
        ui.click(label)
            .unwrap_or_else(|e| panic!("could not click {label:?}: {e:?}"));
        ui.into_messages().collect()
    };
    assert!(!messages.is_empty(), "{label:?} emitted nothing");
    for message in messages {
        s.send(message);
    }
}

fn shows(s: &Session, label: &str) -> bool {
    iced_test::simulator(view::view(&s.app)).find(label).is_ok()
}

#[test]
fn the_window_shows_the_form_and_its_buttons_work() {
    let mut s = Session::new();
    for label in [
        "katydid",
        "Cover image",
        "Note",
        "Output format",
        "Mode",
        "Cipher",
        "Argon2id cost",
        "Password",
        "Save as",
        "Hide note",
        "Bits per sample",
        "Ready",
    ] {
        assert!(shows(&s, label), "missing {label:?}");
    }
    assert!(!shows(&s, "Quality") && !shows(&s, "Strength"));

    // Clicking the real button with an empty form shows the real complaint.
    click(&mut s, "Hide note");
    assert!(shows(&s, "Choose a cover image."));

    pick(&mut s, "Output format", 1);
    assert_eq!((s.app.format, s.app.mode), (Format::Avif, Mode::Robust));
    assert!(shows(&s, "Quality") && shows(&s, "Strength") && !shows(&s, "Bits per sample"));
    click(&mut s, "+");
    assert_eq!(s.app.strength, 2);

    click(&mut s, "File");
    assert_eq!(s.app.note_input, NoteInput::File);

    click(&mut s, "Reveal");
    assert_eq!(s.app.tab, Tab::Reveal);
    for label in [
        "Image",
        "Reveal note",
        "The mode, cipher and Argon2id cost are detected from the image.",
    ] {
        assert!(shows(&s, label), "missing {label:?}");
    }
    click(&mut s, "Reveal note");
    assert!(shows(&s, "Choose an image to read."));
}

#[test]
fn browse_buttons_open_dialogs_and_a_session_runs_through_real_clicks() {
    let mut s = Session::new();
    s.dialogs.answer(s.path("cover.png"));
    click(&mut s, "Browse\u{2026}");
    assert!(s.app.cover_preview.is_some());
    assert!(shows(&s, "320 \u{00d7} 240") && shows(&s, "PNG"));
    assert!(
        shows(&s, "about 73 of 28,800 bytes"),
        "the meter reads the estimate against capacity"
    );

    s.type_note("clicked into place");
    s.app.hide_password.push_str("pw");
    click(&mut s, "Hide note");
    assert_eq!(s.hide_lines().0, Tone::Good, "{:?}", s.hide_lines());
    assert!(shows(
        &s,
        "Used 91 of 28800 bytes (Lossless (pixel LSB), AES-256-GCM (standard))"
    ));

    click(&mut s, "Reveal");
    s.dialogs.answer(s.path("cover-copy.png"));
    click(&mut s, "Browse\u{2026}");
    s.app.reveal_password.push_str("pw");
    click(&mut s, "Reveal note");
    assert!(
        shows(&s, "clicked into place"),
        "the revealed text is on screen"
    );
    click(&mut s, "Copy");
    assert_eq!(s.copied, ["clicked into place"]);
}

#[test]
fn typed_text_is_measured_every_few_keys_and_every_key_near_full() {
    let mut s = Session::new();
    s.pick_cover();
    let prose = "It was the best of times, it was the worst of times. ".repeat(40);
    s.type_note(&prose);
    let (_, _, measured) = s.app.packing().expect("a paste is measured at once");

    let key = |s: &mut Session, c: char| {
        s.send(Message::NoteEdit(text_editor::Action::Edit(
            text_editor::Edit::Insert(c),
        )))
    };
    // Between measurements what was typed is added to the last measurement.
    for (n, c) in "abc".chars().enumerate() {
        key(&mut s, c);
        let (_, raw, packed) = s.app.packing().unwrap();
        assert_eq!(raw, prose.len() as u64 + n as u64 + 1);
        assert_eq!(packed, measured + n as u64 + 1, "carried forward");
    }
    // Moving the caret changes nothing and costs nothing.
    s.send(Message::NoteEdit(text_editor::Action::Move(
        text_editor::Motion::End,
    )));
    assert_eq!(s.app.packing().unwrap().2, measured + 3);
    // The eighth edit measures again, exactly what hiding would store.
    for c in "defgh".chars() {
        key(&mut s, c);
    }
    let text = format!("{prose}abcdefgh");
    let exact = katydid_core::compress::packed_len(text.as_bytes(), Compression::Default).1;
    let (_, raw, packed) = s.app.packing().unwrap();
    assert_eq!(raw, text.len() as u64);
    assert_eq!(packed, exact as u64);

    // Near the capacity every key is measured: hex compresses to about
    // half, so this lands a little under the cover's 28,800 bytes.
    let hex: String = katydid_fixtures::noise(28_640)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    s.send(Message::NoteEdit(text_editor::Action::SelectAll));
    s.type_note(&hex);
    let capacity = s.app.capacity().unwrap() as u64;
    let near = s.app.estimated_bytes();
    assert!(
        near < capacity && near + 1024 >= capacity,
        "{near} of {capacity}"
    );
    key(&mut s, 'z');
    let text = format!("{hex}z");
    let exact = katydid_core::compress::packed_len(text.as_bytes(), Compression::Default).1;
    assert_eq!(s.app.packing().unwrap().2, exact as u64);
}

#[test]
fn an_overfull_note_turns_the_meter_into_a_warning() {
    let mut s = Session::new();
    s.pick_cover();
    // Thirty thousand of one letter compress to almost nothing: the meter
    // must not cry wolf over a note that will fit.
    s.type_note(&"x".repeat(30_000));
    assert!(s.app.estimated_bytes() < 200, "{}", s.app.estimated_bytes());
    let (used, raw, packed) = s.app.packing().unwrap();
    assert_eq!(raw, 30_000);
    assert!(packed < 100, "{packed}");
    // The form says what will happen, next to the control that decides it.
    assert!(shows(
        &s,
        &format!("30,000 bytes, {} after {used}", view::grouped(packed))
    ));

    // With compression off the same note really is too big, and says so.
    s.send(Message::Compression(Compression::None));
    assert!(shows(&s, "about 30,073 of 28,800 bytes (1,273 too many)"));
    assert!(shows(&s, "30,000 bytes, stored uncompressed"));
    s.send(Message::Mode(Mode::Meta));
    assert!(shows(
        &s,
        "About 30,073 bytes. Container mode has no size limit."
    ));
}

#[test]
fn every_theme_and_state_builds_and_renders() {
    let mut s = Session::new();
    s.pick_cover();
    s.type_note("render me");
    s.app.hide_password.push_str("pw");
    s.hide_ok();
    s.send(Message::Image(
        s.path("cover-copy.png").display().to_string(),
    ));
    s.app.reveal_password.push_str("pw");
    s.send(Message::Reveal);
    for (name, palette, _) in rime::theme::builtin_themes() {
        s.send(Message::Theme(name));
        for tab in [Tab::Hide, Tab::Reveal] {
            s.send(Message::Tab(tab));
            let mut ui = iced_test::simulator(view::view(&s.app));
            let snapshot = ui.snapshot(&palette.iced_theme(*name));
            assert!(snapshot.is_ok(), "{name} {tab:?} failed to render");
        }
    }
    if let Ok(path) = std::env::var("KATYDID_TEST_SNAPSHOT") {
        s.send(Message::Tab(Tab::Hide));
        let mut ui = iced_test::simulator(view::view(&s.app));
        let _ = ui
            .snapshot(&s.app.palette().iced_theme(s.app.theme_name))
            .unwrap()
            .matches_image(path);
    }
}

// --- real input: typing and dropdowns ----------------------------------------
//
// Everything above sets fields by message. These drive the same widgets the
// way a person does: click a field and type, open a dropdown and click an
// option. Fields are found by the label above them, so the tests follow the
// form if it is rearranged.

use iced::{Point, Rectangle, Size};
use iced_test::selector::Candidate;
use iced_test::Simulator;

/// Tall enough that the whole form is on screen without scrolling.
const WINDOW: Size = Size::new(1080.0, 1500.0);

type Ui<'a> = Simulator<'a, Message>;

fn ui(app: &App) -> Ui<'_> {
    Simulator::with_size(iced::Settings::default(), WINDOW, view::view(app))
}

/// The kinds of control a label can sit above.
#[derive(Clone, Copy, PartialEq)]
enum Control {
    /// A single-line text input.
    TextInput,
    /// The note editor or the password field.
    Focusable,
    /// A dropdown.
    Select,
}

/// The bounds of the `control` under the text `label`.
fn control_below(ui: &mut Ui<'_>, label: &str, control: Control) -> Rectangle {
    let label_bounds = ui
        .find(label)
        .unwrap_or_else(|e| panic!("no label {label:?}: {e:?}"))
        .bounds();
    let below = move |bounds: Rectangle| {
        // Same left edge as the label and starting underneath it, within a
        // row's height. "Underneath" matters: rows and columns are containers
        // too, and the column holding the label and its control starts *at*
        // the label.
        (bounds.x - label_bounds.x).abs() < 2.0
            && bounds.y >= label_bounds.y + label_bounds.height
            && bounds.y <= label_bounds.y + label_bounds.height + 48.0
    };
    ui.find(
        move |candidate: Candidate<'_>| match (control, &candidate) {
            (Control::TextInput, Candidate::TextInput { bounds, .. }) if below(*bounds) => {
                Some(*bounds)
            }
            (Control::Focusable, Candidate::Focusable { bounds, .. }) if below(*bounds) => {
                Some(*bounds)
            }
            // A dropdown shows up as its cap's container: one row high.
            (Control::Select, Candidate::Container { bounds, .. })
                if below(*bounds) && bounds.height < 60.0 =>
            {
                Some(*bounds)
            }
            _ => None,
        },
    )
    .unwrap_or_else(|e| panic!("no control under {label:?}: {e:?}"))
}

fn click_at(ui: &mut Ui<'_>, point: Point) {
    ui.point_at(point);
    // Move, then click, as a real pointer does. A dropdown's menu selects the
    // option the pointer last moved over, so a bare click would pick nothing.
    let moved = iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: point });
    let _ = ui.simulate(std::iter::once(moved).chain(iced_test::simulator::click()));
}

fn drain(s: &mut Session, messages: Vec<Message>) {
    for message in messages {
        s.send(message);
    }
}

/// Click the text input under `label` and type `text`, one key at a time.
///
/// A text input reports each edit as "the whole new value", computed from
/// the value it was built with. So after every key the app must take the
/// message and the view be rebuilt, exactly as the real event loop does;
/// typing a whole word into one stale view would report only its last letter.
fn type_into(s: &mut Session, label: &str, text: &str) {
    for c in text.chars() {
        let messages: Vec<Message> = {
            let mut ui = ui(&s.app);
            let field = control_below(&mut ui, label, Control::TextInput);
            // Click to focus, then End: a click lands the caret wherever it
            // falls in the text, which for a path longer than the field is
            // somewhere in the middle.
            click_at(&mut ui, field.center());
            ui.tap_key(iced::keyboard::key::Named::End);
            ui.typewrite(&c.to_string());
            ui.into_messages().collect()
        };
        assert!(
            !messages.is_empty(),
            "typing {c:?} into {label:?} did nothing"
        );
        drain(s, messages);
    }
}

/// Click the editor or password field under `label` and type `text`.
/// These keep their own state between keys, so one pass is enough.
fn type_focusable(s: &mut Session, label: &str, text: &str) {
    let messages: Vec<Message> = {
        let mut ui = ui(&s.app);
        let field = control_below(&mut ui, label, Control::Focusable);
        click_at(&mut ui, field.center());
        ui.typewrite(text);
        ui.into_messages().collect()
    };
    assert!(!messages.is_empty(), "typing into {label:?} did nothing");
    drain(s, messages);
}

/// Open the dropdown under `label` and click its `index`-th option.
fn pick(s: &mut Session, label: &str, index: usize) {
    let messages: Vec<Message> = {
        let mut ui = ui(&s.app);
        let field = control_below(&mut ui, label, Control::Select);
        click_at(&mut ui, field.center());
        // The menu opens under the field, each option one field-height tall.
        let option = Point::new(
            field.x + 30.0,
            field.y + field.height * (index as f32 + 1.5),
        );
        click_at(&mut ui, option);
        ui.into_messages().collect()
    };
    assert!(
        !messages.is_empty(),
        "picking option {index} of {label:?} did nothing"
    );
    drain(s, messages);
}

#[test]
fn typing_into_a_path_field_edits_it_key_by_key() {
    let mut s = Session::new();
    type_into(&mut s, "Cover image", "abc");
    assert_eq!(s.app.cover, "abc");
    type_into(&mut s, "Cover image", "/d.png");
    assert_eq!(s.app.cover, "abc/d.png", "typing appends at the caret");
    // The output is suggested from what was typed.
    assert_eq!(s.app.output, "abc/d-copy.png");
    type_into(&mut s, "Save as", "x");
    assert!(s.app.output.ends_with('x'), "{}", s.app.output);
}

#[test]
fn typing_into_the_note_editor_and_the_password_field() {
    let mut s = Session::new();
    type_focusable(&mut s, "Note", "meet at noon");
    assert_eq!(s.app.note_text.text().trim_end(), "meet at noon");
    assert_eq!(s.app.detected_type().unwrap().mime(), "text/plain");

    assert!(s.app.hide_password.is_empty());
    type_focusable(&mut s, "Password", "hunter2");
    assert_eq!(s.app.hide_password.len(), 7);
    s.app
        .hide_password
        .with_bytes(|bytes| assert_eq!(bytes, b"hunter2"));
    // And it is never on screen.
    assert!(!shows(&s, "hunter2"));
}

#[test]
fn every_dropdown_opens_and_selects_by_clicking() {
    let mut s = Session::new();

    assert_eq!(s.app.cipher, Cipher::Aes256Gcm);
    for (index, cipher) in Cipher::ALL.into_iter().enumerate() {
        pick(&mut s, "Cipher", index);
        assert_eq!(s.app.cipher, cipher, "option {index}");
    }
    pick(&mut s, "Cipher", 1);

    for (index, compression) in Compression::ALL.into_iter().enumerate() {
        pick(&mut s, "Compression", index);
        assert_eq!(s.app.compression, compression, "option {index}");
    }

    for index in [2, 0, 1] {
        pick(&mut s, "Argon2id cost", index);
        assert_eq!(s.app.cost, CostChoice(index));
    }

    // The mode list is only the modes the format supports.
    pick(&mut s, "Mode", 1);
    assert_eq!(s.app.mode, Mode::Robust);
    pick(&mut s, "Mode", 2);
    assert_eq!(s.app.mode, Mode::Meta);
    pick(&mut s, "Output format", 1);
    pick(&mut s, "Mode", 0);
    assert_eq!(
        s.app.mode,
        Mode::Robust,
        "AVIF's first mode is the lossy one"
    );
}

#[test]
fn a_whole_session_by_typing_clicking_and_picking() {
    let mut s = Session::new();
    // A short relative path keeps the typing brief; run from the fixture dir.
    let cover = s.path("cover.png").display().to_string();

    type_into(&mut s, "Cover image", &cover);
    assert!(
        s.app.cover_preview.is_some(),
        "the preview loads once the typed path names a file"
    );
    type_focusable(&mut s, "Note", r#"{"to":"oak","at":12}"#);
    pick(&mut s, "Compression", 4);
    assert_eq!(s.app.compression, Compression::Brotli);
    pick(&mut s, "Argon2id cost", 0);
    type_focusable(&mut s, "Password", "pw");
    click(&mut s, "Hide note");
    let (tone, lines) = s.hide_lines();
    assert_eq!(tone, Tone::Good, "{lines:?}");
    assert!(
        lines[2].starts_with("Note: JSON (application/json), 20 bytes"),
        "{lines:?}"
    );
    assert!(lines[2].contains("Brotli"), "{lines:?}");

    click(&mut s, "Reveal");
    let image = s.path("cover-copy.png").display().to_string();
    type_into(&mut s, "Image", &image);
    assert!(s.app.image_preview.is_some());
    // The reveal form has its own password field, under a longer label.
    type_focusable(&mut s, "Password (leave empty if the note has none)", "pw");
    click(&mut s, "Reveal note");
    let found = s.app.revealed.as_ref().expect("the note is found");
    assert_eq!(found.note.as_text(), Some(r#"{"to":"oak","at":12}"#));
    assert_eq!(found.compression, Compression::Brotli);
    assert!(shows(&s, r#"{"to":"oak","at":12}"#));
}
