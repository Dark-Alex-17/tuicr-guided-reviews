use crate::app::*;
use crate::input::keybindings::Action;
use crate::model::review_plan::{PlanHunk, PlanSection, PlanStep, ReviewPlan};
use crate::model::{
    DiffFile, DiffHunk, DiffLine, FileStatus, LineOrigin, ReviewSession, SessionDiffSource,
};
use crate::vcs::traits::{VcsBackend, VcsInfo, VcsType};
use std::path::PathBuf;

struct StubVcs(VcsInfo);
impl VcsBackend for StubVcs {
    fn info(&self) -> &VcsInfo {
        &self.0
    }
    fn get_working_tree_diff(
        &self,
        _hl: &crate::syntax::SyntaxHighlighter,
    ) -> crate::error::Result<Vec<DiffFile>> {
        Ok(Vec::new())
    }
    fn fetch_context_lines(
        &self,
        _path: &std::path::Path,
        _status: FileStatus,
        _ref_commit: Option<&str>,
        _start: u32,
        _end: u32,
    ) -> crate::error::Result<Vec<DiffLine>> {
        Ok(Vec::new())
    }
    fn file_line_count(
        &self,
        _path: &std::path::Path,
        _status: FileStatus,
        _ref_commit: Option<&str>,
    ) -> crate::error::Result<u32> {
        Ok(0)
    }
}

fn hunk(start: u32, count: u32) -> DiffHunk {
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

fn file(path: &str) -> DiffFile {
    let hunks = vec![hunk(1, 3)];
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

fn step(id: &str, file: &str, start: Option<u32>, subtitle: &str) -> PlanStep {
    PlanStep {
        id: id.to_string(),
        file: file.to_string(),
        hunks: start
            .map(|start| vec![PlanHunk { start, end: start }])
            .unwrap_or_default(),
        subtitle: subtitle.to_string(),
        ..PlanStep::default()
    }
}

fn sample_plan() -> ReviewPlan {
    ReviewPlan {
        sections: vec![
            PlanSection {
                id: "s1".to_string(),
                title: "Act 1".to_string(),
                rationale: None,
                steps: vec![
                    step("s1-1", "src/a.rs", Some(1), "First stop"),
                    step("s1-2", "src/a.rs", Some(3), "Second stop"),
                ],
            },
            PlanSection {
                id: "s2".to_string(),
                title: "Act 2".to_string(),
                rationale: None,
                steps: vec![step("s2-1", "src/b.rs", Some(2), "Third stop")],
            },
        ],
        ..ReviewPlan::default()
    }
}

fn app_with_plan(plan: Option<ReviewPlan>) -> App {
    let vcs_info = VcsInfo {
        root_path: PathBuf::from("/tmp"),
        head_commit: "head".into(),
        branch_name: Some("main".into()),
        vcs_type: VcsType::Git,
    };
    let session = ReviewSession::new(
        vcs_info.root_path.clone(),
        vcs_info.head_commit.clone(),
        vcs_info.branch_name.clone(),
        SessionDiffSource::WorkingTree,
    );
    let mut app = App::build(
        Box::new(StubVcs(vcs_info.clone())),
        vcs_info,
        crate::theme::Theme::dark(),
        None,
        false,
        vec![file("src/a.rs"), file("src/b.rs")],
        session,
        DiffSource::WorkingTree,
        InputMode::Normal,
        Vec::new(),
        None,
        None,
    )
    .expect("build app");
    app.review_plan = plan;
    app.rebuild_annotations();
    app
}

fn cursor_diff_line(app: &App) -> Option<(usize, u32)> {
    match app.line_annotations.get(app.diff_state.cursor_line) {
        Some(AnnotatedLine::DiffLine {
            file_idx,
            new_lineno: Some(new_lineno),
            ..
        }) => Some((*file_idx, *new_lineno)),
        _ => None,
    }
}

#[test]
fn tour_next_walks_steps_and_moves_the_cursor() {
    let mut app = app_with_plan(Some(sample_plan()));

    app.tour_next_step();
    assert_eq!(app.tour_state.current_step, Some(0));
    assert_eq!(cursor_diff_line(&app), Some((0, 1)));

    app.tour_next_step();
    assert_eq!(app.tour_state.current_step, Some(1));
    assert_eq!(cursor_diff_line(&app), Some((0, 3)));

    app.tour_next_step();
    assert_eq!(app.tour_state.current_step, Some(2));
    assert_eq!(cursor_diff_line(&app), Some((1, 2)));

    // No wrap: warns and stays on the last step.
    app.tour_next_step();
    assert_eq!(app.tour_state.current_step, Some(2));
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("last tour step"))
    );
}

