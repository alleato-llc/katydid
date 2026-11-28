//! State and behaviour. No iced runtime, no I/O except through [`Effect`]s
//! and the injected [`Dialogs`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::text_editor;
use katydid_core::files::{self, HideRequest, NoteSource};
use katydid_core::Compression;
use katydid_core::{
    Cipher, CoverInfo, Format, HideOptions, HideReport, KdfCost, Mode, NoteKind, Revealed,
};
use rime::theme::{builtin_themes, Palette};
use rime::widgets::{SecretHandle, Texture};
use zeroize::Zeroizing;

use crate::shot;

/// Longest side of the preview texture. The engine always works on the full
/// image; this only bounds what is uploaded to the GPU.
const PREVIEW_MAX: u32 = 1400;
/// The theme that follows the operating system's light/dark appearance,
/// using rime's macOS palettes. The default, so the window looks native.
pub const SYSTEM_THEME: &str = "System";

/// The names the theme picker offers: "System" first, then rime's catalog.
pub fn theme_names() -> Vec<&'static str> {
    std::iter::once(SYSTEM_THEME)
        .chain(builtin_themes().iter().map(|(name, _, _)| *name))
        .collect()
}

/// Longest note text that is recompressed on every edit to keep the capacity
/// meter exact. Past this the meter falls back to the uncompressed size.
const MEASURE_INLINE_LIMIT: usize = 256 * 1024;

/// The two screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Hide,
    Reveal,
}

/// Whether the note being hidden is typed text or a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteInput {
    Text,
    File,
}

/// Colour of a feedback block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
}

/// The outcome shown under a form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feedback {
    pub tone: Tone,
    pub lines: Vec<String>,
}

impl Feedback {
    fn bad(message: impl Into<String>) -> Self {
        Feedback {
            tone: Tone::Bad,
            lines: vec![message.into()],
        }
    }
}

/// A named Argon2id preset, for the cost dropdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostChoice(pub usize);

impl CostChoice {
    pub const ALL: [CostChoice; 3] = [CostChoice(0), CostChoice(1), CostChoice(2)];

    pub fn cost(self) -> KdfCost {
        KdfCost::PRESETS[self.0].1
    }
}

impl std::fmt::Display for CostChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (name, cost) = KdfCost::PRESETS[self.0];
        let mut title = name.to_string();
        title[..1].make_ascii_uppercase();
        write!(
            f,
            "{title} ({} MiB, {} passes)",
            cost.memory_kib / 1024,
            cost.time
        )
    }
}

/// A decoded image ready to show, with what it can hold.
#[derive(Debug)]
pub struct Loaded {
    pub path: PathBuf,
    pub info: CoverInfo,
    pub width: u32,
    pub height: u32,
    /// RGBA pixels, downscaled to at most [`PREVIEW_MAX`] a side.
    pub rgba: Vec<u8>,
}

/// A preview held in state: the texture is built once, when the pixels arrive.
pub struct Preview {
    pub path: PathBuf,
    pub info: CoverInfo,
    pub texture: Texture,
}

/// What a finished hide reports back.
#[derive(Debug)]
pub struct HideDone {
    pub report: HideReport,
    pub output: PathBuf,
    pub requested: HideOptions,
}

