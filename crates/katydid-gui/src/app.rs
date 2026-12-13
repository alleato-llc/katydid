//! State and behaviour. No iced runtime, no I/O except through [`Effect`]s
//! and the injected [`Dialogs`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::text_editor;
use katydid_core::files::{
    self, HideForm, HideRequest, NoteSource, RemoveForm, RemoveRequest, RemoveTarget,
};
use katydid_core::report;
use katydid_core::Compression;
use katydid_core::MediaType;
use katydid_core::{
    Cipher, CoverInfo, Format, HideOptions, HideReport, KdfCost, Mode, NoteKind, Revealed,
};
use katydid_core::{Probe, RemoveReport};
use rime::theme::{Accent, Appearance, Palette};
use rime::widgets::{SecretHandle, Texture};
use zeroize::Zeroizing;

use crate::look::Look;
use crate::shot;

/// Longest side of the preview texture. The engine always works on the full
/// image; this only bounds what is uploaded to the GPU.
const PREVIEW_MAX: u32 = 1400;

/// What the appearance picker offers, as it names them.
pub fn appearance_names() -> Vec<&'static str> {
    Appearance::ALL.iter().map(|a| a.name()).collect()
}

/// What the accent colour picker offers, as it names them.
pub fn accent_names() -> Vec<&'static str> {
    Accent::ALL.iter().map(|a| a.name()).collect()
}

/// What the window's own title bar asks of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    /// A press on the bar's empty part: move the window.
    Drag,
    Close,
    Minimize,
    /// The zoom button, or a double-click on the bar.
    Zoom,
}

/// Longest note text that is compressed in the UI to keep the capacity meter
/// exact. Past this the meter shows the uncompressed size, which can only
/// overestimate.
const MEASURE_INLINE_LIMIT: usize = 256 * 1024;

/// Typed edits between two measurements of the note text. Compressing at the
/// default's strength costs milliseconds per kilobyte, too much for every
/// key; in between, the meter adds what was typed since to the last
/// measurement. That is close but not a bound (a few new characters can grow
/// Brotli's output by more than their own length), so a paste, and every key
/// while the note is within `MEASURE_MARGIN` of the capacity, is measured at
/// once: the meter is exact wherever "fits" and "does not" are close.
const MEASURE_EVERY: u32 = 8;

/// How near the capacity the estimate must come before every edit is
/// measured. Generous on purpose: one key can move a measurement by
/// hundreds of bytes (a letter outside hex's sixteen grows Brotli's output
/// for a 57 KB hex note by 443). Hiding still checks the real size.
const MEASURE_MARGIN: u64 = 1024;

/// The two screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Hide,
    Reveal,
    Remove,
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

/// What hiding the current note will do to it, worked out ahead of time so
/// the form can say so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measure {
    /// The algorithm it will be stored in.
    pub compression: Compression,
    /// Its content's size after compression.
    pub packed_bytes: usize,
    /// Its content's size before, when it was measured.
    pub raw_bytes: u64,
    /// What it will be recorded as holding.
    pub media_type: MediaType,
}

