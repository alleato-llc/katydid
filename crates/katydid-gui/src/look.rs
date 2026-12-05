//! How the window looks: rime's one macOS look, shared by the house apps,
//! chosen by an [`Appearance`] (System, Light or Dark) and an [`Accent`]
//! colour, whether the system's frosted material shows through the window,
//! and the small file they are remembered in.
//!
//! The file once held a theme name from rime's catalog; such a file still
//! reads, as the appearance nearest to that theme.

use rime::theme::{builtin_themes, Accent, Appearance};

/// The window's look. The default is macOS's own: the system's appearance,
/// in blue, over the system's material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub appearance: Appearance,
    pub accent: Accent,
    /// The window's background is the system's material, where there is
    /// one, rather than painted.
    pub translucent: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            appearance: Appearance::default(),
            accent: Accent::default(),
            translucent: true,
        }
    }
}

const APPEARANCE_KEY: &str = "appearance";
const ACCENT_KEY: &str = "accent";
const TRANSLUCENT_KEY: &str = "translucent";

impl Look {
    /// Read a saved look. Never fails: what it cannot read falls back to the
    /// default, setting by setting.
    pub fn parse(text: &str) -> Look {
        let mut look = Look::default();
        let mut keyed = false;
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
                TRANSLUCENT_KEY => {
                    if let Ok(translucent) = value.parse() {
                        look.translucent = translucent;
                    }
                }
                _ => {}
            }
        }
        if !keyed {
            look.appearance = from_theme(text.trim());
        }
        look
    }

    /// The file's text, which [`Look::parse`] reads back.
    pub fn to_text(self) -> String {
        format!(
            "{APPEARANCE_KEY} = {}\n{ACCENT_KEY} = {}\n{TRANSLUCENT_KEY} = {}\n",
            self.appearance.name(),
            self.accent.name(),
            self.translucent
        )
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
