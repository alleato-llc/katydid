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
use katydid_gui::look::Look;
use katydid_gui::{view, App, Dialogs, Effect, Message, Tab, WindowAction};
use rime::testing::Harness;
use rime::theme::{Accent, Appearance};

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
                    Effect::Shot(_)
                    | Effect::ApplyMaterial(..)
                    | Effect::MaterialAppearance(..)
                    | Effect::Window(..) => {}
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
    assert_eq!(
        (app.appearance, app.accent),
        (Appearance::System, Accent::Blue),
        "follows the OS, in macOS's own blue, by default"
    );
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
fn the_system_appearance_follows_the_os_and_a_chosen_one_does_not() {
    let mut app = App::new(Box::new(Script::default()), None);
    assert_eq!(app.palette().bg, rime::theme::MACOS_LIGHT.bg);
    app.step(Message::SystemAppearance(true));
    assert_eq!(app.palette().bg, rime::theme::MACOS_DARK.bg);
    app.step(Message::SystemAppearance(false));
    assert_eq!(app.palette().bg, rime::theme::MACOS_LIGHT.bg);

    // A chosen appearance is not moved by the OS.
    app.step(Message::Appearance(Appearance::Dark));
    app.step(Message::SystemAppearance(false));
    assert_eq!(app.palette().bg, rime::theme::MACOS_DARK.bg);
    app.step(Message::Appearance(Appearance::Light));
    app.step(Message::SystemAppearance(true));
    assert_eq!(app.palette().bg, rime::theme::MACOS_LIGHT.bg);

    // The picker offers the three appearances and nothing of the catalog.
    assert_eq!(
        katydid_gui::app::appearance_names(),
        ["System", "Light", "Dark"]
    );
}

#[test]
fn the_accent_colours_the_palette_in_either_appearance() {
    let mut app = App::new(Box::new(Script::default()), None);
    assert_eq!(app.palette().accent, Accent::Blue.color(), "macOS's blue");
    for appearance in Appearance::ALL {
        app.step(Message::Appearance(appearance));
        for accent in Accent::ALL {
            app.step(Message::Accent(accent));
            assert_eq!(app.palette().accent, accent.color(), "{accent:?}");
        }
    }
    app.step(Message::Appearance(Appearance::Dark));
    app.step(Message::Accent(Accent::Teal));
    assert_eq!(
        app.palette().bg,
        rime::theme::MACOS_DARK.bg,
        "only the accent moves"
    );
    assert_eq!(katydid_gui::app::accent_names().len(), Accent::ALL.len());
}

#[test]
fn the_material_is_used_in_every_appearance_and_told_which() {
    let mut app = App::new(Box::new(Script::default()), None);
    app.step(Message::Appearance(Appearance::Dark));
    assert!(
        !app.translucent(),
        "opaque until the platform says the material is in place"
    );

    let id = iced::window::Id::unique();
    app.title_bar = true;
    let effects = app.step(Message::WindowOpened(id));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::ApplyMaterial(b, Some(true))] if *b == id
        ),
        "the material opens dark, and the system's buttons stay"
    );

    // The platform declined (or this is not macOS): stay opaque, and leave
    // the material alone.
    app.step(Message::Material(false));
    assert!(!app.translucent());
    assert!(app.step(Message::Appearance(Appearance::Light)).is_empty());

    app.step(Message::Material(true));
    for (appearance, forced) in [
        (Appearance::Light, Some(false)),
        (Appearance::Dark, Some(true)),
        (Appearance::System, None),
    ] {
        let effects = app.step(Message::Appearance(appearance));
        assert!(app.translucent(), "{appearance:?} over the material");
        assert!(
            matches!(effects.as_slice(), [Effect::MaterialAppearance(got, f)] if *got == id && *f == forced),
            "{appearance:?} tells the material {forced:?}"
        );
    }
    assert!(app.step(Message::Accent(Accent::Red)).is_empty());

    // Without a drawn title bar the system's buttons stay.
    let mut plain = App::new(Box::new(Script::default()), None);
    plain.title_bar = false;
    let effects = plain.step(Message::WindowOpened(id));
    assert!(matches!(
        effects.as_slice(),
        [Effect::ApplyMaterial(_, None)]
    ));
}

