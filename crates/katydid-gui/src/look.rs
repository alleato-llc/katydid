//! How the window looks: rime's one macOS look, shared by the house apps,
//! chosen by an [`Appearance`] (System, Light or Dark) and an [`Accent`]
//! colour, how much of the system's frosted material shows through the
//! window, and the small file they are remembered in.
//!
//! The file once held a theme name from rime's catalog; such a file still
//! reads, as the appearance nearest to that theme.

use rime::theme::{builtin_themes, Accent, Appearance};

/// The window's look. The default is macOS's own: the system's appearance,
/// in blue, over the system's material at the palette's own translucency.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub appearance: Appearance,
    pub accent: Accent,
    /// How much of the system's material shows through the window, where
    /// there is one, as a percentage: 0 is a painted, solid window. `None`
    /// is the palette's own amount ([`rime::theme::Palette::translucency`]).
    pub translucency: Option<u8>,
}

const APPEARANCE_KEY: &str = "appearance";
const ACCENT_KEY: &str = "accent";
const TRANSLUCENCY_KEY: &str = "translucency";
/// The on/off switch the percentage replaced; read so its choice survives.
const OLD_TRANSLUCENT_KEY: &str = "translucent";

impl Look {
    /// Read a saved look. Never fails: what it cannot read falls back to the
    /// default, setting by setting.
    pub fn parse(text: &str) -> Look {
        let mut look = Look::default();
        let mut keyed = false;
        // The old switch counts only where the file has no percentage.
        let mut amount = None;
        let mut switch = None;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            keyed = true;
            let value = value.trim();
            match key.trim() {
                APPEARANCE_KEY => {
                    if let Some(appearance) = appearance_named(value) {
                        look.appearance = appearance;
                    }
                }
                ACCENT_KEY => {
                    if let Some(accent) = accent_named(value) {
                        look.accent = accent;
                    }
                }
                TRANSLUCENCY_KEY => {
                    amount = Some(value.parse::<u8>().ok().filter(|&p| p <= 100));
                }
                OLD_TRANSLUCENT_KEY => switch = value.parse::<bool>().ok(),
                _ => {}
            }
        }
        look.translucency = match (amount, switch) {
            (Some(amount), _) => amount,
            // Off was a solid window; on was the palette's own amount.
            (None, Some(false)) => Some(0),
            (None, _) => None,
        };
        if !keyed {
            look.appearance = from_theme(text.trim());
        }
        look
    }

    /// The file's text, which [`Look::parse`] reads back.
    /// The palette's own translucency is left out, so it follows the palette.
    pub fn to_text(self) -> String {
        let mut text = format!(
            "{APPEARANCE_KEY} = {}\n{ACCENT_KEY} = {}\n",
            self.appearance.name(),
            self.accent.name(),
        );
        if let Some(percent) = self.translucency {
            text.push_str(&format!("{TRANSLUCENCY_KEY} = {percent}\n"));
        }
        text
    }
}

/// The appearance a settings screen calls `name`.
pub fn appearance_named(name: &str) -> Option<Appearance> {
    Appearance::ALL.into_iter().find(|a| a.name() == name)
}

/// The accent a settings screen calls `name`.
pub fn accent_named(name: &str) -> Option<Accent> {
    Accent::ALL.into_iter().find(|a| a.name() == name)
}

/// The appearance that stands in for a theme the window used to offer:
/// "System" stays System, and a catalog theme becomes Light or Dark as it
/// was light or dark. Anything else is the default.
fn from_theme(name: &str) -> Appearance {
    if name == Appearance::System.name() {
        return Appearance::System;
    }
    builtin_themes()
        .iter()
        .find(|(theme, _, _)| *theme == name)
        .map(|&(_, _, dark)| {
            if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            }
        })
        .unwrap_or_default()
}