#[test]
fn tour_prev_walks_back_and_warns_at_the_start() {
    let mut app = app_with_plan(Some(sample_plan()));

    // Before any step is active, prev warns instead of jumping.
    app.tour_prev_step();
    assert_eq!(app.tour_state.current_step, None);
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("first tour step"))
    );

    app.tour_next_step();
    app.tour_next_step();
    assert_eq!(app.tour_state.current_step, Some(1));

    app.tour_prev_step();
    assert_eq!(app.tour_state.current_step, Some(0));
    assert_eq!(cursor_diff_line(&app), Some((0, 1)));

    app.tour_prev_step();
    assert_eq!(app.tour_state.current_step, Some(0));
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("first tour step"))
    );
}

#[test]
fn jump_to_missing_file_warns_and_does_not_move_the_cursor() {
    let mut plan = sample_plan();
    plan.sections[1].steps[0].file = "src/not-in-diff.rs".to_string();
    let mut app = app_with_plan(Some(plan));
    app.tour_next_step();
    assert_eq!(app.tour_state.current_step, Some(0));
    let cursor_before = app.diff_state.cursor_line;
    let file_before = app.diff_state.current_file_idx;

    // Step 2 (flat index 2) references a file that is not in the diff.
    assert!(!app.jump_to_plan_step(2));

    assert_eq!(app.tour_state.current_step, Some(0));
    assert_eq!(app.diff_state.cursor_line, cursor_before);
    assert_eq!(app.diff_state.current_file_idx, file_before);
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("src/not-in-diff.rs")),
        "message: {:?}",
        app.message
    );
}

#[test]
fn jump_reveals_reviewed_file_without_clearing_the_mark() {
    let mut app = app_with_plan(Some(sample_plan()));
    let path = PathBuf::from("src/a.rs");
    app.session
        .files
        .get_mut(&path)
        .expect("registered review file")
        .reviewed = true;
    app.rebuild_annotations();

    assert!(app.jump_to_plan_step(0));

    assert!(app.session.is_file_reviewed(&path));
    assert_eq!(app.revealed_reviewed_file.as_ref(), Some(&path));
    assert_eq!(cursor_diff_line(&app), Some((0, 1)));
}

#[test]
fn tour_commands_warn_without_a_plan() {
    let mut app = app_with_plan(None);

    app.toggle_tour_panel();
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("No review plan loaded")),
        "message: {:?}",
        app.message
    );

    app.message = None;
    app.tour_next_step();
    assert_eq!(app.tour_state.current_step, None);
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("No review plan loaded"))
    );
}

#[test]
fn toggle_opens_and_closes_the_tour_panel() {
    let mut app = app_with_plan(Some(sample_plan()));

    app.toggle_tour_panel();
    assert_eq!(app.input_mode, InputMode::Tour);

    app.toggle_tour_panel();
    assert_eq!(app.input_mode, InputMode::Normal);
}

#[test]
fn enter_from_the_panel_jumps_exits_and_sets_the_current_step() {
    let mut app = app_with_plan(Some(sample_plan()));
    app.toggle_tour_panel();
    app.tour_state.selected = 2;

    crate::handler::handle_tour_action(&mut app, Action::SubmitInput);

    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.tour_state.current_step, Some(2));
    assert_eq!(app.focused_panel, FocusedPanel::Diff);
    assert_eq!(cursor_diff_line(&app), Some((1, 2)));

    assert!(app.tour_banner().is_some_and(|banner| {
        banner.step_number == 3 && banner.step_count == 3 && banner.subtitle == "Third stop"
    }));
    app.tour_hide_banner();
    assert!(app.tour_banner().is_none());
}