#[test]
fn the_title_bar_drives_the_window_once_there_is_one() {
    let mut app = App::new(Box::new(Script::default()), None);
    assert!(
        app.step(Message::Window(WindowAction::Drag)).is_empty(),
        "no window yet, nothing to drag"
    );
    let id = iced::window::Id::unique();
    app.step(Message::WindowOpened(id));
    for action in [
        WindowAction::Drag,
        WindowAction::Close,
        WindowAction::Minimize,
        WindowAction::Zoom,
    ] {
        let effects = app.step(Message::Window(action));
        assert!(
            matches!(effects.as_slice(), [Effect::Window(got, a)] if *got == id && *a == action),
            "{action:?}"
        );
    }
}

#[test]
fn the_drawn_title_bar_is_clicked_like_a_title_bar() {
    use rime::widgets::title_bar;
    let mut s = Session::new();
    s.app.title_bar = true;
    let id = iced::window::Id::unique();
    s.app.step(Message::WindowOpened(id));
    let sent = |s: &mut Session, target: &'static str| -> Vec<Effect> {
        let messages: Vec<Message> = {
            let mut ui = s.simulate();
            ui.click(iced::widget::Id::new(target))
                .unwrap_or_else(|e| panic!("no {target}: {e:?}"));
            ui.into_messages().collect()
        };
        messages.into_iter().flat_map(|m| s.app.step(m)).collect()
    };
    let effects = sent(&mut s, title_bar::DRAG);
    assert!(
        matches!(effects.as_slice(), [Effect::Window(_, WindowAction::Drag)]),
        "the bar drags the window"
    );
    // The buttons are the system's own, not drawn.
    for button in [title_bar::CLOSE, title_bar::MINIMIZE, title_bar::ZOOM] {
        assert!(
            s.simulate().find(iced::widget::Id::new(button)).is_err(),
            "{button} drawn"
        );
    }
    // The header's own controls still take their clicks.
    s.click("Reveal");
    assert_eq!(s.app.tab, Tab::Reveal);

    // Where the system's title bar stays, none is drawn.
    s.app.title_bar = false;
    assert!(s
        .simulate()
        .find(iced::widget::Id::new(title_bar::CLOSE))
        .is_err());
    s.click("Hide");
    assert_eq!(s.app.tab, Tab::Hide);
}

