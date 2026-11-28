//! The TUI's state and behaviour, free of any terminal.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use katydid_core::files::{self, HideForm, NoteSource, RemoveForm, RemoveTarget};
use katydid_core::report;
use katydid_core::Compression;
use katydid_core::RemoveReport;
use katydid_core::{
    Cipher, CoverInfo, Format, HideOptions, HideReport, KdfCost, Mode, NoteKind, Revealed,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zeroize::{Zeroize, Zeroizing};

/// The four screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// Hide a note in an image.
    Hide,
    /// Read a note back.
    Reveal,
    /// Destroy the note in an image.
    Remove,
    /// See what an image can hold.
    Inspect,
}

impl Tab {
    /// All tabs, in display order.
    pub const ALL: [Tab; 4] = [Tab::Hide, Tab::Reveal, Tab::Remove, Tab::Inspect];

    /// The tab's title.
    pub fn title(self) -> &'static str {
        match self {
            Tab::Hide => "Hide",
            Tab::Reveal => "Reveal",
            Tab::Remove => "Remove",
            Tab::Inspect => "Inspect",
        }
    }
}

/// Identifies a form field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
    Cover,
    Output,
    NoteText,
    NoteFile,
    Format,
    Mode,
    Cipher,
    Password,
    Kdf,
    Compression,
    MediaType,
    Destination,
    Bits,
    Quality,
    Strength,
    Overwrite,
    Image,
    SaveTo,
}

/// What a field holds.
#[derive(Clone, Debug)]
pub enum Value {
    /// Free text. `secret` text is drawn as bullets.
    Text { text: String, secret: bool },
    /// One of a fixed list.
    Choice {
        options: Vec<String>,
        selected: usize,
    },
}

/// One row of a form.
#[derive(Clone, Debug)]
pub struct Field {
    pub id: FieldId,
    pub label: &'static str,
    /// Shown under the form while the field has focus.
    pub hint: &'static str,
    pub value: Value,
}

impl Field {
    fn text(id: FieldId, label: &'static str, hint: &'static str) -> Self {
        Field {
            id,
            label,
            hint,
            value: Value::Text {
                text: String::new(),
                secret: false,
            },
        }
    }

    fn secret(id: FieldId, label: &'static str, hint: &'static str) -> Self {
        Field {
            id,
            label,
            hint,
            value: Value::Text {
                text: String::new(),
                secret: true,
            },
        }
    }

    fn choice(
        id: FieldId,
        label: &'static str,
        hint: &'static str,
        options: Vec<String>,
        selected: usize,
    ) -> Self {
        Field {
            id,
            label,
            hint,
            value: Value::Choice { options, selected },
        }
    }

    /// The field's text, or its selected option.
    pub fn as_str(&self) -> &str {
        match &self.value {
            Value::Text { text, .. } => text,
            Value::Choice { options, selected } => &options[*selected],
        }
    }

    fn index(&self) -> usize {
        match &self.value {
            Value::Choice { selected, .. } => *selected,
            Value::Text { .. } => 0,
        }
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        if let Value::Text { text, secret: true } = &mut self.value {
            text.zeroize();
        }
    }
}

/// How a result line should be coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Good,
    Bad,
}

/// What the result panel shows.
#[derive(Clone, Debug, Default)]
pub struct Output {
    /// Headline and detail lines.
    pub lines: Vec<(Tone, String)>,
    /// A revealed text note, shown verbatim below the lines.
    pub note: Option<String>,
}

impl Output {
    fn error(message: impl Into<String>) -> Self {
        Output {
            lines: vec![(Tone::Bad, message.into())],
            note: None,
        }
    }
}

/// The result of a background job.
enum Outcome {
    Hidden {
        report: HideReport,
        output: PathBuf,
        requested: HideOptions,
    },
    Revealed {
        found: Box<Revealed>,
        saved: Option<PathBuf>,
    },
    Removed {
        report: RemoveReport,
        output: PathBuf,
        in_place: bool,
    },
    Inspected(Box<CoverInfo>),
    Failed(String),
}

