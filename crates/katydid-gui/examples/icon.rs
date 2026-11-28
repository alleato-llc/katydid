//! Write the app icon as a PNG: `icon <out.png> <size>`.
//!
//! The icon's one source is `web/public/favicon.svg`; this draws it exactly
//! as the app does (`katydid_gui::icon`), for the places that need a
//! raster file. `scripts/icon.sh` runs it.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, size] = args.as_slice() else {
        eprintln!("usage: icon <out.png> <size>");
        return ExitCode::FAILURE;
    };
    let Ok(size) = size.parse::<u32>() else {
        eprintln!("icon: size must be a number of pixels, not {size:?}");
        return ExitCode::FAILURE;
    };
    let Some(png) = katydid_gui::icon::png(size) else {
        eprintln!("icon: the SVG did not draw at {size} pixels");
        return ExitCode::FAILURE;
    };
    if let Err(e) = std::fs::write(out, png) {
        eprintln!("icon: {out}: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
