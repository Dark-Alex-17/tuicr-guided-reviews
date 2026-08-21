//! Guided-review tour panel and the subtitle banner shown above the diff.
//!
//! The panel replaces the diff (content-swap, like the summary view) and
//! lists the loaded review plan's sections and steps. Selecting a step and
//! pressing Enter jumps to its location in the diff.

use ratatui::{
    Frame,
    layout::{Alignment, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, TourTarget};
use crate::model::review_plan::PlanStep;
use crate::ui::styles;
use crate::ui::text_utils::wrap_spans;

/// Cap on the banner's wrapped height; content past the last row is cut and
/// marked with a trailing `…`.
const TOUR_BANNER_MAX_LINES: usize = 4;

struct TourRenderedLine {
    line: Line<'static>,
    step_idx: Option<usize>,
}

impl TourRenderedLine {
    fn plain(line: Line<'static>) -> Self {
        Self {
            line,
            step_idx: None,
        }
    }

    fn for_step(line: Line<'static>, step_idx: usize) -> Self {
        Self {
            line,
            step_idx: Some(step_idx),
        }
    }
}

struct TourContent {
    lines: Vec<TourRenderedLine>,
    item_ranges: Vec<(usize, usize)>,
    targets: Vec<Option<TourTarget>>,
}

/// Render the review plan as an ordered list of sections and steps. Steps
/// whose file resolves in the current diff are jumpable; a `✓` marks steps
/// whose file is already marked reviewed.
pub fn render_tour(frame: &mut Frame, app: &mut App, area: Rect) {
    let step_count = app.tour_step_count();
    let title =
        format!(" Review Tour ({step_count} steps) — j/k select, Enter to jump, Esc to return ");
    let block = Block::default()
        .title(title)
        .title_alignment(Alignment::Center)
        .borders(Borders::ALL)
        .style(styles::panel_style(&app.theme))
        .border_style(styles::border_style(&app.theme, true));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let TourContent {
        lines,
        item_ranges,
        targets,
    } = tour_lines(app, inner.width as usize);

    // The tour replaces the diff renderer, so keep the shared view geometry
    // current for annotation wrapping and the subsequent Enter jump.
    app.diff_state.viewport_height = inner.height as usize;
    app.diff_inner_area = Some(inner);
    app.sync_viewport_width(inner.width as usize);

    app.update_tour_layout(item_ranges, targets, lines.len(), inner.height as usize);

    let can_scroll_up = app.tour_state.scroll_offset > 0;
    let can_scroll_down =
        app.tour_state.scroll_offset + app.tour_state.viewport_height < app.tour_state.total_lines;
    let selected_step = app.tour_state.selected;
    let selected_style = styles::selected_style(&app.theme);
    let visible_lines: Vec<Line> = lines
        .into_iter()
        .skip(app.tour_state.scroll_offset)
        .take(app.tour_state.viewport_height)
        .map(|rendered| {
            if rendered.step_idx == Some(selected_step) {
                rendered.line.style(selected_style)
            } else {
                rendered.line
            }
        })
        .collect();

    frame.render_widget(
        Paragraph::new(visible_lines).style(styles::panel_style(&app.theme)),
        inner,
    );

    let indicator_style = styles::help_indicator_style(&app.theme);
    if can_scroll_up {
        let indicator = Paragraph::new(Line::from(Span::styled("▲ more", indicator_style)));
        frame.render_widget(
            indicator,
            Rect {
                x: inner.x + inner.width.saturating_sub(8),
                y: inner.y,
                width: 7,
                height: 1,
            },
        );
    }
    if can_scroll_down {
        let indicator = Paragraph::new(Line::from(Span::styled("▼ more", indicator_style)));
        frame.render_widget(
            indicator,
            Rect {
                x: inner.x + inner.width.saturating_sub(8),
                y: inner.y + inner.height.saturating_sub(1),
                width: 7,
                height: 1,
            },
        );
    }
}

/// Wrapped banner rows for the active step at `width`, capped at
/// [`TOUR_BANNER_MAX_LINES`]. When the wrap overflows the cap, the last row
/// is truncated to leave room for a single `…` span marking the cut.
fn tour_banner_rows(app: &App, width: u16) -> Vec<Line<'static>> {
    let Some(banner) = app.tour_banner() else {
        return Vec::new();
    };
    let spans = [
        Span::styled(
            format!(" Tour [{}/{}] ", banner.step_number, banner.step_count),
            styles::tour_banner_tag_style(&app.theme),
        ),
        Span::styled(
            format!("{} ▸ {}", banner.section_title, banner.subtitle),
            styles::tour_banner_style(&app.theme),
        ),
    ];
    let mut rows = wrap_spans(&spans, width as usize);
    if rows.len() > TOUR_BANNER_MAX_LINES {
        rows.truncate(TOUR_BANNER_MAX_LINES);
        let last = rows.last_mut().expect("cap leaves at least one row");
        let mut kept: Vec<Span> = Vec::new();
        let mut remaining = (width as usize).saturating_sub(1);
        for span in last.iter() {
            if remaining == 0 {
                break;
            }
            let span_width = span.content.width();
            if span_width <= remaining {
                kept.push(span.clone());
                remaining -= span_width;
            } else {
                // Cut cell by cell so a wide character never straddles the
                // boundary reserved for the ellipsis.
                let mut truncated = String::new();
                let mut current_width = 0;
                for c in span.content.chars() {
                    let char_width = UnicodeWidthChar::width(c).unwrap_or(0);
                    if current_width + char_width > remaining {
                        break;
                    }
                    truncated.push(c);
                    current_width += char_width;
                }
                if !truncated.is_empty() {
                    kept.push(Span::styled(truncated, span.style));
                }
                remaining = 0;
            }
        }
        kept.push(Span::styled("…", styles::tour_banner_style(&app.theme)));
        *last = kept;
    }
    rows.into_iter().map(Line::from).collect()
}