/// Everything that can happen.
#[derive(Clone, Debug)]
pub enum Message {
    Tab(Tab),
    Theme(&'static str),
    /// The operating system's appearance: `true` for dark.
    SystemAppearance(bool),
    /// The window exists; time to ask for its native material.
    WindowOpened(iced::window::Id),
    /// Whether the native window material is in place.
    Material(bool),
    /// A press on the header's empty space: drag the window, as a title bar
    /// would.
    DragWindow,

    Cover(String),
    BrowseCover,
    NoteInput(NoteInput),
    NoteEdit(text_editor::Action),
    NoteFile(String),
    BrowseNoteFile,
    Format(Format),
    Mode(Mode),
    Cipher(Cipher),
    Cost(CostChoice),
    Compression(Compression),
    /// A note file's compressed size was measured, for the capacity meter.
    Measured(PathBuf, Compression, Option<(Compression, usize)>),
    Bits(u8),
    Quality(f32),
    Strength(u8),
    Output(String),
    BrowseOutput,
    Replace,
    /// The secure password field changed. The text itself never travels in a
    /// message; it lives in the field's locked buffer.
    PasswordEdited,
    Hide,
    Hidden(Result<Arc<HideDone>, String>),

    Image(String),
    BrowseImage,
    Reveal,
    Revealed(Result<Arc<Revealed>, String>),
    CopyNote,
    SaveNote,

    /// A preview finished decoding for `Tab`'s image field.
    Loaded(Tab, Result<Arc<Loaded>, String>),
    Shot(shot::Event),
}

/// Work for the outside world, returned by [`App::step`].
pub enum Effect {
    /// Run off the UI thread, then deliver the message it returns.
    Job(Job),
    /// Put text on the clipboard.
    Copy(String),
    /// Hand an event to the screenshot harness.
    Shot(shot::Event),
    /// Ask the platform for the native window material.
    ApplyMaterial(iced::window::Id),
    /// Start a window drag.
    DragWindow(iced::window::Id),
}

/// A blocking unit of work. [`Job::run`] is synchronous and self-contained,
/// which is what lets tests execute it inline.
pub enum Job {
    Hide(Box<HideRequest>),
    Reveal {
        image: PathBuf,
        password: Zeroizing<Vec<u8>>,
    },
    Load {
        tab: Tab,
        path: PathBuf,
    },
    /// Compress a note file to learn the size it would be stored at.
    Measure {
        path: PathBuf,
        compression: Compression,
    },
}

impl Job {
    /// Do the work and produce the message that reports it.
    pub fn run(self) -> Message {
        match self {
            Job::Hide(request) => Message::Hidden(
                files::hide_file(&request)
                    .map(|report| {
                        Arc::new(HideDone {
                            report,
                            output: request.output.clone(),
                            requested: request.options.clone(),
                        })
                    })
                    .map_err(|e| e.to_string()),
            ),
            Job::Reveal { image, password } => Message::Revealed(
                files::reveal_file(&image, &password)
                    .map(Arc::new)
                    .map_err(|e| e.to_string()),
            ),
            Job::Load { tab, path } => Message::Loaded(tab, load(&path).map(Arc::new)),
            Job::Measure { path, compression } => {
                let measured = std::fs::read(&path)
                    .ok()
                    .map(|data| katydid_core::compress::packed_len(&data, compression));
                Message::Measured(path, compression, measured)
            }
        }
    }
}

fn load(path: &Path) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = katydid_core::codec::decode(&bytes).map_err(|e| e.to_string())?;
    let info = katydid_core::inspect_pixels(&img, katydid_core::codec::describe(&bytes));
    let longest = img.width().max(img.height());
    let shown = if longest > PREVIEW_MAX {
        let scale = f64::from(PREVIEW_MAX) / f64::from(longest);
        let side = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
        image::imageops::thumbnail(&img, side(img.width()), side(img.height()))
    } else {
        img
    };
    Ok(Loaded {
        path: path.to_path_buf(),
        info,
        width: shown.width(),
        height: shown.height(),
        rgba: shown.into_raw(),
    })
}

/// Native file dialogs, behind a trait so tests can answer them.
pub trait Dialogs {
    /// Ask for an existing file. `None` if cancelled.
    fn open(&self, title: &str) -> Option<PathBuf>;
    /// Ask where to save, offering `suggested`. `None` if cancelled. A path
    /// returned here has been confirmed by the user, existing file or not.
    fn save(&self, title: &str, suggested: &Path) -> Option<PathBuf>;
}

/// The whole window's state.
pub struct App {
    pub tab: Tab,
    pub theme_name: &'static str,
    /// Whether the OS is in dark appearance; decides the "System" theme.
    pub system_dark: bool,
    /// Set by the screenshot harness: ignore what the OS reports.
    pub appearance_pinned: bool,
    /// The window, once it has opened.
    window: Option<iced::window::Id>,
    /// The native window material is in place behind the content.
    pub material: bool,
    /// The header doubles as the title bar (macOS): it leaves room for the
    /// traffic lights and drags the window.
    pub unified_title_bar: bool,

