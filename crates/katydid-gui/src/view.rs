//! The window, drawn from [`App`]. Layout only: every decision about what is
//! valid or visible is the app's, asked through its methods.

use iced::widget::{column, container, row, scrollable, text, text_editor, Column, Space};
use iced::{Alignment, Border, Color, Element, Length};
use katydid_core::{report, Cipher, Compression, Format, Mode, NoteKind, Probe};
use rime::format::grouped;
use rime::theme::{self, Palette};
use rime::widgets::{
    button, card, checkerboard, image_view, labeled, meter, path_field, pill, section,
    secure_input, segmented, select, slider, stat, status_bar, stepper, title_bar, toggle,
    IconPlace, Scaling,
};

use crate::app::{
    accent_names, appearance_names, App, CostChoice, Feedback, Message, NoteInput, Preview, Tab,
    Tone, WindowAction,
};
use crate::look;

/// Width of each of the header's two look pickers (appearance, accent).
const LOOK_PICKER: f32 = 130.0;
/// The room between them.
const LOOK_GAP: f32 = 12.0;

/// Fraction of capacity past which the meter turns to the warning colour.
const NEARLY_FULL: f32 = 0.85;

/// Build the whole window.
pub fn view(app: &App) -> Element<'_, Message> {
    let p = app.palette();
    // Every rime component below reads its colours from this scope.
    let _scope = theme::enter(p);

    let header = row![]
        .spacing(12)
        .align_y(Alignment::Center)
        .push(text("katydid").size(22).color(p.ink))
        .push(text("hide notes in images").size(13).color(p.muted))
        .push(Space::new().width(Length::Fill))
        .push(segmented(
            &[
                ("Hide", Tab::Hide),
                ("Reveal", Tab::Reveal),
                ("Remove", Tab::Remove),
            ],
            app.tab,
            Message::Tab,
        ))
        .push(Space::new().width(Length::Fill))
        .push(look_settings(app));

    let (form, side) = match app.tab {
        Tab::Hide => (hide_form(app, p), hide_side(app, p)),
        Tab::Reveal => (reveal_form(app, p), reveal_side(app, p)),
        Tab::Remove => (remove_form(app, p), remove_side(app, p)),
    };
    let body = row![
        container(scrollable(card(form)).spacing(6)).width(Length::FillPortion(5)),
        container(card(side))
            .width(Length::FillPortion(4))
            .height(Length::Fill),
    ]
    .spacing(16)
    .height(Length::Fill);

    let translucent = app.translucent();
    let status = match app.working {
        _ if app.drop_hover => "Drop the image to use it on every tab",
        Some(Tab::Hide) => "Hiding\u{2026}",
        Some(Tab::Reveal) => "Looking for a note\u{2026}",
        Some(Tab::Remove) => "Removing the note\u{2026}",
        None => "Ready",
    };
    let mut window = column![];
    // The window's own title bar, where the system's is hidden (macOS): its
    // name, its icon, room to drag it by, and room for the system's own
    // buttons. Over the material it paints nothing, so the window's tint
    // runs to the top edge with no seam.
    if app.title_bar {
        let mut bar = title_bar("katydid")
            .translucent(translucent)
            .system_buttons(true);
        if let Some(icon) = crate::icon::mark() {
            bar = bar.icon(icon).icon_place(IconPlace::End);
        }
        window = window.push(
            bar.on_drag(Message::Window(WindowAction::Drag))
                .on_close(Message::Window(WindowAction::Close))
                .on_minimize(Message::Window(WindowAction::Minimize))
                .on_zoom(Message::Window(WindowAction::Zoom)),
        );
    }
    let window = window
        .push(
            container(column![header, body].spacing(16))
                .padding(18)
                .height(Length::Fill),
        )
        .push(status_bar(
            status,
            concat!("katydid ", env!("CARGO_PKG_VERSION")),
        ));
    container(window)
        // Under the native material the window paints its colour partly
        // see-through, so the frost shows but keeps the palette's tone.
        .style(move |_theme| container::Style {
            background: Some(
                if translucent {
                    p.window_tint(app.translucency())
                } else {
                    p.bg
                }
                .into(),
            ),
            ..container::Style::default()
        })
        .into()
}