#[test]
fn the_note_type_is_shown_before_hiding_and_after_revealing() {
    let mut s = Session::new();
    s.pick_cover();
    s.send(Message::Cipher(Cipher::None));
    assert!(s.app.detected_type().is_none(), "nothing typed yet");

    s.type_note("meet at noon");
    assert_eq!(s.app.detected_type().unwrap().mime(), "text/plain");
    assert!(s.shows("Detected: plain text"));

    // It follows the text as it changes.
    s.send(Message::NoteEdit(text_editor::Action::SelectAll));
    s.type_note(r#"{"to":"oak","at":12}"#);
    assert_eq!(s.app.detected_type().unwrap().mime(), "application/json");
    assert!(s.shows("Detected: JSON"));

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
    assert!(s.shows("Detected: PNG image"));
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
    s.click("Remove");
    assert_eq!(s.app.tab, Tab::Remove);
    for label in [
        "Image",
        "Write the clean image",
        "As a new image",
        "Over the original",
        "Save as",
        "Remove note",
    ] {
        assert!(s.shows(label), "missing {label:?}");
    }
    s.click("Over the original");
    assert!(s.app.remove_in_place);
    assert!(
        !s.shows("Save as") && !s.shows("Replace existing file"),
        "no copy, so no copy fields"
    );
    assert!(s.shows(
        "The original file is replaced. It is written whole or not at all, but there is no undo."
    ));
    // The real button, with nothing filled in, gives the real complaint.
    s.click("Remove note");
    assert!(s.shows("Choose an image to remove the note from."));
    s.click("As a new image");
    assert!(!s.app.remove_in_place && s.shows("Save as"));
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
    assert!(s2.shows("Choose a cover image, or drop one on the window"));
    // While a file is over the window the status bar says what a drop does.
    s2.send(Message::FileHovered);
    assert!(s2.app.drop_hover && s2.shows("Drop the image to use it on every tab"));
    s2.send(Message::FileHoverEnded);
    assert!(!s2.app.drop_hover && s2.shows("Ready"));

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
    assert!(s.shows("Nothing shows"));
    assert!(s.shows("No sign of a note without a password. One hidden in the pixels only shows itself to the right password."));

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
    assert!(s.shows("Something is here"));
    // Revealing it replaces the hint with what was found.
    s.app.reveal_password.push_str("pw");
    s.send(Message::Reveal);
    assert!(s.app.revealed.is_some());
    assert!(!s.shows("Something is here"));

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
    assert!(s.shows("A note is here"));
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
fn the_appearance_and_accent_are_remembered() {
    let dir = katydid_fixtures::tempdir().unwrap();
    let file = dir.path().join("nested").join("theme");
    let open = |file: &Path| {
        let app = App::new(Box::new(Script::default()), Some(file.to_path_buf()));
        (app.appearance, app.accent)
    };
    let mut app = App::new(Box::new(Script::default()), Some(file.clone()));
    assert_eq!(
        (app.appearance, app.accent),
        (Appearance::System, Accent::Blue)
    );
    let before = app.palette();
    app.step(Message::Appearance(Appearance::Dark));
    app.step(Message::Accent(Accent::RoyalPurple));
    assert_ne!(app.palette().bg, before.bg);
    assert_ne!(app.palette().accent, before.accent);
    assert_eq!(open(&file), (Appearance::Dark, Accent::RoyalPurple));

    app.step(Message::Appearance(Appearance::System));
    assert_eq!(
        open(&file),
        (Appearance::System, Accent::RoyalPurple),
        "System is a saved choice too"
    );
    for (text, expected) in [
        ("Hot Dog Stand\n", Look::default()),
        ("", Look::default()),
        (
            "appearance = Sepia\naccent = Teal\n",
            Look {
                appearance: Appearance::System,
                accent: Accent::Teal,
                ..Look::default()
            },
        ),
        (
            "appearance = Light\naccent = Chartreuse\n",
            Look {
                appearance: Appearance::Light,
                accent: Accent::Blue,
                ..Look::default()
            },
        ),
    ] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(
            open(&file),
            (expected.appearance, expected.accent),
            "{text:?} falls back setting by setting"
        );
    }
}

#[test]
fn the_translucency_is_a_setting_that_takes_effect_at_once() {
    let dir = katydid_fixtures::tempdir().unwrap();
    let file = dir.path().join("theme");
    let mut app = App::new(Box::new(Script::default()), Some(file.clone()));
    assert_eq!(app.translucency, None, "the palette's own by default");
    for (appearance, palette) in [
        (Appearance::Dark, rime::theme::MACOS_DARK),
        (Appearance::Light, rime::theme::MACOS_LIGHT),
    ] {
        app.appearance = appearance;
        assert_eq!(app.translucency(), palette.translucency(None));
    }
    app.appearance = Appearance::System;

    let id = iced::window::Id::unique();
    let effects = app.step(Message::WindowOpened(id));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::ApplyMaterial(got, _) if *got == id)),
        "the material is applied once at startup, whatever the setting"
    );
    app.step(Message::Material(true));
    assert!(app.translucent());

    // 0: the window paints its own solid background over the material, at once.
    assert!(app.step(Message::Translucency(0.0)).is_empty());
    assert_eq!(app.translucency, Some(0));
    assert!(!app.translucent());
    let reopened = App::new(Box::new(Script::default()), Some(file.clone()));
    assert_eq!(reopened.translucency, Some(0), "remembered solid");

    // The slider's fraction is kept as a whole percentage, and saved.
    app.step(Message::Translucency(0.454));
    assert_eq!(app.translucency, Some(45));
    assert!(app.translucent());
    assert!((app.translucency() - 0.45).abs() < 1e-6);
    let reopened = App::new(Box::new(Script::default()), Some(file.clone()));
    assert_eq!(reopened.translucency, Some(45), "remembered 45%");
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("translucency = 45"));
    app.step(Message::Translucency(7.0));
    assert_eq!(app.translucency, Some(100), "held to the slider's range");

    // Without the material there is nothing to show through, at any amount.
    let mut bare = App::new(Box::new(Script::default()), None);
    assert!(!bare.translucent());
    bare.step(Message::Material(false));
    assert!(!bare.translucent());
}