    pub cover: String,
    pub note_input: NoteInput,
    pub note_text: text_editor::Content,
    pub note_file: String,
    pub format: Format,
    pub mode: Mode,
    pub cipher: Cipher,
    pub cost: CostChoice,
    pub compression: Compression,
    /// The algorithm the current note would be stored in and its size after
    /// compression, when that has been worked out. `None` falls back to the
    /// uncompressed size.
    packed: Option<(Compression, usize)>,
    pub bits: u8,
    pub quality: u8,
    pub strength: u8,
    pub output: String,
    /// The user typed or picked the output; stop deriving it from the cover.
    output_custom: bool,
    /// An output path the Save dialog confirmed, which may be overwritten.
    output_confirmed: Option<PathBuf>,
    pub replace: bool,
    pub hide_password: SecretHandle,
    pub hide_feedback: Option<Feedback>,
    pub cover_preview: Option<Preview>,
    /// Size of the note file, if one is chosen and readable.
    note_file_len: Option<u64>,

    pub image: String,
    pub reveal_password: SecretHandle,
    pub reveal_feedback: Option<Feedback>,
    pub revealed: Option<Arc<Revealed>>,
    pub image_preview: Option<Preview>,

    /// The tab whose job is running, if any.
    pub working: Option<Tab>,
    pub shot: Option<shot::Shot>,
    dialogs: Box<dyn Dialogs>,
    /// Where the theme choice is remembered; `None` to not persist.
    theme_file: Option<PathBuf>,
}