/// The window's look, at the header's right: the appearance and accent
/// pickers side by side, the translucency's slider under them.
fn look_settings(app: &App) -> Element<'_, Message> {
    let translucency = app.translucency();
    let appearance = container(labeled(
        "Appearance",
        select(
            appearance_names(),
            Some(app.appearance.name()),
            |name: &'static str| {
                Message::Appearance(look::appearance_named(name).unwrap_or_default())
            },
        )
        .width(Length::Fill),
    ))
    .width(LOOK_PICKER);
    let accent = container(labeled(
        "Accent color",
        select(
            accent_names(),
            Some(app.accent.name()),
            |name: &'static str| Message::Accent(look::accent_named(name).unwrap_or_default()),
        )
        .width(Length::Fill),
    ))
    .width(LOOK_PICKER);
    column![
        row![appearance, accent].spacing(LOOK_GAP),
        labeled(
            "Translucency",
            slider(
                "",
                0.0..=1.0,
                translucency,
                format!("{:.0}%", translucency * 100.0),
                Message::Translucency,
            ),
        ),
    ]
    .spacing(8)
    .width(2.0 * LOOK_PICKER + LOOK_GAP)
    .into()
}

fn hide_form(app: &App, p: Palette) -> Column<'_, Message> {
    let note: Element<'_, Message> = match app.note_input {
        NoteInput::Text => text_editor(&app.note_text)
            .placeholder("Type the note to hide")
            .on_action(Message::NoteEdit)
            .height(110)
            .padding(10)
            .style(theme::editor_style)
            .into(),
        NoteInput::File => path_field(
            "A file to hide",
            &app.note_file,
            Message::NoteFile,
            "Browse\u{2026}",
            Message::BrowseNoteFile,
        ),
    };

    let mut options = column![].spacing(10);
    if app.mode == Mode::Lsb {
        options = options.push(stepper(
            "Bits per sample",
            app.bits.to_string(),
            Message::Bits(app.bits.saturating_sub(1)),
            Message::Bits(app.bits + 1),
        ));
    }
    if app.uses_quality() {
        options = options.push(slider(
            "Quality",
            1.0..=100.0,
            f32::from(app.quality),
            app.quality.to_string(),
            Message::Quality,
        ));
    }
    if app.mode == Mode::Robust {
        options = options.push(stepper(
            "Strength",
            app.strength.to_string(),
            Message::Strength(app.strength.saturating_sub(1)),
            Message::Strength(app.strength + 1),
        ));
    }

    let mut crypto = row![labeled(
        "Cipher",
        select(&Cipher::ALL[..], Some(app.cipher), Message::Cipher).width(Length::Fill)
    )]
    .spacing(12);
    if app.cipher.needs_password() {
        crypto = crypto.push(labeled(
            "Argon2id cost",
            select(&CostChoice::ALL[..], Some(app.cost), Message::Cost).width(Length::Fill),
        ));
    }
    // What compression will do to the note as it stands, beside the control
    // that decides it, so the choice has a visible consequence.
    let packing = match app.packing() {
        Some((Compression::None, raw, _)) => {
            format!("{} bytes, stored uncompressed", grouped(raw))
        }
        Some((used, raw, packed)) if packed < raw => {
            format!("{} bytes, {} after {used}", grouped(raw), grouped(packed))
        }
        Some((used, raw, packed)) => {
            format!(
                "{} bytes, {} after {used} (no saving)",
                grouped(raw),
                grouped(packed)
            )
        }
        None => String::new(),
    };
    // And what it will be recorded as holding, once there is something to look at.
    let detected = match (app.detected_type(), app.packing()) {
        (Some(media_type), Some((_, raw, _))) if raw > 0 => {
            format!("Detected: {}", media_type.label())
        }
        _ => String::new(),
    };
    let compression = row![
        labeled(
            "Compression",
            select(
                &Compression::ALL[..],
                Some(app.compression),
                Message::Compression
            )
            .width(Length::Fill),
        ),
        container(
            column![
                text(detected).size(12).color(p.ink),
                text(packing).size(12).color(p.muted),
            ]
            .spacing(2),
        )
        .width(Length::Fill)
        .padding(iced::Padding::default().top(18)),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let busy = app.working.is_some();
    let action = button::primary(
        if app.working == Some(Tab::Hide) {
            "Hiding\u{2026}"
        } else {
            "Hide note"
        },
        Message::Hide,
    )
    .on_press_maybe((!busy).then_some(Message::Hide));

    let mut form = column![
        labeled(
            "Cover image",
            path_field(
                "WebP, AVIF, PNG or JPEG",
                &app.cover,
                Message::Cover,
                "Browse\u{2026}",
                Message::BrowseCover
            ),
        ),
        column![
            row![
                text("Note").size(12).color(p.muted),
                Space::new().width(Length::Fill),
                segmented(
                    &[("Text", NoteInput::Text), ("File", NoteInput::File)],
                    app.note_input,
                    Message::NoteInput
                ),
            ]
            .align_y(Alignment::Center),
            note,
        ]
        .spacing(6),
        row![
            labeled(
                "Output format",
                // A popup, not a segmented control: with five or six formats
                // the segments no longer fit beside the Mode menu.
                select(Format::writable(), Some(app.format), Message::Format).width(Length::Fill)
            ),
            labeled(
                "Mode",
                select(app.modes(), Some(app.mode), Message::Mode).width(Length::Fill)
            ),
        ]
        .spacing(12),
        text(mode_blurb(app.mode)).size(12).color(p.muted),
        options,
        crypto,
        compression,
    ]
    .spacing(14);
    // No cipher, no password: one would protect nothing (see `files`).
    if app.cipher.needs_password() {
        form = form.push(labeled(
            "Password",
            secure_input(
                "password",
                &app.hide_password,
                Message::PasswordEdited,
                Message::Hide,
            ),
        ));
    }
    form = form.extend([
        labeled(
            "Save as",
            path_field(
                "Where to write the result",
                &app.output,
                Message::Output,
                "Save as\u{2026}",
                Message::BrowseOutput,
            ),
        ),
        row![
            action,
            Space::new().width(Length::Fill),
            toggle("Replace existing file", app.replace, Message::Replace)
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into(),
    ]);
    if let Some(feedback) = &app.hide_feedback {
        form = form.push(feedback_block(feedback, p));
    }
    form
}

fn hide_side(app: &App, p: Palette) -> Column<'_, Message> {
    let mut side = column![
        section("Cover"),
        preview(
            app.cover_preview.as_ref(),
            "Choose a cover image, or drop one on the window",
            p
        )
    ]
    .spacing(12);
    if let Some(preview) = &app.cover_preview {
        side = side.push(image_stats(preview));
        let used = app.estimated_bytes();
        side = side.push(match app.capacity() {
            Some(capacity) => {
                let fraction = if capacity == 0 {
                    f32::INFINITY
                } else {
                    used as f32 / capacity as f32
                };
                let (color, readout) = if used > capacity as u64 {
                    (
                        p.danger,
                        format!(
                            "about {} of {} bytes ({} too many)",
                            grouped(used),
                            grouped(capacity as u64),
                            grouped(used - capacity as u64)
                        ),
                    )
                } else {
                    let color = if fraction > NEARLY_FULL {
                        p.warn
                    } else {
                        p.accent
                    };
                    (
                        color,
                        format!(
                            "about {} of {} bytes",
                            grouped(used),
                            grouped(capacity as u64)
                        ),
                    )
                };
                meter("Capacity", &readout, fraction, color)
            }
            None => text(format!(
                "About {} bytes. Container mode has no size limit.",
                grouped(used)
            ))
            .size(12)
            .color(p.muted)
            .into(),
        });
    }
    side
}