impl Measure {
    fn of(data: &[u8], name: Option<&str>, choice: Compression) -> Self {
        let (compression, packed_bytes) = katydid_core::compress::packed_len(data, choice);
        Measure {
            compression,
            packed_bytes,
            raw_bytes: data.len() as u64,
            media_type: MediaType::detect(data, name),
        }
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
    /// What shows without a password; looked for only on the Reveal tab.
    pub probe: Option<Probe>,
}

/// A preview held in state: the texture is built once, when the pixels arrive.
pub struct Preview {
    pub path: PathBuf,
    pub info: CoverInfo,
    pub probe: Option<Probe>,
    pub texture: Texture,
}

/// What a finished hide reports back.
#[derive(Debug)]
pub struct HideDone {
    pub report: HideReport,
    pub output: PathBuf,
    pub requested: HideOptions,
}

/// What a finished removal reports back.
#[derive(Debug)]
pub struct RemoveDone {
    pub report: RemoveReport,
    pub output: PathBuf,
    pub in_place: bool,
}

/// Everything that can happen.
#[derive(Clone, Debug)]
pub enum Message {
    Tab(Tab),
    Appearance(Appearance),
    Accent(Accent),
    /// How much of the system's material shows through the window, from 0
    /// (solid) to 1, as the slider gives it; kept as a whole percentage.
    Translucency(f32),
    /// The operating system's appearance: `true` for dark.
    SystemAppearance(bool),
    /// The window exists; time to ask for its native material.
    WindowOpened(iced::window::Id),
    /// A file is being dragged over the window.
    FileHovered,
    /// The drag left, or ended without a drop.
    FileHoverEnded,
    /// A file was dropped on the window.
    FileDropped(PathBuf),
    /// Whether the native window material is in place.
    Material(bool),
    /// The drawn title bar asks the window to move, close, minimize or zoom.
    Window(WindowAction),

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
    Measured(PathBuf, Compression, Option<Measure>),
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
    RemoveImage(String),
    BrowseRemoveImage,
    /// Write the cleaned image over the original (`true`) or as a copy.
    RemoveInPlace(bool),
    RemoveOutput(String),
    BrowseRemoveOutput,
    RemoveReplace,
    Remove,
    Removed(Result<Arc<RemoveDone>, String>),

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
    /// Ask the platform for the native window material, and make it light
    /// (`Some(false)`), dark (`Some(true)`) or as the system is (`None`).
    ApplyMaterial(iced::window::Id, Option<bool>),
    /// The appearance changed: tell the material, which is already there.
    MaterialAppearance(iced::window::Id, Option<bool>),
    /// Carry out what the title bar asked of the window.
    Window(iced::window::Id, WindowAction),
}

/// A blocking unit of work. [`Job::run`] is synchronous and self-contained,
/// which is what lets tests execute it inline.
pub enum Job {
    Hide(Box<HideRequest>),
    Reveal {
        image: PathBuf,
        password: Zeroizing<Vec<u8>>,
    },
    Remove(Box<RemoveRequest>),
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
            Job::Remove(request) => Message::Removed(
                files::remove_file(&request)
                    .map(|report| {
                        Arc::new(RemoveDone {
                            report,
                            output: request.output.clone(),
                            in_place: request.in_place,
                        })
                    })
                    .map_err(|e| e.to_string()),
            ),
            Job::Load { tab, path } => {
                Message::Loaded(tab, load(&path, tab == Tab::Reveal).map(Arc::new))
            }
            Job::Measure { path, compression } => {
                let name = path.file_name().and_then(|n| n.to_str());
                let measured = std::fs::read(&path)
                    .ok()
                    .map(|data| Measure::of(&data, name, compression));
                Message::Measured(path, compression, measured)
            }
        }
    }
}

fn load(path: &Path, probe: bool) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // A failed probe is not worth failing the preview over.
    let probe = probe.then(|| katydid_core::probe(&bytes).ok()).flatten();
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
        probe,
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
    /// Light, dark or as the system is.
    pub appearance: Appearance,
    /// The accent colour.
    pub accent: Accent,
    /// How much of the system's material the person wants through the
    /// window, as a percentage; `None` is the palette's own amount
    /// ([`App::translucency`]). Whether it shows also needs the material in
    /// place ([`App::translucent`]).
    pub translucency: Option<u8>,
    /// Whether the OS is in dark appearance; decides the System appearance.
    pub system_dark: bool,
    /// Set by the screenshot harness: ignore what the OS reports.
    pub appearance_pinned: bool,
    /// The window, once it has opened.
    window: Option<iced::window::Id>,
    /// The native window material is in place behind the content.
    pub material: bool,
    /// The window draws its own title bar, where the system's is hidden
    /// (macOS).
    pub title_bar: bool,

    pub cover: String,
    pub note_input: NoteInput,
    pub note_text: text_editor::Content,
    pub note_file: String,
    pub format: Format,
    pub mode: Mode,
    pub cipher: Cipher,
    pub cost: CostChoice,
    pub compression: Compression,
    /// What hiding will do to the current note (algorithm, compressed size,
    /// detected type), when that has been worked out. `None` falls back to
    /// the uncompressed size.
    packed: Option<Measure>,
    /// Edits to the note text since it was last measured.
    edits_unmeasured: u32,
    pub bits: u8,
    pub quality: u8,
    pub strength: u8,
    pub output: String,
    /// The user typed or picked the output; stop deriving it from the cover.
    output_custom: bool,
    /// The user picked the output format, so it no longer follows the cover.
    format_custom: bool,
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

    pub remove_image: String,
    pub remove_password: SecretHandle,
    /// Replace the original instead of writing a copy.
    pub remove_in_place: bool,
    /// Where the clean copy goes; blank for the default name.
    pub remove_output: String,
    /// An output path the Save dialog confirmed, which may be overwritten.
    remove_confirmed: Option<PathBuf>,
    pub remove_replace: bool,
    pub remove_feedback: Option<Feedback>,
    pub remove_preview: Option<Preview>,

    /// The tab whose job is running, if any.
    pub working: Option<Tab>,
    /// A file is being dragged over the window right now.
    pub drop_hover: bool,
    pub shot: Option<shot::Shot>,
    dialogs: Box<dyn Dialogs>,
    /// Where the appearance and accent are remembered; `None` to not
    /// persist.
    theme_file: Option<PathBuf>,
}

