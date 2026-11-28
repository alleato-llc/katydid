//! What to tell the user, in words.
//!
//! All three frontends report the same facts after hiding, revealing or
//! inspecting. The sentences live here so they say the same thing everywhere
//! and a change to one is a change to all: the CLI prints these lines, the
//! TUI and GUI show them.
//!
//! The first line of each report is the outcome; the rest are detail.

use std::path::Path;

use crate::codec::Codec;
use crate::{
    Compression, CoverInfo, Format, HideOptions, HideReport, Mode, NoteKind, Probe, RemoveReport,
    Revealed,
};

/// Whether hiding had to use a higher quality or strength than was asked
/// for, so that the note survives its own lossy encoding.
pub fn was_escalated(report: &HideReport, requested: &HideOptions) -> bool {
    report.mode == Mode::Robust
        && (report.quality != Some(requested.quality)
            || report.strength != Some(requested.strength))
}

/// The report after hiding a note in `output`.
pub fn hide_lines(report: &HideReport, output: &Path, requested: &HideOptions) -> Vec<String> {
    let mut lines = vec![format!("Hidden in {}", output.display())];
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
    lines.push(format!(
        "Note: {} ({}), {}",
        report.media_type.label(),
        report.media_type,
        report.compression_summary()
    ));
    if let Some(quality) = report.quality {
        let strength = report
            .strength
            .map(|s| format!(", strength {s}"))
            .unwrap_or_default();
        lines.push(format!("Written at quality {quality}{strength}"));
    }
    if was_escalated(report, requested) {
        lines.push("Quality or strength was raised so the note survives encoding.".into());
    }
    lines
}

/// The report after revealing a note.
pub fn reveal_lines(found: &Revealed) -> Vec<String> {
    let detail = match (found.mode, found.detail) {
        (Mode::Lsb, Some(bits)) => format!(", {bits} bit(s) per sample"),
        (Mode::Robust, Some(strength)) => format!(", strength {strength}"),
        _ => String::new(),
    };
    let mut lines = vec![format!(
        "Found a note: {}{detail}, {}",
        found.mode, found.cipher
    )];
    lines.push(format!(
        "{} ({}), {}",
        found.media_type.label(),
        found.media_type,
        match found.compression {
            Compression::None => "stored uncompressed".to_string(),
            used => format!("compressed with {used}"),
        }
    ));
    if let NoteKind::File { name } = &found.note.kind {
        lines.push(format!(
            "It is a file: {name} ({} bytes)",
            found.note.data.len()
        ));
    }
    lines
}

/// The line after a revealed note has been saved to `path`.
pub fn saved_line(found: &Revealed, path: &Path) -> String {
    format!(
        "Saved {} bytes to {}",
        found.note.data.len(),
        path.display()
    )
}

/// The report after removing a note and writing the image to `output`.
pub fn remove_lines(report: &RemoveReport, output: &Path, in_place: bool) -> Vec<String> {
    let mut lines = vec![if in_place {
        format!("Removed the note from {}", output.display())
    } else {
        format!(
            "Removed the note; saved a clean copy to {}",
            output.display()
        )
    }];
    let places: Vec<&str> = report.removed.iter().map(|mode| mode.label()).collect();
    lines.push(format!("It was hidden in: {}", places.join(", then ")));
    lines.push(if let Some(quality) = report.quality {
        format!("The image was encoded again at quality {quality}, which costs a little detail.")
    } else if report.removed.contains(&Mode::Lsb) {
        "Only the bits that carried the note were changed.".to_string()
    } else {
        "The picture itself was not touched.".to_string()
    });
    lines
}

/// What to tell someone about an image before they have given a password:
/// a short verdict, then a sentence.
pub fn probe_lines(probe: Probe) -> (&'static str, &'static str) {
    match probe {
        Probe::OpenNote(_) => (
            "A note is here",
            "This image holds a note that needs no password. Press Reveal to read it.",
        ),
        Probe::Attached => (
            "Something is here",
            "There is something tucked into this file beside the picture. If it is a note, its password will open it.",
        ),
        Probe::NoSign => (
            "Nothing shows",
            "No sign of a note without a password. One hidden in the pixels only shows itself to the right password.",
        ),
    }
}

/// The report after inspecting a cover.
pub fn inspect_lines(info: &CoverInfo) -> Vec<String> {
    let alpha = if info.has_alpha {
        ", has transparency"
    } else {
        ""
    };
    let mut lines = vec![
        format!(
            "{}  {} x {}{alpha}",
            info.source_format, info.width, info.height
        ),
        "Capacity in bytes of embedded data:".to_string(),
    ];
    // Which outputs each pixel mode can be written to comes from the codecs,
    // so a new format shows up here without this sentence being edited.
    let written_by = |can: fn(&dyn Codec) -> bool| {
        Format::ALL
            .iter()
            .filter(|f| can(f.codec()))
            .map(|f| f.codec().label())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let lossless = written_by(|c| c.has_lossless());
    let lossy = written_by(|c| c.has_lossy());
    for (i, bytes) in info.lsb_bytes.iter().enumerate() {
        lines.push(format!(
            "  Lossless, {} bit(s) per sample   {bytes:>10}   ({lossless})",
            i + 1
        ));
    }
    for (i, bytes) in info.robust_bytes.iter().enumerate() {
        lines.push(format!(
            "  Lossy, strength {}               {bytes:>10}   ({lossy})",
            i + 1
        ));
    }
    lines.push("  Container                        unlimited".to_string());
    lines
}

/// A revealed note made safe to show on a terminal or in a terminal UI.
///
/// The note came out of an image someone else may have made, and a terminal
/// obeys what it is sent: an escape sequence can retitle the window, clear
/// the screen to fake what came before, or (OSC 52) write the clipboard. So
/// every control character but newline and tab is shown as an escape
/// (`\u{1b}`), as are the bidirectional overrides that make text read in a
/// different order than it is stored, and bytes that are not UTF-8 are shown
/// as `\xNN`. Bytes going to a pipe or a file are left exact; this is only
/// for what a person reads.
pub fn for_terminal(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len());
    for chunk in data.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '\n' || c == '\t' || !(c.is_control() || is_bidi_control(c)) {
                out.push(c);
            } else {
                out.extend(c.escape_unicode());
            }
        }
        for byte in chunk.invalid() {
            out.push_str(&format!("\\x{byte:02x}"));
        }
    }
    out
}

/// The Unicode bidirectional embedding, override and isolate controls, and
/// the marks: invisible characters that reorder or disguise the text around
/// them.
pub(crate) fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