fn reveal_form(app: &App, p: Palette) -> Column<'_, Message> {
    let busy = app.working.is_some();
    let action = button::primary(
        if app.working == Some(Tab::Reveal) {
            "Looking\u{2026}"
        } else {
            "Reveal note"
        },
        Message::Reveal,
    )
    .on_press_maybe((!busy).then_some(Message::Reveal));

    let mut form = column![
        labeled(
            "Image",
            path_field(
                "An image that may hold a note",
                &app.image,
                Message::Image,
                "Browse\u{2026}",
                Message::BrowseImage
            ),
        ),
        labeled(
            "Password (leave empty if the note has none)",
            secure_input(
                "password",
                &app.reveal_password,
                Message::PasswordEdited,
                Message::Reveal
            ),
        ),
        text("The mode, cipher and Argon2id cost are detected from the image.")
            .size(12)
            .color(p.muted),
        row![action],
    ]
    .spacing(14);
    if let Some(feedback) = &app.reveal_feedback {
        form = form.push(feedback_block(feedback, p));
    }
    if let Some(found) = &app.revealed {
        let mut actions = row![].spacing(8);
        if let NoteKind::Text = found.note.kind {
            form = form.push(
                container(scrollable(
                    container(
                        text(String::from_utf8_lossy(&found.note.data).into_owned())
                            .size(14)
                            .color(p.ink),
                    )
                    .padding(12)
                    .width(Length::Fill),
                ))
                .max_height(260)
                .width(Length::Fill)
                .style(move |_theme| container::Style {
                    background: Some(p.bg.into()),
                    border: Border {
                        color: p.hairline,
                        width: 1.0,
                        radius: 8.0.into(),
                    },
                    ..container::Style::default()
                }),
            );
            actions = actions.push(button::bordered("Copy", Message::CopyNote));
        }
        actions = actions.push(button::bordered("Save as\u{2026}", Message::SaveNote));
        form = form.push(actions);
    }
    form
}