impl App {
    /// A fresh window. `theme_file`, if given, is read now and written
    /// whenever the theme changes.
    pub fn new(dialogs: Box<dyn Dialogs>, theme_file: Option<PathBuf>) -> Self {
        let saved = theme_file
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok());
        let theme_name = saved
            .and_then(|name| theme_names().into_iter().find(|n| *n == name.trim()))
            .unwrap_or(SYSTEM_THEME);
        let defaults = HideOptions::default();
        App {
            tab: Tab::Hide,
            theme_name,
            system_dark: false,
            appearance_pinned: false,
            window: None,
            material: false,
            unified_title_bar: crate::native::UNIFIED_TITLE_BAR,
            cover: String::new(),
            note_input: NoteInput::Text,
            note_text: text_editor::Content::new(),
            note_file: String::new(),
            format: defaults.format,
            mode: defaults.mode,
            cipher: defaults.cipher,
            cost: CostChoice(1),
            compression: defaults.compression,
            packed: None,
            bits: defaults.lsb_bits,
            quality: defaults.quality,
            strength: defaults.strength,
            output: String::new(),
            output_custom: false,
            output_confirmed: None,
            replace: false,
            hide_password: SecretHandle::new(),
            hide_feedback: None,
            cover_preview: None,
            note_file_len: None,
            image: String::new(),
            reveal_password: SecretHandle::new(),
            reveal_feedback: None,
            revealed: None,
            image_preview: None,
            working: None,
            shot: None,
            dialogs,
            theme_file,
        }
    }

    /// The active rime palette.
    pub fn palette(&self) -> Palette {
        if self.theme_name == SYSTEM_THEME {
            return if self.system_dark {
                rime::theme::MACOS_DARK
            } else {
                rime::theme::MACOS_LIGHT
            };
        }
        builtin_themes()
            .iter()
            .find(|(name, _, _)| *name == self.theme_name)
            .map(|(_, palette, _)| *palette)
            .unwrap_or(rime::theme::MACOS_LIGHT)
    }

    /// Whether the window background should be left to the native material.
    ///
    /// Only under the System theme: the material takes the operating system's
    /// light or dark appearance, which is exactly what that theme follows. A
    /// theme picked by name paints its own opaque background over it, so
    /// Dracula never sits on a light frosted pane.
    pub fn translucent(&self) -> bool {
        self.material && self.theme_name == SYSTEM_THEME
    }

    /// The modes the current format can do.
    pub fn modes(&self) -> Vec<Mode> {
        Mode::ALL
            .into_iter()
            .filter(|&m| katydid_core::check_supported(self.format, m).is_ok())
            .collect()
    }

    /// The engine options the form currently describes.
    pub fn options(&self) -> HideOptions {
        HideOptions {
            format: self.format,
            mode: self.mode,
            cipher: self.cipher,
            kdf: self.cost.cost(),
            compression: self.compression,
            lsb_bits: self.bits,
            quality: self.quality,
            strength: self.strength,
        }
    }

    /// Whether the quality control applies to the current choices.
    pub fn uses_quality(&self) -> bool {
        self.mode == Mode::Robust
            || (self.mode == Mode::Meta && !self.format.codec().has_lossless())
    }

    /// The bytes the note will occupy: its content after compression, plus
    /// its file name, framing and cipher overhead. Exact once the compressed
    /// size is known; until a note file has been measured (or for text too
    /// long to compress on every keystroke) it uses the uncompressed size,
    /// which can only overestimate.
    pub fn estimated_bytes(&self) -> u64 {
        let (raw, name) = match self.note_input {
            NoteInput::Text => (self.note_text_trimmed().len() as u64, 0),
            NoteInput::File => {
                let name = expand(&self.note_file)
                    .file_name()
                    .map_or(0, |n| n.len().min(255));
                (self.note_file_len.unwrap_or(0), name as u64)
            }
        };
        let content = self.packed.map_or(raw, |(_, len)| len as u64);
        content + name + katydid_core::overhead(self.cipher) as u64
    }

    /// What compression will do to the current note, if known: the algorithm
    /// and the content's size before and after.
    pub fn packing(&self) -> Option<(Compression, u64, u64)> {
        let raw = match self.note_input {
            NoteInput::Text => self.note_text_trimmed().len() as u64,
            NoteInput::File => self.note_file_len?,
        };
        let (used, len) = self.packed?;
        Some((used, raw, len as u64))
    }

    /// The note text without the newline the editor always appends.
    fn note_text_trimmed(&self) -> String {
        let text = self.note_text.text();
        text.strip_suffix('\n').unwrap_or(&text).to_string()
    }

    /// Recompute what compression will do to the note. Text is compressed
    /// here and now; a file is measured off the UI thread.
    fn remeasure(&mut self) -> Vec<Effect> {
        self.packed = None;
        match self.note_input {
            NoteInput::Text => {
                let text = self.note_text_trimmed();
                if text.len() <= MEASURE_INLINE_LIMIT {
                    self.packed = Some(katydid_core::compress::packed_len(
                        text.as_bytes(),
                        self.compression,
                    ));
                }
                Vec::new()
            }
            NoteInput::File if self.note_file_len.is_some() => vec![Effect::Job(Job::Measure {
                path: expand(&self.note_file),
                compression: self.compression,
            })],
            NoteInput::File => Vec::new(),
        }
    }

    /// Capacity of the loaded cover under the current options. `None` when
    /// there is no cover yet or the mode is unlimited.
    pub fn capacity(&self) -> Option<usize> {
        self.cover_preview.as_ref()?.info.capacity(&self.options())
    }

    /// Apply a message and return the work it calls for.
    pub fn step(&mut self, message: Message) -> Vec<Effect> {
        match message {
            Message::Tab(tab) => self.tab = tab,
            Message::Theme(name) => {
                self.theme_name = name;
                if let Some(path) = &self.theme_file {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(path, name);
                }
            }

            Message::SystemAppearance(dark) => {
                if !self.appearance_pinned {
                    self.system_dark = dark;
                }
            }

            Message::WindowOpened(id) => {
                self.window = Some(id);
                // The harness captures the framebuffer, where a background
                // left to the OS would simply be missing.
                if self.shot.is_none() {
                    return vec![Effect::ApplyMaterial(id)];
                }
            }
            Message::Material(applied) => self.material = applied,
            Message::DragWindow => {
                if let Some(id) = self.window {
                    return vec![Effect::DragWindow(id)];
                }
            }

            Message::Cover(path) => return self.set_cover(path),
            Message::BrowseCover => {
                if let Some(path) = self.dialogs.open("Choose a cover image") {
                    return self.set_cover(path.display().to_string());
                }
            }
            Message::NoteInput(kind) => {
                self.note_input = kind;
                return self.remeasure();
            }
            Message::NoteEdit(action) => {
                self.note_text.perform(action);
                return self.remeasure();
            }
            Message::NoteFile(path) => {
                self.set_note_file(path);
                return self.remeasure();
            }
            Message::BrowseNoteFile => {
                if let Some(path) = self.dialogs.open("Choose a file to hide") {
                    self.set_note_file(path.display().to_string());
                    return self.remeasure();
                }
            }
            Message::Format(format) => {
                self.format = format;
                if katydid_core::check_supported(format, self.mode).is_err() {
                    self.mode = self.modes().first().copied().unwrap_or_default();
                }
                if self.output_custom {
                    // Keep a hand-picked name, but not a now-wrong extension.
                    let ext = format.codec().extensions()[0];
                    self.output = Path::new(&self.output)
                        .with_extension(ext)
                        .display()
                        .to_string();
                    self.output_confirmed = None;
                } else {
                    self.suggest_output();
                }
            }
            Message::Mode(mode) => {
                if katydid_core::check_supported(self.format, mode).is_ok() {
                    self.mode = mode;
                }
            }
            Message::Cipher(cipher) => self.cipher = cipher,
            Message::Cost(cost) => self.cost = cost,
            Message::Compression(compression) => {
                self.compression = compression;
                return self.remeasure();
            }
            Message::Measured(path, compression, measured) => {
                // Only if it still describes the form: the file or the
                // algorithm may have changed while it was being compressed.
                let current = self.note_input == NoteInput::File
                    && compression == self.compression
                    && expand(&self.note_file) == path;
                if current {
                    self.packed = measured;
                }
            }
            Message::Bits(bits) => self.bits = bits.clamp(1, katydid_core::MAX_LSB_BITS),
            Message::Quality(quality) => self.quality = quality.round().clamp(1.0, 100.0) as u8,
            Message::Strength(strength) => {
                self.strength = strength.clamp(1, katydid_core::STRENGTHS)
            }
            Message::Output(path) => {
                self.output_custom = !path.trim().is_empty();
                self.output = path;
                self.output_confirmed = None;
                if !self.output_custom {
                    self.suggest_output();
                }
            }
            Message::BrowseOutput => {
                let suggested = if self.output.is_empty() {
                    PathBuf::from(format!("note.{}", self.format.codec().extensions()[0]))
                } else {
                    PathBuf::from(&self.output)
                };
                if let Some(path) = self.dialogs.save("Save the image as", &suggested) {
                    // The dialog may hand back a name without our extension.
                    let path = if Format::from_path(&path) == Some(self.format) {
                        path
                    } else {
                        path.with_extension(self.format.codec().extensions()[0])
                    };
                    self.output = path.display().to_string();
                    self.output_custom = true;
                    self.output_confirmed = Some(path);
                }
            }
            Message::Replace => self.replace = !self.replace,
            Message::PasswordEdited => {}
            Message::Hide => return self.start_hide(),
            Message::Hidden(result) => {
                self.working = None;
                self.hide_feedback = Some(match result {
                    Ok(done) => hide_feedback(&done),
                    Err(message) => Feedback::bad(message),
                });
            }

            Message::Image(path) => return self.set_image(path),
            Message::BrowseImage => {
                if let Some(path) = self.dialogs.open("Choose an image to read") {
                    return self.set_image(path.display().to_string());
                }
            }
            Message::Reveal => return self.start_reveal(),
            Message::Revealed(result) => {
                self.working = None;
                match result {
                    Ok(found) => {
                        self.reveal_feedback = Some(reveal_feedback(&found));
                        self.revealed = Some(found);
                    }
                    Err(message) => {
                        self.reveal_feedback = Some(Feedback::bad(message));
                        self.revealed = None;
                    }
                }
            }
            Message::CopyNote => {
                if let Some(text) = self.revealed.as_ref().and_then(|r| r.note.as_text()) {
                    return vec![Effect::Copy(text.to_string())];
                }
            }
            Message::SaveNote => self.save_note(),

            Message::Loaded(tab, result) => self.loaded(tab, result),
            Message::Shot(event) => return vec![Effect::Shot(event)],
        }
        Vec::new()
    }

    fn set_cover(&mut self, path: String) -> Vec<Effect> {
        self.cover = path;
        self.cover_preview = None;
        if !self.output_custom {
            self.suggest_output();
        }
        load_if_file(Tab::Hide, &self.cover)
    }

    fn set_image(&mut self, path: String) -> Vec<Effect> {
        self.image = path;
        self.image_preview = None;
        // A result belongs to the image it came from.
        self.revealed = None;
        self.reveal_feedback = None;
        load_if_file(Tab::Reveal, &self.image)
    }

    fn set_note_file(&mut self, path: String) {
        self.note_file_len = std::fs::metadata(expand(&path))
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len());
        self.note_file = path;
    }

    fn suggest_output(&mut self) {
        self.output = match self.cover.trim() {
            "" => String::new(),
            cover => files::default_output(&expand(cover), self.format)
                .display()
                .to_string(),
        };
        self.output_confirmed = None;
    }

    fn loaded(&mut self, tab: Tab, result: Result<Arc<Loaded>, String>) {
        let (field, slot, feedback) = match tab {
            Tab::Hide => (
                &self.cover,
                &mut self.cover_preview,
                &mut self.hide_feedback,
            ),
            Tab::Reveal => (
                &self.image,
                &mut self.image_preview,
                &mut self.reveal_feedback,
            ),
        };
        match result {
            Ok(loaded) => {
                // The field may have moved on while this was decoding.
                if expand(field) != loaded.path {
                    return;
                }
                let Some(pixels) =
                    rime::widgets::Rgba::new(loaded.width, loaded.height, &loaded.rgba)
                else {
                    return;
                };
                *slot = Some(Preview {
                    path: loaded.path.clone(),
                    info: loaded.info.clone(),
                    texture: Texture::new(pixels),
                });
            }
            Err(message) => *feedback = Some(Feedback::bad(message)),
        }
    }

    /// Validate the hide form into a request, or say what is missing.
    pub fn hide_request(&self) -> Result<HideRequest, String> {
        let cover = required(&self.cover, "Choose a cover image.")?;
        let options = self.options();
        katydid_core::check_supported(options.format, options.mode)?;
        let note = match self.note_input {
            NoteInput::Text => {
                // The editor always ends its text with a newline of its own.
                let text = self.note_text.text();
                let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
                if text.is_empty() {
                    return Err("Type a note to hide.".into());
                }
                NoteSource::Text(text)
            }
            NoteInput::File => {
                NoteSource::File(required(&self.note_file, "Choose a file to hide.")?)
            }
        };
        let password = Zeroizing::new(self.hide_password.with_bytes(|bytes| bytes.to_vec()));
        if options.cipher.needs_password() && password.is_empty() {
            return Err(format!(
                "{} needs a password (or set the cipher to None).",
                options.cipher.label()
            ));
        }
        let output = required(&self.output, "Choose where to save the result.")?;
        if Format::from_path(&output) != Some(options.format) {
            return Err(format!(
                "The output must end in .{} to match the format.",
                options.format.id()
            ));
        }
        let overwrite = self.replace || self.output_confirmed.as_deref() == Some(output.as_path());
        Ok(HideRequest {
            cover,
            output,
            note,
            password,
            options,
            overwrite,
        })
    }

    fn start_hide(&mut self) -> Vec<Effect> {
        if self.working.is_some() {
            return Vec::new();
        }
        match self.hide_request() {
            Ok(request) => {
                self.working = Some(Tab::Hide);
                self.hide_feedback = None;
                vec![Effect::Job(Job::Hide(Box::new(request)))]
            }
            Err(message) => {
                self.hide_feedback = Some(Feedback::bad(message));
                Vec::new()
            }
        }
    }

    fn start_reveal(&mut self) -> Vec<Effect> {
        if self.working.is_some() {
            return Vec::new();
        }
        match required(&self.image, "Choose an image to read.") {
            Ok(image) => {
                self.working = Some(Tab::Reveal);
                self.reveal_feedback = None;
                self.revealed = None;
                let password =
                    Zeroizing::new(self.reveal_password.with_bytes(|bytes| bytes.to_vec()));
                vec![Effect::Job(Job::Reveal { image, password })]
            }
            Err(message) => {
                self.reveal_feedback = Some(Feedback::bad(message));
                Vec::new()
            }
        }
    }

    fn save_note(&mut self) {
        let Some(found) = self.revealed.clone() else {
            return;
        };
        let name = match &found.note.kind {
            NoteKind::File { name } => name.as_str(),
            NoteKind::Text => "note.txt",
        };
        let suggested = expand(&self.image).with_file_name(name);
        let Some(path) = self.dialogs.save("Save the note as", &suggested) else {
            return;
        };
        // The Save dialog already asked about replacing an existing file.
        let mut feedback = reveal_feedback(&found);
        match files::save_note(&found.note, Some(&path), Path::new("."), true) {
            Ok(saved) => feedback.lines.push(format!("Saved to {}", saved.display())),
            Err(e) => feedback = Feedback::bad(e.to_string()),
        }
        self.reveal_feedback = Some(feedback);
    }
}