/// Height of the subtitle banner at `width`: 0 when no tour step is active,
/// otherwise the wrapped row count, at most [`TOUR_BANNER_MAX_LINES`].
pub fn tour_banner_height(app: &App, width: u16) -> u16 {
    tour_banner_rows(app, width).len() as u16
}

/// Strip above the diff showing the active step's subtitle:
/// `Tour [i/N] <section title> ▸ <subtitle>`, wrapped across up to
/// [`TOUR_BANNER_MAX_LINES`] rows; overflow past the last row is replaced
/// with a trailing `…`.
pub fn render_tour_banner(frame: &mut Frame, app: &App, area: Rect) {
    let rows = tour_banner_rows(app, area.width);
    if rows.is_empty() {
        return;
    }
    frame.render_widget(
        Paragraph::new(rows).style(styles::tour_banner_style(&app.theme)),
        area,
    );
}

fn tour_lines(app: &App, width: usize) -> TourContent {
    let width = width.max(1);
    let Some(plan) = app.review_plan.as_ref() else {
        return TourContent {
            lines: vec![TourRenderedLine::plain(Line::from(Span::styled(
                "No review plan loaded (--plan-file).",
                styles::dim_style(&app.theme),
            )))],
            item_ranges: Vec::new(),
            targets: Vec::new(),
        };
    };

    let mut lines: Vec<TourRenderedLine> = Vec::new();
    let mut item_ranges = Vec::new();
    let mut targets = Vec::new();

    if let Some(title) = plan.pr.as_ref().and_then(|pr| pr.title.as_deref()) {
        push_plain(
            &mut lines,
            vec![Span::styled(
                format!("PR: {title}"),
                Style::default()
                    .fg(app.theme.fg_primary)
                    .add_modifier(Modifier::BOLD),
            )],
            width,
        );
    }
    if let Some(taxonomy) = plan.taxonomy.as_deref() {
        push_plain(
            &mut lines,
            vec![Span::styled(
                format!("Taxonomy: {taxonomy}"),
                styles::dim_style(&app.theme),
            )],
            width,
        );
    }
    if !lines.is_empty() {
        lines.push(TourRenderedLine::plain(Line::default()));
    }

    let mut flat_idx = 0;
    for section in &plan.sections {
        push_plain(
            &mut lines,
            vec![Span::styled(
                section.title.clone(),
                Style::default()
                    .fg(app.theme.fg_primary)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            )],
            width,
        );
        if let Some(rationale) = section.rationale.as_deref() {
            push_plain(
                &mut lines,
                vec![Span::styled(
                    format!("  {rationale}"),
                    styles::dim_style(&app.theme),
                )],
                width,
            );
        }
        for step in &section.steps {
            let start_line = lines.len();
            let target = app.resolve_tour_target(step);
            let reviewed = target.is_some_and(|t| {
                app.session
                    .is_file_reviewed(app.diff_files[t.file_idx].display_path())
            });

            let mut header = vec![Span::styled(
                format!("  {}. ", flat_idx + 1),
                Style::default()
                    .fg(app.theme.fg_secondary)
                    .add_modifier(Modifier::BOLD),
            )];
            if reviewed {
                header.push(Span::styled("✓ ", styles::reviewed_style(&app.theme)));
            }
            let location_style = if target.is_some() {
                Style::default()
                    .fg(app.theme.comment_note)
                    .add_modifier(Modifier::BOLD)
            } else {
                styles::dim_style(&app.theme)
            };
            header.push(Span::styled(step_location(step), location_style));
            header.push(Span::raw(format!(" — {}", step.subtitle)));
            for row in wrap_spans(&header, width) {
                lines.push(TourRenderedLine::for_step(Line::from(row), flat_idx));
            }

            for context_ref in &step.context_refs {
                let range = context_ref
                    .lines
                    .map(|span| format!(":{}-{}", span.start, span.end))
                    .unwrap_or_default();
                let why = context_ref
                    .why
                    .as_deref()
                    .map(|why| format!(" — {why}"))
                    .unwrap_or_default();
                let context = [Span::styled(
                    format!("     ↪ {}{range}{why}", context_ref.file),
                    styles::dim_style(&app.theme),
                )];
                for row in wrap_spans(&context, width) {
                    lines.push(TourRenderedLine::for_step(Line::from(row), flat_idx));
                }
            }

            item_ranges.push((start_line, lines.len()));
            targets.push(target);
            flat_idx += 1;
        }
        lines.push(TourRenderedLine::plain(Line::default()));
    }

    if !plan.unassigned_files.is_empty() {
        push_plain(
            &mut lines,
            vec![Span::styled(
                "Not in this tour:".to_string(),
                styles::dim_style(&app.theme),
            )],
            width,
        );
        for unassigned in &plan.unassigned_files {
            let reason = unassigned
                .reason
                .as_deref()
                .map(|reason| format!(" — {reason}"))
                .unwrap_or_default();
            push_plain(
                &mut lines,
                vec![Span::styled(
                    format!("  {}{reason}", unassigned.file),
                    styles::dim_style(&app.theme),
                )],
                width,
            );
        }
    }

    TourContent {
        lines,
        item_ranges,
        targets,
    }
}

