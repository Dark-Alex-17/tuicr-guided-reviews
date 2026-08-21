//! Ask-agent UI: the question input modal (`InputMode::AskAgent`) and the
//! full-screen response viewer (`InputMode::AgentResponse`).

use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
};

use crate::app::App;
use crate::model::LineRange;
use crate::ui::styles;

/// `start-end` label for modal titles (single lines read `n-n`, matching the
/// range wording in the payload the agent receives).
fn range_label(range: LineRange) -> String {
    format!("{}-{}", range.start, range.end)
}

/// Question input modal, centered over the diff pane.
pub fn render_ask_input(frame: &mut Frame, app: &App) {
    let Some(context) = app.ask_context.as_ref() else {
        return;
    };
    let theme = &app.theme;
    let anchor = app.diff_area.unwrap_or(frame.area());
    let area = centered_rect(70, 40, anchor);

    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(format!(
            " Ask agent — {}:{} ",
            context.path,
            range_label(context.range)
        ))
        .borders(Borders::ALL)
        .style(styles::popup_style(theme))
        .border_style(styles::border_style(theme, true));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let cursor_style = Style::default()
        .fg(theme.cursor_color)
        .add_modifier(Modifier::REVERSED);

    let mut lines: Vec<Line> = Vec::new();
    if app.ask_buffer.is_empty() {
        lines.push(Line::from(vec![
            Span::styled(" ", cursor_style),
            Span::styled("Type your question…", styles::dim_style(theme)),
        ]));
    } else {
        let mut offset = 0usize;
        let mut cursor_placed = false;
        for text in app.ask_buffer.split('\n') {
            let start = offset;
            let end = offset + text.len();
            let mut spans = Vec::new();
            if !cursor_placed && app.ask_cursor >= start && app.ask_cursor <= end {
                let (before, after) = text.split_at(app.ask_cursor - start);
                if !before.is_empty() {
                    spans.push(Span::raw(before.to_string()));
                }
                match after.chars().next() {
                    Some(c) => {
                        spans.push(Span::styled(c.to_string(), cursor_style));
                        spans.push(Span::raw(after[c.len_utf8()..].to_string()));
                    }
                    None => spans.push(Span::styled(" ", cursor_style)),
                }
                cursor_placed = true;
            } else {
                spans.push(Span::raw(text.to_string()));
            }
            lines.push(Line::from(spans));
            offset = end + 1;
        }
    }

    let [content_area, hint_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        content_area,
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "\u{21b5} send \u{00b7} Shift-\u{21b5} newline \u{00b7} Esc cancel",
            styles::dim_style(theme),
        ))),
        hint_area,
    );
}

/// Full-screen scrollable viewer for the latest agent response. Follows the
/// `render_message_details` pattern, reusing `help_state` for scroll bounds.
pub fn render_agent_response(frame: &mut Frame, app: &mut App) {
    let Some(exchange) = app.last_agent_response.as_ref() else {
        return;
    };
    let question = exchange.question.clone();
    let response = exchange.response.clone();
    let path = exchange.path.clone();
    let range = exchange.range;

    let theme = &app.theme;
    let dim = styles::dim_style(theme);
    let area = frame.area();

    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .style(styles::panel_style(theme))
        .border_style(styles::border_style(theme, true));
    let inner = block.inner(area);

    let mut lines: Vec<Line> = Vec::new();
    for question_line in question.split('\n') {
        lines.push(Line::from(Span::styled(question_line.to_string(), dim)));
    }
    lines.push(Line::from(""));
    for response_line in response.split('\n') {
        lines.push(Line::from(response_line.to_string()));
    }

    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
    app.help_state.total_lines = paragraph.line_count(inner.width);
    app.help_state.viewport_height = inner.height as usize;
    let max_offset = app
        .help_state
        .total_lines
        .saturating_sub(app.help_state.viewport_height);
    app.help_state.scroll_offset = app.help_state.scroll_offset.min(max_offset);
    let scroll_indicator = match (
        app.help_state.scroll_offset > 0,
        app.help_state.scroll_offset < max_offset,
    ) {
        (true, true) => " ↑↓",
        (true, false) => " ↑",
        (false, true) => " ↓",
        (false, false) => "",
    };
    frame.render_widget(
        block.title(format!(
            " Agent — {path}:{} (j/k scroll, q/Esc close){scroll_indicator} ",
            range_label(range)
        )),
        area,
    );
    frame.render_widget(
        paragraph.scroll((
            app.help_state.scroll_offset.min(u16::MAX as usize) as u16,
            0,
        )),
        inner,
    );
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::vertical([Constraint::Percentage(percent_y)]).flex(Flex::Center);
    let horizontal = Layout::horizontal([Constraint::Percentage(percent_x)]).flex(Flex::Center);
    let [area] = vertical.areas(area);
    let [area] = horizontal.areas(area);
    area
}