/// The whole UI.
pub struct App {
    tab: Tab,
    forms: [Vec<Field>; 4],
    focus: [usize; 4],
    outputs: [Output; 4],
    pending: Option<(Tab, Receiver<Outcome>)>,
    ticks: usize,
    quit: bool,
    /// The user changed Format, so it no longer follows the cover.
    format_touched: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

const NO_YES: [&str; 2] = ["No", "Yes"];
const DESTINATION_COPY: &str = "A new image";
const DESTINATION_IN_PLACE: &str = "Overwrite the original";

impl App {
    /// A fresh UI on the Hide tab with the engine's defaults selected.
    pub fn new() -> Self {
        let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let hide = vec![
            Field::text(FieldId::Cover, "Cover image", "The image to hide in: WebP, AVIF, PNG or JPEG. ~ is expanded."),
            Field::text(FieldId::Output, "Output", "Where to write the result. Blank: beside the cover, with -copy added to its name."),
            Field::text(FieldId::NoteText, "Note text", "The text to hide. Ignored if a note file is given."),
            Field::text(FieldId::NoteFile, "Note file", "Hide this file instead of text. Its name is kept for reveal."),
            Field::choice(FieldId::Format, "Format", "The format of the image that is written. It follows the cover until you change it.", Format::writable().iter().map(|f| f.to_string()).collect(), 0),
            Field::choice(
                FieldId::Mode,
                "Mode",
                "Lossless: exact pixels (WebP, PNG, TIFF). Lossy: survives compression (WebP, AVIF, JPEG). Container: beside the image data.",
                Mode::ALL.iter().map(|m| m.label().to_string()).collect(),
                0,
            ),
            Field::choice(
                FieldId::Cipher,
                "Cipher",
                "AES is the standard choice; foxtrot and dorado are the educational sibling ciphers.",
                Cipher::ALL.iter().map(|c| c.label().to_string()).collect(),
                Cipher::ALL.iter().position(|&c| c == Cipher::default()).unwrap_or(0),
            ),
            Field::secret(FieldId::Password, "Password", "Encrypts the note and decides where it is placed."),
            Field::choice(
                FieldId::Kdf,
                "Argon2id cost",
                "What each password guess costs: light 19 MiB, standard 64 MiB, strong 256 MiB. Revealing tries them in that order.",
                KdfCost::PRESETS.iter().map(|(n, _)| n.to_string()).collect(),
                1,
            ),
            Field::choice(
                FieldId::Compression,
                "Compression",
                "Shrinks the note before encrypting it. Default is Brotli, kept only if it makes the note smaller.",
                Compression::ALL.iter().map(|c| c.label().to_string()).collect(),
                0,
            ),
            Field::text(
                FieldId::MediaType,
                "Type",
                "What the note holds, e.g. application/json. Blank: detected from the content and file name.",
            ),
            Field::choice(FieldId::Bits, "Bits per sample", "Low bits used per color value. 2 doubles capacity and is a little more visible.", strings(&["1", "2"]), 0),
            Field::choice(
                FieldId::Quality,
                "Quality",
                "Lossy quality. Raised automatically if the note would not survive.",
                strings(&["50", "60", "70", "80", "90", "95", "100"]),
                4,
            ),
            Field::choice(FieldId::Strength, "Strength", "1 holds the most; 3 survives the hardest compression. Raised automatically if needed.", strings(&["1", "2", "3"]), 0),
            Field::choice(FieldId::Overwrite, "Overwrite", "Replace the output file if it already exists.", strings(&NO_YES), 0),
        ];
        let reveal = vec![
            Field::text(FieldId::Image, "Image", "The image to read. Mode and cipher are detected."),
            Field::secret(FieldId::Password, "Password", "Leave blank if the note has none."),
            Field::text(FieldId::SaveTo, "Save to", "Blank: text is shown here; a hidden file is saved beside the image under its own name."),
            Field::choice(FieldId::Overwrite, "Overwrite", "Replace the saved file if it already exists.", strings(&NO_YES), 0),
        ];
        let remove = vec![
            Field::text(FieldId::Image, "Image", "The image holding the note. It keeps its format."),
            Field::secret(FieldId::Password, "Password", "The password the note was hidden with. Leave blank if it has none."),
            Field::choice(
                FieldId::Destination,
                "Write to",
                "A new image leaves the original as it is. Overwriting replaces it; the note cannot be brought back either way.",
                strings(&[DESTINATION_COPY, DESTINATION_IN_PLACE]),
                0,
            ),
            Field::text(FieldId::Output, "Output", "Where to write the clean copy. Blank: beside the original, with -clean added to its name."),
            Field::choice(FieldId::Overwrite, "Overwrite", "Replace the output file if it already exists.", strings(&NO_YES), 0),
            Field::choice(
                FieldId::Quality,
                "Quality",
                "Only used if the note is in the pixels of a lossy image, which cannot be cleaned without encoding it again.",
                strings(&["50", "60", "70", "80", "90", "95", "100"]),
                4,
            ),
        ];
        let inspect = vec![Field::text(
            FieldId::Image,
            "Image",
            "The image to examine: its size and how much each mode can hold.",
        )];
        App {
            tab: Tab::Hide,
            forms: [hide, reveal, remove, inspect],
            focus: [0; 4],
            outputs: Default::default(),
            pending: None,
            ticks: 0,
            quit: false,
            format_touched: false,
        }
    }