/// `file:start-end` from the step's first hunk, or just the file path.
fn step_location(step: &PlanStep) -> String {
    match step.hunks.first() {
        Some(hunk) if hunk.start == hunk.end => format!("{}:{}", step.file, hunk.start),
        Some(hunk) => format!("{}:{}-{}", step.file, hunk.start, hunk.end),
        None => step.file.clone(),
    }
}

fn push_plain(lines: &mut Vec<TourRenderedLine>, spans: Vec<Span<'static>>, width: usize) {
    for row in wrap_spans(&spans, width) {
        lines.push(TourRenderedLine::plain(Line::from(row)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

    use crate::app::{DiffSource, InputMode};
    use crate::error::{Result as TuicrResult, TuicrError};
    use crate::model::review_plan::{PlanHunk, PlanSection, ReviewPlan};
    use crate::model::{
        DiffFile, DiffHunk, DiffLine, FileStatus, LineOrigin, ReviewSession, SessionDiffSource,
    };
    use crate::syntax::SyntaxHighlighter;
    use crate::theme::Theme;
    use crate::vcs::traits::{VcsBackend, VcsChangeStatus, VcsInfo, VcsType};

    struct SnapshotVcs {
        info: VcsInfo,
    }

    impl VcsBackend for SnapshotVcs {
        fn info(&self) -> &VcsInfo {
            &self.info
        }

        fn get_working_tree_diff(&self, _h: &SyntaxHighlighter) -> TuicrResult<Vec<DiffFile>> {
            Err(TuicrError::NoChanges)
        }

        fn fetch_context_lines(
            &self,
            _path: &Path,
            _status: FileStatus,
            _ref_commit: Option<&str>,
            _start: u32,
            _end: u32,
        ) -> TuicrResult<Vec<DiffLine>> {
            Ok(Vec::new())
        }

        fn get_change_status(&self) -> TuicrResult<VcsChangeStatus> {
            Ok(VcsChangeStatus {
                staged: false,
                unstaged: false,
            })
        }

        fn file_line_count(
            &self,
            _path: &Path,
            _status: FileStatus,
            _ref_commit: Option<&str>,
        ) -> TuicrResult<u32> {
            Ok(0)
        }
    }

    fn make_hunk(start: u32, count: u32) -> DiffHunk {
        let lines = (0..count)
            .map(|offset| DiffLine {
                origin: LineOrigin::Context,
                content: format!("line {}", start + offset),
                old_lineno: Some(start + offset),
                new_lineno: Some(start + offset),
                highlighted_spans: None,
            })
            .collect();
        DiffHunk {
            header: format!("@@ -{start},{count} +{start},{count} @@"),
            lines,
            old_start: start,
            old_count: count,
            new_start: start,
            new_count: count,
        }
    }

    fn make_file(path: &str, hunks: Vec<DiffHunk>) -> DiffFile {
        let content_hash = DiffFile::compute_content_hash(&hunks);
        DiffFile {
            old_path: None,
            new_path: Some(PathBuf::from(path)),
            status: FileStatus::Modified,
            hunks,
            is_binary: false,
            is_too_large: false,
            is_commit_message: false,
            content_hash,
        }
    }

    fn sample_plan() -> ReviewPlan {
        ReviewPlan {
            taxonomy: Some("api-service".to_string()),
            sections: vec![
                PlanSection {
                    id: "read-path".to_string(),
                    title: "Act 1: The read path".to_string(),
                    rationale: Some("entry point first".to_string()),
                    steps: vec![PlanStep {
                        id: "read-path-1".to_string(),
                        file: "src/a.rs".to_string(),
                        hunks: vec![PlanHunk { start: 1, end: 2 }],
                        subtitle: "Handler mounts here".to_string(),
                        ..PlanStep::default()
                    }],
                },
                PlanSection {
                    id: "write-path".to_string(),
                    title: "Act 2: The write path".to_string(),
                    rationale: None,
                    steps: vec![
                        PlanStep {
                            id: "write-path-1".to_string(),
                            file: "src/b.rs".to_string(),
                            hunks: Vec::new(),
                            subtitle: "Persistence changes".to_string(),
                            ..PlanStep::default()
                        },
                        PlanStep {
                            id: "write-path-2".to_string(),
                            file: "src/missing.rs".to_string(),
                            hunks: Vec::new(),
                            subtitle: "Not in the diff".to_string(),
                            ..PlanStep::default()
                        },
                    ],
                },
            ],
            ..ReviewPlan::default()
        }
    }

    fn make_app(input_mode: InputMode) -> App {
        let info = VcsInfo {
            root_path: PathBuf::from("/tmp"),
            head_commit: "abcdef0123".to_string(),
            branch_name: Some("main".to_string()),
            vcs_type: VcsType::File,
        };
        let session = ReviewSession::new(
            info.root_path.clone(),
            info.head_commit.clone(),
            info.branch_name.clone(),
            SessionDiffSource::WorkingTree,
        );
        let diff_files = vec![
            make_file("src/a.rs", vec![make_hunk(1, 2)]),
            make_file("src/b.rs", vec![make_hunk(1, 2)]),
        ];
        let mut app = App::build(
            Box::new(SnapshotVcs { info: info.clone() }),
            info,
            Theme::dark(),
            None,
            false,
            diff_files,
            session,
            DiffSource::WorkingTree,
            input_mode,
            Vec::new(),
            None,
            None,
        )
        .expect("build app");
        app.review_plan = Some(sample_plan());
        app
    }

    fn draw_tour(app: &mut App, width: u16, height: u16) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| render_tour(frame, app, frame.area()))
            .expect("draw tour");
        terminal.backend().buffer().clone()
    }

    fn draw_app(app: &mut App, width: u16, height: u16) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| crate::ui::render(frame, app))
            .expect("draw app");
        terminal.backend().buffer().clone()
    }

    fn draw_banner(app: &App, width: u16, height: u16) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| render_tour_banner(frame, app, frame.area()))
            .expect("draw banner");
        terminal.backend().buffer().clone()
    }

    fn row_text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    fn set_first_step_text(app: &mut App, title: &str, subtitle: &str) {
        let plan = app.review_plan.as_mut().expect("plan");
        plan.sections[0].title = title.to_string();
        plan.sections[0].steps[0].subtitle = subtitle.to_string();
    }

    fn buffer_text(buffer: &Buffer) -> String {
        let mut output = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                output.push_str(buffer[(x, y)].symbol());
            }
            output.push('\n');
        }
        output
    }

    fn find_text_cell(buffer: &Buffer, needle: &str) -> (u16, u16) {
        let symbols: Vec<String> = needle.chars().map(|ch| ch.to_string()).collect();
        for y in buffer.area.y..buffer.area.y + buffer.area.height {
            for x in buffer.area.x..buffer.area.x + buffer.area.width {
                if x as usize + symbols.len() > (buffer.area.x + buffer.area.width) as usize {
                    break;
                }
                if symbols
                    .iter()
                    .enumerate()
                    .all(|(offset, symbol)| buffer[(x + offset as u16, y)].symbol() == symbol)
                {
                    return (x, y);
                }
            }
        }
        panic!("could not find {needle:?} in rendered buffer");
    }

    #[test]
    fn renders_sections_steps_and_unresolved_targets() {
        let mut app = make_app(InputMode::Tour);
        app.enter_tour_mode();

        let text = buffer_text(&draw_tour(&mut app, 120, 24));

        assert!(text.contains("Review Tour (3 steps)"), "panel: {text}");
        assert!(text.contains("Taxonomy: api-service"));
        assert!(text.contains("Act 1: The read path"));
        assert!(text.contains("entry point first"));
        assert!(text.contains("Act 2: The write path"));
        assert!(text.contains("1. src/a.rs:1-2 — Handler mounts here"));
        assert!(text.contains("2. src/b.rs — Persistence changes"));
        assert!(text.contains("3. src/missing.rs — Not in the diff"));
        assert_eq!(app.tour_state.item_ranges.len(), 3);
        assert!(app.tour_state.targets[0].is_some());
        assert!(app.tour_state.targets[1].is_some());
        assert!(app.tour_state.targets[2].is_none());
    }

    #[test]
    fn marks_resolved_reviewed_steps_with_a_check() {
        let mut app = make_app(InputMode::Tour);
        app.enter_tour_mode();
        app.session
            .files
            .get_mut(&PathBuf::from("src/a.rs"))
            .expect("registered review file")
            .reviewed = true;

        let text = buffer_text(&draw_tour(&mut app, 120, 24));

        assert!(text.contains("1. ✓ src/a.rs:1-2"), "panel: {text}");
        assert!(!text.contains("2. ✓"));
    }

    #[test]
    fn banner_row_appears_above_the_diff_after_a_jump() {
        let mut app = make_app(InputMode::Normal);
        app.show_file_list = false;
        app.rebuild_annotations();

        assert!(app.jump_to_plan_step(0));
        assert_eq!(app.tour_state.current_step, Some(0));

        let buffer = draw_app(&mut app, 120, 24);
        let (_, banner_y) = find_text_cell(&buffer, "Tour [1/3]");
        assert_eq!(banner_y, 1);
        let text = buffer_text(&buffer);
        assert!(
            text.contains("Act 1: The read path ▸ Handler mounts here"),
            "buffer: {text}"
        );
        let (_, diff_y) = find_text_cell(&buffer, "line 1");
        assert!(diff_y > banner_y);
    }

    #[test]
    fn banner_is_hidden_after_tour_hide() {
        let mut app = make_app(InputMode::Normal);
        app.show_file_list = false;
        app.rebuild_annotations();
        assert!(app.jump_to_plan_step(0));

        app.tour_hide_banner();

        let text = buffer_text(&draw_app(&mut app, 120, 24));
        assert!(!text.contains("Tour [1/3]"));
    }

    #[test]
    fn short_banner_renders_as_a_single_line() {
        let mut app = make_app(InputMode::Normal);
        app.rebuild_annotations();
        assert!(app.jump_to_plan_step(0));

        assert_eq!(tour_banner_height(&app, 120), 1);
        let buffer = draw_banner(&app, 120, 1);
        let expected = format!(
            "{:<120}\n",
            " Tour [1/3] Act 1: The read path ▸ Handler mounts here"
        );
        assert_eq!(buffer_text(&buffer), expected);
    }

    #[test]
    fn overlong_banner_caps_at_four_rows_with_an_ellipsis() {
        let mut app = make_app(InputMode::Normal);
        set_first_step_text(&mut app, "Act 1: The read path", &"verify ".repeat(43));
        app.rebuild_annotations();
        assert!(app.jump_to_plan_step(0));

        let rows = tour_banner_rows(&app, 60);
        assert_eq!(rows.len(), TOUR_BANNER_MAX_LINES);
        assert_eq!(tour_banner_height(&app, 60), 4);
        let last = row_text(&rows[3]);
        assert!(last.ends_with('…'), "last row: {last:?}");
    }

    #[test]
    fn wrapped_banner_keeps_all_content_under_the_cap() {
        let mut app = make_app(InputMode::Normal);
        set_first_step_text(
            &mut app,
            "Act 1: The read path",
            "checks the resolver fallback and the cache warmup tailword",
        );
        app.rebuild_annotations();
        assert!(app.jump_to_plan_step(0));

        let rows = tour_banner_rows(&app, 60);
        assert!((2..=3).contains(&rows.len()), "rows: {}", rows.len());
        assert_eq!(tour_banner_height(&app, 60), rows.len() as u16);
        let text: String = rows.iter().map(row_text).collect::<Vec<_>>().join("\n");
        assert!(!text.contains('…'), "text: {text}");
        assert!(text.contains("tailword"), "text: {text}");
    }

    #[test]
    fn banner_wrapping_to_exactly_four_rows_has_no_ellipsis() {
        let mut app = make_app(InputMode::Normal);
        // At width 20 the tag, title, and separator fill 19 cells, so the
        // unbroken 61-cell subtitle splits into 1 + 20 + 20 + 20 cells:
        // exactly four rows, the last one full.
        set_first_step_text(&mut app, "AAAA", &"B".repeat(61));
        app.rebuild_annotations();
        assert!(app.jump_to_plan_step(0));

        let rows = tour_banner_rows(&app, 20);
        assert_eq!(rows.len(), TOUR_BANNER_MAX_LINES);
        assert_eq!(tour_banner_height(&app, 20), 4);
        let text: String = rows.iter().map(row_text).collect();
        assert!(!text.contains('…'), "text: {text}");
    }

    #[test]
    fn banner_height_is_zero_without_an_active_step() {
        let app = make_app(InputMode::Normal);
        assert_eq!(tour_banner_height(&app, 120), 0);
    }

    #[test]
    fn multi_row_banner_pushes_the_diff_below_it() {
        let mut app = make_app(InputMode::Normal);
        app.show_file_list = false;
        set_first_step_text(&mut app, "Act 1: The read path", &"verify ".repeat(30));
        app.rebuild_annotations();
        assert!(app.jump_to_plan_step(0));

        let h = tour_banner_height(&app, 80);
        assert!(h > 1, "banner height: {h}");
        let buffer = draw_app(&mut app, 80, 24);
        let (_, banner_y) = find_text_cell(&buffer, "Tour [1/3]");
        assert_eq!(banner_y, 1);
        let (_, diff_y) = find_text_cell(&buffer, "line 1");
        assert!(diff_y > h, "diff at {diff_y}, banner height {h}");
    }
}