#[test]
fn a_saved_switch_from_before_becomes_a_translucency() {
    let dir = katydid_fixtures::tempdir().unwrap();
    let file = dir.path().join("theme");
    for (text, expected) in [
        // The switch off was a solid window; on was the palette's own amount.
        ("translucent = false\n", Some(0)),
        ("appearance = Dark\ntranslucent = true\n", None),
        // The percentage, where there is one, wins over the old switch.
        ("translucent = false\ntranslucency = 30\n", Some(30)),
        ("translucency = 0\ntranslucent = true\n", Some(0)),
        // A file from before either, or a value it cannot read, is the default.
        ("Dracula", None),
        ("appearance = Dark\naccent = Teal\n", None),
        ("appearance = Dark\ntranslucent = maybe\n", None),
        ("translucency = lots\n", None),
        ("translucency = 101\n", None),
        ("translucency = -5\ntranslucent = false\n", None),
    ] {
        std::fs::write(&file, text).unwrap();
        let app = App::new(Box::new(Script::default()), Some(file.clone()));
        assert_eq!(app.translucency, expected, "{text:?}");
    }

    // Saving writes only the new key.
    std::fs::write(&file, "translucent = false\n").unwrap();
    let mut app = App::new(Box::new(Script::default()), Some(file.clone()));
    assert_eq!(app.appearance, Appearance::System);
    app.step(Message::Accent(Accent::Teal));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("translucency = 0") && !text.contains("translucent ="),
        "{text:?}"
    );
}

#[test]
fn the_translucency_slider_sits_beside_the_look_pickers() {
    let mut s = Session::new();
    assert!(s.shows("Translucency"));
    let default = format!("{:.0}%", s.app.translucency() * 100.0);
    assert!(s.shows(&default), "the palette's own amount, {default}");
    s.send(Message::Translucency(0.0));
    assert!(s.shows("0%"));
    s.send(Message::Translucency(0.72));
    assert!(s.shows("72%") && !s.shows(&default));
}

#[test]
fn a_saved_theme_from_before_becomes_the_nearest_appearance() {
    let dir = katydid_fixtures::tempdir().unwrap();
    let file = dir.path().join("theme");
    let mut cases = vec![
        ("System", Appearance::System),
        ("macOS Light", Appearance::Light),
        ("macOS Dark", Appearance::Dark),
        ("Dracula\n", Appearance::Dark),
        ("Solarized Light", Appearance::Light),
        ("GitHub Light", Appearance::Light),
    ];
    for (name, _, dark) in rime::theme::builtin_themes() {
        cases.push((
            name,
            if *dark {
                Appearance::Dark
            } else {
                Appearance::Light
            },
        ));
    }
    for (old, appearance) in cases {
        std::fs::write(&file, old).unwrap();
        let app = App::new(Box::new(Script::default()), Some(file.clone()));
        assert_eq!(
            (app.appearance, app.accent),
            (appearance, Accent::Blue),
            "{old:?}"
        );
    }
    // Choosing anything writes the new form, which reads back. The file
    // last held "macOS Dark".
    let mut app = App::new(Box::new(Script::default()), Some(file.clone()));
    app.step(Message::Accent(Accent::Graphite));
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        Look::parse(&text),
        Look {
            appearance: Appearance::Dark,
            accent: Accent::Graphite,
            translucency: None,
        },
        "{text:?}"
    );
}

// --- the real widget tree ---------------------------------------------------

impl Harness for Session {
    type Message = Message;