    // --- read access for the renderer and tests -----------------------------

    /// The active tab.
    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// The active tab's visible fields, in order.
    pub fn fields(&self) -> Vec<&Field> {
        self.form().iter().filter(|f| self.visible(f.id)).collect()
    }

    /// The focused field.
    pub fn focused(&self) -> &Field {
        &self.form()[self.focus[self.tab as usize]]
    }

    /// The active tab's result panel.
    pub fn output(&self) -> &Output {
        &self.outputs[self.tab as usize]
    }

    /// Whether a job is running.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Animation counter for the spinner.
    pub fn ticks(&self) -> usize {
        self.ticks
    }

    /// Whether the user asked to quit.
    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// The value of a field on the active tab.
    pub fn value(&self, id: FieldId) -> &str {
        self.field(id).as_str()
    }

    fn form(&self) -> &Vec<Field> {
        &self.forms[self.tab as usize]
    }

    fn field(&self, id: FieldId) -> &Field {
        self.form()
            .iter()
            .find(|f| f.id == id)
            .expect("field exists on this tab")
    }

    fn field_mut(&mut self, id: FieldId) -> &mut Field {
        self.forms[self.tab as usize]
            .iter_mut()
            .find(|f| f.id == id)
            .expect("field exists on this tab")
    }

    fn format(&self) -> Format {
        Format::writable()[self.field(FieldId::Format).index()]
    }

    fn mode(&self) -> Mode {
        Mode::ALL[self.field(FieldId::Mode).index()]
    }

    fn cipher(&self) -> Cipher {
        Cipher::ALL[self.field(FieldId::Cipher).index()]
    }

    /// Fields that do nothing under the current choices are hidden, so the
    /// form only ever shows what will be used.
    fn visible(&self, id: FieldId) -> bool {
        match self.tab {
            Tab::Hide => match id {
                FieldId::Kdf | FieldId::Password => self.cipher().needs_password(),
                FieldId::Bits => self.mode() == Mode::Lsb,
                FieldId::Strength => self.mode() == Mode::Robust,
                FieldId::Quality => {
                    self.mode() == Mode::Robust
                        || (self.mode() == Mode::Meta && !self.format().codec().has_lossless())
                }
                _ => true,
            },
            // Where a copy goes only matters when a copy is being made.
            Tab::Remove => match id {
                FieldId::Output | FieldId::Overwrite => {
                    self.value(FieldId::Destination) == DESTINATION_COPY
                }
                _ => true,
            },
            Tab::Reveal | Tab::Inspect => true,
        }
    }