fn load_if_file(tab: Tab, field: &str) -> Vec<Effect> {
    let path = expand(field);
    // Typing a path passes through many that are not files yet; only decode
    // once it names one.
    if !field.trim().is_empty() && path.is_file() {
        vec![Effect::Job(Job::Load { tab, path })]
    } else {
        Vec::new()
    }
}

fn hide_feedback(done: &HideDone) -> Feedback {
    let report = &done.report;
    let mut lines = vec![format!("Hidden in {}", done.output.display())];
    lines.push(match report.capacity_bytes {
        Some(capacity) => format!(
            "Used {} of {} bytes ({}, {})",
            report.embedded_bytes, capacity, report.mode, report.cipher
        ),
        None => format!(
            "Embedded {} bytes ({}, {})",
            report.embedded_bytes, report.mode, report.cipher
        ),
    });
    lines.push(format!("Note: {}", report.compression_summary()));
    if let Some(quality) = report.quality {
        let strength = report
            .strength
            .map(|s| format!(", strength {s}"))
            .unwrap_or_default();
        lines.push(format!("Written at quality {quality}{strength}"));
    }
    let raised = report.mode == Mode::Robust
        && (report.quality != Some(done.requested.quality)
            || report.strength != Some(done.requested.strength));
    if raised {
        lines.push("Quality or strength was raised so the note survives encoding.".into());
    }
    Feedback {
        tone: Tone::Good,
        lines,
    }
}

fn reveal_feedback(found: &Revealed) -> Feedback {
    let detail = match (found.mode, found.detail) {
        (Mode::Lsb, Some(bits)) => format!(", {bits} bit(s) per sample"),
        (Mode::Robust, Some(strength)) => format!(", strength {strength}"),
        _ => String::new(),
    };
    let mut lines = vec![format!(
        "Found a note: {}{detail}, {}",
        found.mode, found.cipher
    )];
    lines.push(match found.compression {
        Compression::None => "Stored uncompressed".to_string(),
        used => format!("Compressed with {used}"),
    });
    if let NoteKind::File { name } = &found.note.kind {
        lines.push(format!(
            "It is a file: {name} ({} bytes). Use Save as\u{2026} to keep it.",
            found.note.data.len()
        ));
    }
    Feedback {
        tone: Tone::Good,
        lines,
    }
}

fn required(value: &str, missing: &str) -> Result<PathBuf, String> {
    match value.trim() {
        "" => Err(missing.to_string()),
        path => Ok(expand(path)),
    }
}

/// Expand a leading `~/`, since a typed path never went through a shell.
pub fn expand(path: &str) -> PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}