    fn view(&self) -> iced::Element<'_, Message> {
        view::view(&self.app)
    }

    fn send(&mut self, message: Message) {
        Session::send(self, message);
    }

    /// Tall enough that the whole form is on screen without scrolling.
    fn size(&self) -> iced::Size {
        iced::Size::new(1080.0, 1500.0)
    }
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
        assert!(s.shows(label), "missing {label:?}");
    }
    assert!(!s.shows("Quality") && !s.shows("Strength"));

    // Clicking the real button with an empty form shows the real complaint.
    s.click("Hide note");
    assert!(s.shows("Choose a cover image."));

    s.pick_under("Output format", 1);
    assert_eq!((s.app.format, s.app.mode), (Format::Avif, Mode::Robust));
    assert!(s.shows("Quality") && s.shows("Strength") && !s.shows("Bits per sample"));
    s.click("+");
    assert_eq!(s.app.strength, 2);

    s.click("File");
    assert_eq!(s.app.note_input, NoteInput::File);

    s.click("Reveal");
    assert_eq!(s.app.tab, Tab::Reveal);
    for label in [
        "Image",
        "Reveal note",
        "The mode, cipher and Argon2id cost are detected from the image.",
    ] {
        assert!(s.shows(label), "missing {label:?}");
    }
    s.click("Reveal note");
    assert!(s.shows("Choose an image to read."));
}

#[test]
fn browse_buttons_open_dialogs_and_a_session_runs_through_real_clicks() {
    let mut s = Session::new();
    s.dialogs.answer(s.path("cover.png"));
    s.click("Browse\u{2026}");
    assert!(s.app.cover_preview.is_some());
    assert!(s.shows("320 \u{00d7} 240") && s.shows("PNG"));
    assert!(
        s.shows("about 73 of 28,800 bytes"),
        "the meter reads the estimate against capacity"
    );

    s.type_note("clicked into place");
    s.app.hide_password.push_str("pw");
    s.click("Hide note");
    assert_eq!(s.hide_lines().0, Tone::Good, "{:?}", s.hide_lines());
    assert!(s.shows("Used 91 of 28800 bytes (Lossless (pixel LSB), AES-256-GCM (standard))"));

    s.click("Reveal");
    s.dialogs.answer(s.path("cover-copy.png"));
    s.click("Browse\u{2026}");
    s.app.reveal_password.push_str("pw");
    s.click("Reveal note");
    assert!(
        s.shows("clicked into place"),
        "the revealed text is on screen"
    );
    s.click("Copy");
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
    assert!(s.shows(&format!(
        "30,000 bytes, {} after {used}",
        rime::format::grouped(packed)
    )));

    // With compression off the same note really is too big, and says so.
    s.send(Message::Compression(Compression::None));
    assert!(s.shows("about 30,073 of 28,800 bytes (1,273 too many)"));
    assert!(s.shows("30,000 bytes, stored uncompressed"));
    s.send(Message::Mode(Mode::Meta));
    assert!(s.shows("About 30,073 bytes. Container mode has no size limit."));
}