impl App {
    /// A fresh window. `theme_file`, if given, is read now (a file from
    /// before the appearance setting, naming a theme, reads too) and written
    /// whenever the appearance or accent changes.
    pub fn new(dialogs: Box<dyn Dialogs>, theme_file: Option<PathBuf>) -> Self {
        let look = theme_file
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|text| Look::parse(&text))
            .unwrap_or_default();
        let defaults = HideOptions::default();
        App {
            tab: Tab::Hide,
            appearance: look.appearance,
            accent: look.accent,
            translucency: look.translucency,
            system_dark: false,
            appearance_pinned: false,
            window: None,
            material: false,
            title_bar: crate::native::TITLE_BAR,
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
            edits_unmeasured: 0,
            bits: defaults.lsb_bits,
            quality: defaults.quality,
            strength: defaults.strength,
            output: String::new(),
            output_custom: false,
            format_custom: false,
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
            remove_image: String::new(),
            remove_password: SecretHandle::new(),
            remove_in_place: false,
            remove_output: String::new(),
            remove_confirmed: None,
            remove_replace: false,
            remove_feedback: None,
            remove_preview: None,
            working: None,
            drop_hover: false,
            shot: None,
            dialogs,
            theme_file,
        }
    }

    /// The active rime palette: macOS's light or dark, with the accent.
    pub fn palette(&self) -> Palette {
        self.appearance.palette(self.system_dark, self.accent)
    }

    /// The appearance and accent, as they are saved.
    pub fn look(&self) -> Look {
        Look {
            appearance: self.appearance,
            accent: self.accent,
            translucency: self.translucency,
        }
    }

    /// The name iced's theme is given: the appearance and accent it shows.
    pub fn theme_name(&self) -> String {
        format!("{} {}", self.appearance.name(), self.accent.name())
    }

    /// How see-through the window is painted over the material, from 0
    /// (solid) to 1: the chosen percentage, or the palette's own amount.
    pub fn translucency(&self) -> f32 {
        self.palette().translucency(self.translucency)
    }

    /// Whether the window background should let the native material show:
    /// whenever it is in place and the translucency is above 0. A
    /// chosen Light or Dark tells the material to match
    /// ([`Effect::MaterialAppearance`]), so every appearance sits on its own.
    /// The material stays applied at 0, under the painted background, so
    /// raising it again needs no restart.
    pub fn translucent(&self) -> bool {
        self.material && self.translucency() > 0.0
    }

    /// Write the look to the theme file, if there is one. Losing it costs
    /// only the next launch's look, so a failure is not reported.
    fn save_look(&self) {
        if let Some(path) = &self.theme_file {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, self.look().to_text());
        }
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
            // Detected at hide time, the same way the form previews it.
            media_type: None,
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
        let content = self.packed_estimate(raw).map_or(raw, |(_, packed)| packed);
        content + name + katydid_core::overhead(self.cipher) as u64
    }

    /// What compression will do to the current note, if known: the algorithm
    /// and the content's size before and after.
    pub fn packing(&self) -> Option<(Compression, u64, u64)> {
        let raw = match self.note_input {
            NoteInput::Text => self.note_text_trimmed().len() as u64,
            NoteInput::File => self.note_file_len?,
        };
        let (compression, packed) = self.packed_estimate(raw)?;
        Some((compression, raw, packed))
    }

    /// The last measurement, carried forward to a note that is now `raw`
    /// bytes: whatever was added since is counted as if it did not compress
    /// (see [`MEASURE_EVERY`] for why that is close, not exact). The default
    /// never stores more than the raw size, so it is capped there.
    fn packed_estimate(&self, raw: u64) -> Option<(Compression, u64)> {
        let measure = self.packed.as_ref()?;
        let mut packed = measure.packed_bytes as u64 + raw.saturating_sub(measure.raw_bytes);
        if matches!(self.compression, Compression::Default | Compression::None) {
            packed = packed.min(raw);
        }
        Some((measure.compression, packed))
    }

    /// The type the current note will be recorded as, if worked out.
    pub fn detected_type(&self) -> Option<&MediaType> {
        self.packed.as_ref().map(|m| &m.media_type)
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
        self.edits_unmeasured = 0;
        match self.note_input {
            NoteInput::Text => {
                let text = self.note_text_trimmed();
                if text.len() <= MEASURE_INLINE_LIMIT {
                    self.packed = Some(Measure::of(text.as_bytes(), None, self.compression));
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
            Message::Appearance(appearance) => {
                self.appearance = appearance;
                self.save_look();
                if let (Some(id), true) = (self.window, self.material) {
                    return vec![Effect::MaterialAppearance(id, appearance.forced())];
                }
            }
            Message::Accent(accent) => {
                self.accent = accent;
                self.save_look();
            }
            Message::Translucency(amount) => {
                // In range by construction, so the cast cannot truncate.
                self.translucency = Some((amount.clamp(0.0, 1.0) * 100.0).round() as u8);
                self.save_look();
            }

            Message::SystemAppearance(dark) => {
                if !self.appearance_pinned {
                    self.system_dark = dark;
                }
            }

            Message::WindowOpened(id) => {
                self.window = Some(id);
                let mut effects = Vec::new();
                // The harness captures the framebuffer, where a background
                // left to the OS would simply be missing.
                if self.shot.is_none() {
                    effects.push(Effect::ApplyMaterial(id, self.appearance.forced()));
                }
                return effects;
            }
            Message::Material(applied) => self.material = applied,
            Message::Window(action) => {
                if let Some(id) = self.window {
                    return vec![Effect::Window(id, action)];
                }
            }

            Message::FileHovered => self.drop_hover = true,
            Message::FileHoverEnded => self.drop_hover = false,
            Message::FileDropped(path) => {
                self.drop_hover = false;
                // One image, ready on every tab: as the cover to hide in,
                // and as the image to reveal from or remove from. Whichever
                // the user meant, it is already there.
                let path = path.display().to_string();
                let mut effects = self.set_cover(path.clone());
                effects.extend(self.set_image(path.clone()));
                effects.extend(self.set_remove_image(path));
                return effects;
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
                // Caret moves, selections and scrolling leave the text alone.
                let edit = match &action {
                    text_editor::Action::Edit(edit) => {
                        Some(matches!(edit, text_editor::Edit::Paste(_)))
                    }
                    _ => None,
                };
                self.note_text.perform(action);
                if let Some(paste) = edit {
                    self.edits_unmeasured += 1;
                    // Unmeasured is cheap to fix while the note is short,
                    // and above the limit `remeasure` compresses nothing.
                    let near_full = self.capacity().is_some_and(|capacity| {
                        self.estimated_bytes() + MEASURE_MARGIN >= capacity as u64
                    });
                    let due = paste
                        || near_full
                        || self.packed.is_none()
                        || self.edits_unmeasured >= MEASURE_EVERY;
                    if due {
                        return self.remeasure();
                    }
                }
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
                self.format_custom = true;
                self.set_format(format);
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

            Message::RemoveImage(path) => return self.set_remove_image(path),
            Message::BrowseRemoveImage => {
                if let Some(path) = self.dialogs.open("Choose an image to remove the note from") {
                    return self.set_remove_image(path.display().to_string());
                }
            }
            Message::RemoveInPlace(in_place) => self.remove_in_place = in_place,
            Message::RemoveOutput(path) => {
                self.remove_output = path;
                self.remove_confirmed = None;
            }
            Message::BrowseRemoveOutput => {
                let suggested = self
                    .remove_request()
                    .map(|r| r.output)
                    .unwrap_or_else(|_| "clean.webp".into());
                if let Some(path) = self.dialogs.save("Save the clean image as", &suggested) {
                    self.remove_output = path.display().to_string();
                    self.remove_confirmed = Some(path);
                }
            }
            Message::RemoveReplace => self.remove_replace = !self.remove_replace,
            Message::Remove => return self.start_remove(),
            Message::Removed(result) => {
                self.working = None;
                match result {
                    Ok(done) => {
                        self.remove_feedback = Some(Feedback {
                            tone: Tone::Good,
                            lines: report::remove_lines(&done.report, &done.output, done.in_place),
                        });
                        // An image replaced in place is a different picture
                        // now, if only by a few bits: show what is on disk.
                        if done.in_place {
                            return load_if_file(Tab::Remove, &self.remove_image);
                        }
                    }
                    Err(message) => self.remove_feedback = Some(Feedback::bad(message)),
                }
            }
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

    fn set_format(&mut self, format: Format) {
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

    fn set_cover(&mut self, path: String) -> Vec<Effect> {
        self.cover = path;
        self.cover_preview = None;
        // What goes in is what comes out, until the user says otherwise.
        if !self.format_custom && !self.cover.trim().is_empty() {
            self.set_format(files::format_for_cover(&expand(&self.cover)));
        }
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
            Tab::Remove => (
                &self.remove_image,
                &mut self.remove_preview,
                &mut self.remove_feedback,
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
                    probe: loaded.probe,
                    texture: Texture::new(pixels),
                });
            }
            Err(message) => *feedback = Some(Feedback::bad(message)),
        }
    }

    /// Validate the hide form into a request, or say what is missing.
    pub fn hide_request(&self) -> Result<HideRequest, String> {
        // Everything but the first two checks is the shared layer's: what is
        // valid, and where the output goes, is decided in one place for all
        // three frontends.
        files::required(&self.cover, "Choose a cover image.").map_err(|e| e.to_string())?;
        let note = match self.note_input {
            NoteInput::Text => {
                let text = self.note_text_trimmed();
                // A form nicety of the window: an empty editor is far more
                // likely an oversight than a wish to hide nothing.
                if text.is_empty() {
                    return Err("Type a note to hide.".into());
                }
                NoteSource::Text(text)
            }
            NoteInput::File => NoteSource::File(self.note_file.trim().into()),
        };
        // A path the Save dialog confirmed may be replaced without the switch.
        let confirmed =
            self.output_confirmed.as_deref() == Some(files::expand(&self.output).as_path());
        HideForm {
            cover: self.cover.clone(),
            output: self.output.clone(),
            note,
            // The field is not shown without a cipher, so what it may still
            // hold from before is not part of this form.
            password: Zeroizing::new(if self.cipher.needs_password() {
                self.hide_password.with_bytes(|bytes| bytes.to_vec())
            } else {
                Vec::new()
            }),
            options: self.options(),
            overwrite: self.replace || confirmed,
        }
        .plan()
        .map_err(|e| e.to_string())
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

    fn set_remove_image(&mut self, path: String) -> Vec<Effect> {
        self.remove_image = path;
        self.remove_preview = None;
        self.remove_feedback = None;
        load_if_file(Tab::Remove, &self.remove_image)
    }

    /// Validate the remove form into a request, or say what is missing.
    pub fn remove_request(&self) -> Result<RemoveRequest, String> {
        let target = if self.remove_in_place {
            RemoveTarget::InPlace
        } else {
            RemoveTarget::SaveAs(self.remove_output.clone())
        };
        // A path the Save dialog confirmed may be replaced without the switch.
        let confirmed =
            self.remove_confirmed.as_deref() == Some(files::expand(&self.remove_output).as_path());
        RemoveForm {
            image: self.remove_image.clone(),
            target,
            password: Zeroizing::new(self.remove_password.with_bytes(|bytes| bytes.to_vec())),
            quality: katydid_core::DEFAULT_QUALITY,
            overwrite: self.remove_replace || confirmed,
        }
        .plan()
        .map_err(|e| e.to_string())
    }

    fn start_remove(&mut self) -> Vec<Effect> {
        if self.working.is_some() {
            return Vec::new();
        }
        match self.remove_request() {
            Ok(request) => {
                self.working = Some(Tab::Remove);
                self.remove_feedback = None;
                vec![Effect::Job(Job::Remove(Box::new(request)))]
            }
            Err(message) => {
                self.remove_feedback = Some(Feedback::bad(message));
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
        // A text note is offered a name with its type's extension.
        let text_name = format!("note.{}", found.media_type.extension().unwrap_or("txt"));
        let name = match &found.note.kind {
            NoteKind::File { name } => name.as_str(),
            NoteKind::Text => text_name.as_str(),
        };
        let suggested = expand(&self.image).with_file_name(name);
        let Some(path) = self.dialogs.save("Save the note as", &suggested) else {
            return;
        };
        // The Save dialog already asked about replacing an existing file.
        let mut feedback = reveal_feedback(&found);
        match files::save_note(&found, Some(&path), Path::new("."), true) {
            Ok(saved) => feedback.lines.push(report::saved_line(&found, &saved)),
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

// The sentences are the engine's `report` module's, the same ones the CLI
// and TUI show.

fn hide_feedback(done: &HideDone) -> Feedback {
    Feedback {
        tone: Tone::Good,
        lines: report::hide_lines(&done.report, &done.output, &done.requested),
    }
}

fn reveal_feedback(found: &Revealed) -> Feedback {
    let mut lines = report::reveal_lines(found);
    if found.note.file_name().is_some() {
        // A file is not written until the user says where.
        lines.push("Use Save as\u{2026} to keep it.".into());
    }
    Feedback {
        tone: Tone::Good,
        lines,
    }
}

fn required(value: &str, missing: &str) -> Result<PathBuf, String> {
    files::required(value, missing).map_err(|e| e.to_string())
}

/// A path as typed in a field; see [`files::expand`].
pub fn expand(path: &str) -> PathBuf {
    files::expand(path)
}