    // --- input ---------------------------------------------------------------

    /// Apply one key press.
    pub fn handle_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('c' | 'q') if ctrl => self.quit = true,
            KeyCode::Char('n') if ctrl => self.switch_tab(1),
            KeyCode::Char('p') if ctrl => self.switch_tab(-1),
            KeyCode::F(n @ 1..=4) => self.tab = Tab::ALL[usize::from(n) - 1],
            KeyCode::Tab | KeyCode::Down => self.move_focus(1),
            KeyCode::BackTab | KeyCode::Up => self.move_focus(-1),
            KeyCode::Enter => self.submit(),
            KeyCode::Left => self.cycle(-1),
            KeyCode::Right => self.cycle(1),
            KeyCode::Char('u') if ctrl => self.edit(|text| text.zeroize()),
            KeyCode::Backspace => self.edit(|text| {
                text.pop();
            }),
            KeyCode::Char(c) if !ctrl => self.edit(|text| text.push(c)),
            _ => {}
        }
    }

    /// Type a string into the focused field (paste, and a test convenience).
    pub fn type_str(&mut self, s: &str) {
        self.edit(|text| text.push_str(s));
    }

    fn switch_tab(&mut self, step: isize) {
        let n = Tab::ALL.len() as isize;
        self.tab = Tab::ALL[(self.tab as isize + step).rem_euclid(n) as usize];
    }

    fn move_focus(&mut self, step: isize) {
        let form = self.form();
        let n = form.len() as isize;
        let mut i = self.focus[self.tab as usize] as isize;
        // There is always at least one visible field, so this terminates.
        loop {
            i = (i + step).rem_euclid(n);
            if self.visible(form[i as usize].id) {
                break;
            }
        }
        self.focus[self.tab as usize] = i as usize;
    }

    fn edit(&mut self, change: impl FnOnce(&mut String)) {
        let i = self.focus[self.tab as usize];
        let id = self.form()[i].id;
        if let Value::Text { text, .. } = &mut self.forms[self.tab as usize][i].value {
            change(text);
        }
        // What goes in is what comes out: until the user picks a format,
        // it follows the cover's as the path is typed.
        if self.tab == Tab::Hide && id == FieldId::Cover && !self.format_touched {
            let cover = files::expand(self.value(FieldId::Cover));
            let format = files::format_for_cover(&cover);
            let index = Format::writable().iter().position(|&f| f == format);
            self.select(FieldId::Format, index.unwrap_or(0));
            if katydid_core::check_supported(self.format(), self.mode()).is_err() {
                let mode = Mode::ALL
                    .iter()
                    .position(|&m| katydid_core::check_supported(self.format(), m).is_ok());
                self.select(FieldId::Mode, mode.unwrap_or(0));
            }
        }
    }

    fn cycle(&mut self, step: isize) {
        let i = self.focus[self.tab as usize];
        let id = self.form()[i].id;
        if let Value::Choice { options, selected } = &mut self.forms[self.tab as usize][i].value {
            *selected = (*selected as isize + step).rem_euclid(options.len() as isize) as usize;
        }
        if self.tab == Tab::Hide && id == FieldId::Format {
            self.format_touched = true;
        }
        // Keep the pair valid: a format with no lossless encoder cannot be
        // left on the lossless mode. Move whichever one the user did not just
        // touch.
        if self.tab == Tab::Hide
            && katydid_core::check_supported(self.format(), self.mode()).is_err()
        {
            if id == FieldId::Mode {
                let format = Format::writable()
                    .iter()
                    .position(|&f| katydid_core::check_supported(f, self.mode()).is_ok());
                self.select(FieldId::Format, format.unwrap_or(0));
            } else {
                let mode = Mode::ALL
                    .iter()
                    .position(|&m| katydid_core::check_supported(self.format(), m).is_ok());
                self.select(FieldId::Mode, mode.unwrap_or(0));
            }
        }
    }

    fn select(&mut self, id: FieldId, index: usize) {
        if let Value::Choice { selected, .. } = &mut self.field_mut(id).value {
            *selected = index;
        }
    }

    // --- work ----------------------------------------------------------------

    fn submit(&mut self) {
        if self.busy() {
            return;
        }
        let job = match self.tab {
            Tab::Hide => self.hide_job(),
            Tab::Reveal => self.reveal_job(),
            Tab::Remove => self.remove_job(),
            Tab::Inspect => self.inspect_job(),
        };
        match job {
            Ok(job) => {
                let (tx, rx) = mpsc::channel();
                thread::spawn(move || {
                    let _ = tx.send(job());
                });
                self.pending = Some((self.tab, rx));
            }
            Err(message) => self.outputs[self.tab as usize] = Output::error(message),
        }
    }

    fn hide_job(&self) -> Result<Job, String> {
        let options = HideOptions {
            format: self.format(),
            mode: self.mode(),
            cipher: self.cipher(),
            kdf: KdfCost::PRESETS[self.field(FieldId::Kdf).index()].1,
            compression: Compression::ALL[self.field(FieldId::Compression).index()],
            media_type: match self.value(FieldId::MediaType).trim() {
                "" => None,
                stated => Some(katydid_core::MediaType::parse(stated).map_err(|e| e.to_string())?),
            },
            lsb_bits: self.value(FieldId::Bits).parse().unwrap_or(1),
            quality: self
                .value(FieldId::Quality)
                .parse()
                .unwrap_or(katydid_core::DEFAULT_QUALITY),
            strength: self.value(FieldId::Strength).parse().unwrap_or(1),
        };
        let note_file = self.value(FieldId::NoteFile).trim();
        let note = if note_file.is_empty() {
            NoteSource::Text(self.value(FieldId::NoteText).to_string())
        } else {
            NoteSource::File(note_file.into())
        };
        // The shared layer decides what is valid and where the output goes.
        let request = HideForm {
            cover: self.value(FieldId::Cover).to_string(),
            output: self.value(FieldId::Output).to_string(),
            note,
            // A hidden field is not part of the form, whatever it still holds.
            password: Zeroizing::new(if self.visible(FieldId::Password) {
                self.value(FieldId::Password).as_bytes().to_vec()
            } else {
                Vec::new()
            }),
            options,
            overwrite: self.value(FieldId::Overwrite) == "Yes",
        }
        .plan()
        .map_err(|e| e.to_string())?;
        Ok(Box::new(move || match files::hide_file(&request) {
            Ok(report) => Outcome::Hidden {
                report,
                output: request.output.clone(),
                requested: request.options.clone(),
            },
            Err(e) => Outcome::Failed(e.to_string()),
        }))
    }

    fn reveal_job(&self) -> Result<Job, String> {
        let image = required_path(self.value(FieldId::Image), "Choose an image to read.")?;
        let password = Zeroizing::new(self.value(FieldId::Password).as_bytes().to_vec());
        let save_to = Some(self.value(FieldId::SaveTo).trim())
            .filter(|s| !s.is_empty())
            .map(files::expand);
        let overwrite = self.value(FieldId::Overwrite) == "Yes";
        Ok(Box::new(move || {
            let found = match files::reveal_file(&image, &password) {
                Ok(found) => found,
                Err(e) => return Outcome::Failed(e.to_string()),
            };
            // A text note is shown, not saved, unless a destination was given.
            let saved = if save_to.is_some() || matches!(found.note.kind, NoteKind::File { .. }) {
                let dir = image
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                match files::save_note(&found, save_to.as_deref(), dir, overwrite) {
                    Ok(path) => Some(path),
                    Err(e) => return Outcome::Failed(e.to_string()),
                }
            } else {
                None
            };
            Outcome::Revealed {
                found: Box::new(found),
                saved,
            }
        }))
    }

    fn remove_job(&self) -> Result<Job, String> {
        let target = if self.value(FieldId::Destination) == DESTINATION_IN_PLACE {
            RemoveTarget::InPlace
        } else {
            RemoveTarget::SaveAs(self.value(FieldId::Output).to_string())
        };
        let request = RemoveForm {
            image: self.value(FieldId::Image).to_string(),
            target,
            password: Zeroizing::new(self.value(FieldId::Password).as_bytes().to_vec()),
            quality: self
                .value(FieldId::Quality)
                .parse()
                .unwrap_or(katydid_core::DEFAULT_QUALITY),
            overwrite: self.value(FieldId::Overwrite) == "Yes",
        }
        .plan()
        .map_err(|e| e.to_string())?;
        Ok(Box::new(move || match files::remove_file(&request) {
            Ok(report) => Outcome::Removed {
                report,
                output: request.output.clone(),
                in_place: request.in_place,
            },
            Err(e) => Outcome::Failed(e.to_string()),
        }))
    }

    fn inspect_job(&self) -> Result<Job, String> {
        let image = required_path(self.value(FieldId::Image), "Choose an image to examine.")?;
        Ok(Box::new(move || match files::inspect_file(&image) {
            Ok(info) => Outcome::Inspected(Box::new(info)),
            Err(e) => Outcome::Failed(e.to_string()),
        }))
    }

    /// Advance the spinner and collect a finished job, if any. Returns
    /// whether a job finished.
    pub fn tick(&mut self) -> bool {
        self.ticks = self.ticks.wrapping_add(1);
        let Some((tab, rx)) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(outcome) => {
                let tab = *tab;
                self.finish(tab, outcome);
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                let tab = *tab;
                self.finish(
                    tab,
                    Outcome::Failed("the worker stopped unexpectedly".into()),
                );
                true
            }
        }
    }

    /// Block until the running job (if any) finishes. For tests and scripts;
    /// the interactive loop uses [`App::tick`].
    pub fn wait(&mut self) {
        if let Some((tab, rx)) = self.pending.take() {
            let outcome = rx
                .recv()
                .unwrap_or_else(|_| Outcome::Failed("the worker stopped unexpectedly".into()));
            self.finish(tab, outcome);
        }
    }

    fn finish(&mut self, tab: Tab, outcome: Outcome) {
        self.pending = None;
        self.outputs[tab as usize] = describe(outcome);
    }
}