#[test]
fn every_appearance_accent_and_state_builds_and_renders() {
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
    for title_bar in [true, false] {
        s.app.title_bar = title_bar;
        for appearance in Appearance::ALL {
            s.send(Message::Appearance(appearance));
            for accent in Accent::ALL {
                s.send(Message::Accent(accent));
                for tab in [Tab::Hide, Tab::Reveal, Tab::Remove] {
                    s.send(Message::Tab(tab));
                    let mut ui = s.simulate();
                    let snapshot = ui.snapshot(&s.app.palette().surface_theme(s.app.theme_name()));
                    assert!(
                        snapshot.is_ok(),
                        "{appearance:?} {accent:?} {tab:?} failed to render"
                    );
                }
            }
        }
    }
    if let Ok(path) = std::env::var("KATYDID_TEST_SNAPSHOT") {
        // As the window opens on macOS: its own title bar, in the default look.
        s.app.title_bar = true;
        s.send(Message::Appearance(Appearance::System));
        s.send(Message::Accent(Accent::Blue));
        s.send(Message::Tab(Tab::Hide));
        let mut ui = s.simulate();
        let _ = ui
            .snapshot(&s.app.palette().surface_theme(s.app.theme_name()))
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

#[test]
fn typing_into_a_path_field_edits_it_key_by_key() {
    let mut s = Session::new();
    s.type_under("Cover image", "abc");
    assert_eq!(s.app.cover, "abc");
    s.type_under("Cover image", "/d.png");
    assert_eq!(s.app.cover, "abc/d.png", "typing appends at the caret");
    // The output is suggested from what was typed.
    assert_eq!(s.app.output, "abc/d-copy.png");
    s.type_under("Save as", "x");
    assert!(s.app.output.ends_with('x'), "{}", s.app.output);
}

#[test]
fn typing_into_the_note_editor_and_the_password_field() {
    let mut s = Session::new();
    s.type_focusable_under("Note", "meet at noon");
    assert_eq!(s.app.note_text.text().trim_end(), "meet at noon");
    assert_eq!(s.app.detected_type().unwrap().mime(), "text/plain");

    assert!(s.app.hide_password.is_empty());
    s.type_focusable_under("Password", "hunter2");
    assert_eq!(s.app.hide_password.len(), 7);
    s.app
        .hide_password
        .with_bytes(|bytes| assert_eq!(bytes, b"hunter2"));
    // And it is never on screen.
    assert!(!s.shows("hunter2"));
}

#[test]
fn every_dropdown_opens_and_selects_by_clicking() {
    let mut s = Session::new();

    assert_eq!(s.app.cipher, Cipher::Aes256Gcm);
    for (index, cipher) in Cipher::ALL.into_iter().enumerate() {
        s.pick_under("Cipher", index);
        assert_eq!(s.app.cipher, cipher, "option {index}");
    }
    s.pick_under("Cipher", 1);

    for (index, compression) in Compression::ALL.into_iter().enumerate() {
        s.pick_under("Compression", index);
        assert_eq!(s.app.compression, compression, "option {index}");
    }

    for index in [2, 0, 1] {
        s.pick_under("Argon2id cost", index);
        assert_eq!(s.app.cost, CostChoice(index));
    }

    // The mode list is only the modes the format supports.
    s.pick_under("Mode", 1);
    assert_eq!(s.app.mode, Mode::Robust);
    s.pick_under("Mode", 2);
    assert_eq!(s.app.mode, Mode::Meta);
    s.pick_under("Output format", 1);
    s.pick_under("Mode", 0);
    assert_eq!(
        s.app.mode,
        Mode::Robust,
        "AVIF's first mode is the lossy one"
    );
    // The window's look: the appearance and the accent, as a person picks
    // them in the header.
    for (index, appearance) in Appearance::ALL.into_iter().enumerate().rev() {
        s.pick_under("Appearance", index);
        assert_eq!(s.app.appearance, appearance, "option {index}");
    }
    for (index, accent) in Accent::ALL.into_iter().enumerate().rev() {
        s.pick_under("Accent color", index);
        assert_eq!(s.app.accent, accent, "option {index}");
        assert_eq!(s.app.palette().accent, accent.color());
    }
}

#[test]
fn a_whole_session_by_typing_clicking_and_picking() {
    let mut s = Session::new();
    // A short relative path keeps the typing brief; run from the fixture dir.
    let cover = s.path("cover.png").display().to_string();

    s.type_under("Cover image", &cover);
    assert!(
        s.app.cover_preview.is_some(),
        "the preview loads once the typed path names a file"
    );
    s.type_focusable_under("Note", r#"{"to":"oak","at":12}"#);
    s.pick_under("Compression", 4);
    assert_eq!(s.app.compression, Compression::Brotli);
    s.pick_under("Argon2id cost", 0);
    s.type_focusable_under("Password", "pw");
    s.click("Hide note");
    let (tone, lines) = s.hide_lines();
    assert_eq!(tone, Tone::Good, "{lines:?}");
    assert!(
        lines[2].starts_with("Note: JSON (application/json), 20 bytes"),
        "{lines:?}"
    );
    assert!(lines[2].contains("Brotli"), "{lines:?}");

    s.click("Reveal");
    let image = s.path("cover-copy.png").display().to_string();
    s.type_under("Image", &image);
    assert!(s.app.image_preview.is_some());
    // The reveal form has its own password field, under a longer label.
    s.type_focusable_under("Password (leave empty if the note has none)", "pw");
    s.click("Reveal note");
    let found = s.app.revealed.as_ref().expect("the note is found");
    assert_eq!(found.note.as_text(), Some(r#"{"to":"oak","at":12}"#));
    assert_eq!(found.compression, Compression::Brotli);
    assert!(s.shows(r#"{"to":"oak","at":12}"#));
}
