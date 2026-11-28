//! Drawing. A pure function of [`App`]: no state lives here.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Tabs, Wrap};
use ratatui::Frame;

use crate::app::{App, Field, Tab, Tone, Value};

const ACCENT: Color = Color::Green;
const LABEL_WIDTH: usize = 17;
const SPINNER: [&str; 8] = [
    "\u{280b}", "\u{2819}", "\u{2839}", "\u{2838}", "\u{283c}", "\u{2834}", "\u{2826}", "\u{2827}",
];

/// Draw the whole UI.
pub fn render(app: &App, frame: &mut Frame) {
    let fields = app.fields();
    let [tabs, form, hint, result, keys] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(fields.len() as u16 + 2),
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    let titles = Tab::ALL
        .iter()
        .enumerate()
        .map(|(i, t)| format!("F{} {}", i + 1, t.title()));
    frame.render_widget(
        Tabs::new(titles)
            .select(app.tab() as usize)
            .highlight_style(Style::new().fg(ACCENT).add_modifier(Modifier::BOLD))
            .block(Block::new().borders(Borders::ALL).title(" katydid ")),
        tabs,
    );

    let focused = app.focused().id;
    let rows: Vec<Line> = fields
        .iter()
        .map(|f| field_line(f, f.id == focused))
        .collect();
    frame.render_widget(
        Paragraph::new(rows).block(Block::new().borders(Borders::ALL)),
        form,
    );

    frame.render_widget(
        Paragraph::new(app.focused().hint)
            .style(Style::new().fg(Color::DarkGray))
            .wrap(Wrap { trim: true }),
        inset(hint),
    );

    let mut lines: Vec<Line> = Vec::new();
    if app.busy() {
        let glyph = SPINNER[app.ticks() % SPINNER.len()];
        lines.push(Line::styled(
            format!("{glyph} Working..."),
            Style::new().fg(ACCENT),
        ));
    } else {
        let output = app.output();
        for (tone, text) in &output.lines {
            let style = match tone {
                Tone::Plain => Style::new(),
                Tone::Good => Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
                Tone::Bad => Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
            };
            lines.push(Line::styled(text.clone(), style));
        }
        if let Some(note) = &output.note {
            lines.push(Line::raw(""));
            lines.extend(note.lines().map(|l| Line::raw(l.to_string())));
        }
        if lines.is_empty() {
            lines.push(Line::styled(
                "Fill in the form and press Enter.",
                Style::new().fg(Color::DarkGray),
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(Block::new().borders(Borders::ALL).title(" Result ")),
        result,
    );

    frame.render_widget(
        Paragraph::new("Tab/\u{2191}\u{2193} field   \u{2190}\u{2192} change   Enter run   F1-F4 or ^N/^P tab   ^U clear   Esc quit")
            .style(Style::new().fg(Color::DarkGray)),
        inset(keys),
    );
}

fn inset(area: Rect) -> Rect {
    Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(2),
        ..area
    }
}

fn field_line(field: &Field, focused: bool) -> Line<'static> {
    let marker = if focused { "\u{203a} " } else { "  " };
    let label_style = if focused {
        Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::new()
    };
    let label = format!("{marker}{:<LABEL_WIDTH$}", field.label);
    let value = match &field.value {
        Value::Text { text, secret } => {
            let shown = if *secret {
                "\u{2022}".repeat(text.chars().count())
            } else {
                text.clone()
            };
            // The block cursor marks where typing lands.
            if focused {
                format!("{shown}\u{2588}")
            } else {
                shown
            }
        }
        Value::Choice { options, selected } => {
            if focused {
                format!("\u{2039} {} \u{203a}", options[*selected])
            } else {
                options[*selected].clone()
            }
        }
    };
    Line::from(vec![Span::styled(label, label_style), Span::raw(value)])
}