fn remove_form(app: &App, p: Palette) -> Column<'_, Message> {
    let busy = app.working.is_some();
    // Destructive, so it wears the danger style: the note cannot be
    // brought back, and in place neither can the file as it was.
    let action = button::danger(
        if app.working == Some(Tab::Remove) {
            "Removing\u{2026}"
        } else {
            "Remove note"
        },
        Message::Remove,
    )
    .on_press_maybe((!busy).then_some(Message::Remove));

    let mut form = column![
        labeled(
            "Image",
            path_field(
                "An image that holds a note",
                &app.remove_image,
                Message::RemoveImage,
                "Browse\u{2026}",
                Message::BrowseRemoveImage
            ),
        ),
        labeled(
            "Password (leave empty if the note has none)",
            secure_input(
                "password",
                &app.remove_password,
                Message::PasswordEdited,
                Message::Remove
            ),
        ),
        labeled(
            "Write the clean image",
            row![segmented(
                &[("As a new image", false), ("Over the original", true)],
                app.remove_in_place,
                Message::RemoveInPlace,
            )],
        ),
    ]
    .spacing(14);
    if app.remove_in_place {
        form = form.push(
            text("The original file is replaced. It is written whole or not at all, but there is no undo.")
                .size(12)
                .color(p.muted),
        );
    } else {
        form = form
            .push(labeled(
                "Save as",
                path_field(
                    "Beside the original, with -clean added",
                    &app.remove_output,
                    Message::RemoveOutput,
                    "Save as\u{2026}",
                    Message::BrowseRemoveOutput,
                ),
            ))
            .push(toggle(
                "Replace existing file",
                app.remove_replace,
                Message::RemoveReplace,
            ));
    }
    form = form
        .push(
            text("The note is destroyed, not recovered: the bits it replaced are gone, so the picture is cleaned rather than restored.")
                .size(12)
                .color(p.muted),
        )
        .push(row![action]);
    if let Some(feedback) = &app.remove_feedback {
        form = form.push(feedback_block(feedback, p));
    }
    form
}