type Job = Box<dyn FnOnce() -> Outcome + Send>;

/// Turn a job's outcome into the result panel. The sentences come from the
/// engine's `report` module, the same ones the other frontends show; this
/// only decides which are highlighted.
fn describe(outcome: Outcome) -> Output {
    let mut out = Output::default();
    // The first line of a report is the outcome, the rest is detail.
    let mut report = |lines: Vec<String>| {
        for (i, text) in lines.into_iter().enumerate() {
            out.lines
                .push((if i == 0 { Tone::Good } else { Tone::Plain }, text));
        }
    };
    match outcome {
        Outcome::Failed(message) => out.lines.push((Tone::Bad, message)),
        Outcome::Hidden {
            report: hidden,
            output,
            requested,
        } => {
            report(report::hide_lines(&hidden, &output, &requested));
        }
        Outcome::Revealed { found, saved } => {
            report(report::reveal_lines(&found));
            if let Some(path) = &saved {
                out.lines
                    .push((Tone::Good, report::saved_line(&found, path)));
            }
            if found.note.kind == NoteKind::Text {
                // Shown on a terminal: escapes in it are displayed, not obeyed.
                out.note = Some(report::for_terminal(&found.note.data));
            }
        }
        Outcome::Removed {
            report: removed,
            output,
            in_place,
        } => {
            report(report::remove_lines(&removed, &output, in_place));
        }
        Outcome::Inspected(info) => report(report::inspect_lines(&info)),
    }
    out
}

fn required_path(value: &str, missing: &str) -> Result<PathBuf, String> {
    files::required(value, missing).map_err(|e| e.to_string())
}
