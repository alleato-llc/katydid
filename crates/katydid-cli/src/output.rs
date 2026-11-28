//! Rendering results: for a person, or as JSON.
//!
//! The words a person reads come from the engine's `report` module, the same
//! sentences the TUI and GUI show; this module only decides which stream
//! they go to. A status report goes to stderr, so it never mixes with a
//! note written to stdout. JSON, and `inspect`'s answer (which *is* the
//! result), go to stdout.

use std::path::Path;

use katydid_core::{
    report, Cipher, CoverInfo, HideOptions, HideReport, NoteKind, RemoveReport, Revealed,
};

use crate::json;

/// After `hide`.
pub fn hidden(report: &HideReport, output: &Path, requested: &HideOptions, as_json: bool) {
    if !as_json {
        for line in report::hide_lines(report, output, requested) {
            eprintln!("{line}");
        }
        return;
    }
    let mut o = json::Object::new();
    o.str("output", &output.display().to_string());
    o.str("format", report.format.id());
    o.str("mode", report.mode.id());
    o.str("cipher", report.cipher.id());
    o.str("type", report.media_type.mime());
    o.str("compression", report.compression.id());
    o.num("note_bytes", report.note_bytes as u64);
    o.num("packed_bytes", report.packed_bytes as u64);
    o.num("width", u64::from(report.width));
    o.num("height", u64::from(report.height));
    o.num("embedded_bytes", report.embedded_bytes as u64);
    o.opt_num("capacity_bytes", report.capacity_bytes.map(|n| n as u64));
    o.opt_num("quality", report.quality.map(u64::from));
    o.opt_num("strength", report.strength.map(u64::from));
    o.opt_num("lsb_bits", report.lsb_bits.map(u64::from));
    o.bool("reencoded", report.reencoded);
    o.bool("escalated", report::was_escalated(report, requested));
    println!("{}", o.finish());
}

/// After `reveal`. `saved` is where the note was written, if it was.
pub fn revealed(found: &Revealed, saved: Option<&Path>, as_json: bool) {
    if !as_json {
        for line in report::reveal_lines(found) {
            eprintln!("{line}");
        }
        if let Some(path) = saved {
            eprintln!("{}", report::saved_line(found, path));
        }
        return;
    }
    let mut o = json::Object::new();
    o.str("mode", found.mode.id());
    o.str("cipher", found.cipher.id());
    o.str("compression", found.compression.id());
    o.str("type", found.media_type.mime());
    o.num("bytes", found.note.data.len() as u64);
    match &found.note.kind {
        NoteKind::Text => {
            o.str("kind", "text");
            o.str("text", &String::from_utf8_lossy(&found.note.data));
        }
        NoteKind::File { name } => {
            o.str("kind", "file");
            o.str("name", name);
        }
    }
    if let Some(path) = saved {
        o.str("saved", &path.display().to_string());
    }
    println!("{}", o.finish());
}

/// After `remove`.
pub fn removed(report: &RemoveReport, output: &Path, in_place: bool, as_json: bool) {
    if !as_json {
        for line in report::remove_lines(report, output, in_place) {
            eprintln!("{line}");
        }
        return;
    }
    let mut o = json::Object::new();
    o.str("output", &output.display().to_string());
    o.bool("in_place", in_place);
    o.str("format", report.format.id());
    let modes: Vec<&str> = report.removed.iter().map(|mode| mode.id()).collect();
    o.str("removed", &modes.join(","));
    o.num("width", u64::from(report.width));
    o.num("height", u64::from(report.height));
    o.opt_num("quality", report.quality.map(u64::from));
    println!("{}", o.finish());
}

/// After `inspect`.
pub fn inspected(info: &CoverInfo, as_json: bool) {
    if !as_json {
        for line in report::inspect_lines(info) {
            println!("{line}");
        }
        println!(
            "Framing and encryption add {} to {} bytes; a note is compressed first.",
            katydid_core::overhead(Cipher::Aes256Gcm),
            katydid_core::overhead(Cipher::Threefish1024)
        );
        return;
    }
    let mut o = json::Object::new();
    o.str("format", info.source_format);
    o.num("width", u64::from(info.width));
    o.num("height", u64::from(info.height));
    o.bool("has_alpha", info.has_alpha);
    o.nums("lsb_bytes", &info.lsb_bytes);
    o.nums("robust_bytes", &info.robust_bytes);
    println!("{}", o.finish());
}