fn remove_side(app: &App, p: Palette) -> Column<'_, Message> {
    let mut side = column![
        section("Image"),
        preview(
            app.remove_preview.as_ref(),
            "Choose an image, or drop one on the window",
            p
        )
    ]
    .spacing(12);
    if let Some(preview) = &app.remove_preview {
        side = side.push(image_stats(preview));
    }
    side
}

fn reveal_side(app: &App, p: Palette) -> Column<'_, Message> {
    let mut side = column![
        section("Image"),
        preview(
            app.image_preview.as_ref(),
            "Choose an image, or drop one on the window",
            p
        )
    ]
    .spacing(12);
    if let Some(preview) = &app.image_preview {
        side = side.push(image_stats(preview));
    }
    // What the image gives away before any password is typed. Once a note
    // has been revealed, that says more, so this steps aside.
    if let (Some(probe), None) = (
        app.image_preview.as_ref().and_then(|preview| preview.probe),
        &app.revealed,
    ) {
        let (verdict, sentence) = report::probe_lines(probe);
        let color = match probe {
            Probe::OpenNote(_) => p.success,
            Probe::Attached => p.accent,
            Probe::NoSign => p.muted,
        };
        side = side.push(
            column![
                row![pill(verdict, color)],
                text(sentence).size(12).color(p.muted),
            ]
            .spacing(6),
        );
    }
    if let Some(found) = &app.revealed {
        side = side.push(
            row![
                pill(found.mode.label(), p.accent),
                pill(found.cipher.label(), p.success)
            ]
            .spacing(8),
        );
    }
    side
}

/// The image on the transparency chequer, or a placeholder until there is one.
fn preview<'a>(
    preview: Option<&Preview>,
    placeholder: &'a str,
    p: Palette,
) -> Element<'a, Message> {
    let content: Element<'a, Message> = match preview {
        Some(preview) => checkerboard::behind(image_view(&preview.texture, Scaling::Smooth)),
        None => container(text(placeholder).size(13).color(p.muted))
            .center(Length::Fill)
            .into(),
    };
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_theme| container::Style {
            background: Some(p.bg.into()),
            border: Border {
                color: p.hairline,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..container::Style::default()
        })
        .clip(true)
        .into()
}

fn image_stats<'a>(preview: &Preview) -> Element<'a, Message> {
    let info = &preview.info;
    let mut stats = row![
        stat("format", info.source_format.to_string()),
        stat("pixels", format!("{} \u{00d7} {}", info.width, info.height)),
    ]
    .spacing(28);
    if info.has_alpha {
        stats = stats.push(stat("alpha", "yes".to_string()));
    }
    stats.into()
}

fn feedback_block<'a>(feedback: &Feedback, p: Palette) -> Element<'a, Message> {
    let color: Color = match feedback.tone {
        Tone::Good => p.success,
        Tone::Bad => p.danger,
    };
    let mut lines = column![].spacing(3);
    for (i, line) in feedback.lines.iter().enumerate() {
        // The first line is the verdict; the rest is supporting detail.
        lines = lines.push(
            text(line.clone())
                .size(13)
                .color(if i == 0 { color } else { p.ink }),
        );
    }
    container(lines)
        .padding([10, 12])
        .width(Length::Fill)
        .style(move |_theme| container::Style {
            background: Some(p.bg.into()),
            border: Border {
                color,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn mode_blurb(mode: Mode) -> &'static str {
    match mode {
        Mode::Lsb => "Exact pixels, written losslessly. The note is lost if the image is re-compressed.",
        Mode::Robust => "Survives lossy compression, with far less room. Quality and strength rise on their own if the note would not survive.",
        Mode::Meta => "Stored beside the image data, with no size limit. Invisible in viewers, but found by anyone who inspects the file.",
    }
}
