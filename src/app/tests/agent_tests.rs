use crate::app::*;
use crate::handler::handle_visual_action;
use crate::input::keybindings::Action;
use crate::model::{
    DiffFile, DiffHunk, DiffLine, FileStatus, LineOrigin, LineRange, LineSide, ReviewSession,
    SessionDiffSource,
};
use crate::vcs::traits::{VcsBackend, VcsInfo, VcsType};
use std::path::PathBuf;
use std::time::Instant;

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

fn file(path: &str) -> DiffFile {
    let lines = (1..=3u32)
        .map(|lineno| DiffLine {
            origin: LineOrigin::Context,
            content: format!("line {lineno}"),
            old_lineno: Some(lineno),
            new_lineno: Some(lineno),
            highlighted_spans: None,
        })
        .collect();
    let hunks = vec![DiffHunk {
        header: "@@ -1,3 +1,3 @@".to_string(),
        lines,
        old_start: 1,
        old_count: 3,
        new_start: 1,
        new_count: 3,
    }];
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

fn make_app() -> App {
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
        vec![file("src/a.rs")],
        session,
        DiffSource::WorkingTree,
        InputMode::Normal,
        Vec::new(),
        None,
        None,
    )
    .expect("build app");
    // Give the (never-rendered) viewport a size so cursor-visibility checks
    // in the visual-mode handler don't collapse the selection.
    app.diff_state.viewport_height = 30;
    app.diff_state.visible_line_count = 30;
    app.rebuild_annotations();
    app
}

fn first_diff_line_idx(app: &App) -> usize {
    app.line_annotations
        .iter()
        .position(|annotation| matches!(annotation, AnnotatedLine::DiffLine { .. }))
        .expect("fixture diff should render at least one diff line")
}

fn in_flight(generation: u64) -> AgentAskInFlight {
    AgentAskInFlight {
        question: "Why is this locked?".to_string(),
        path: "src/a.rs".to_string(),
        range: LineRange::new(1, 2),
        side: LineSide::New,
        generation,
        started_at: Instant::now(),
    }
}

#[test]
fn unconfigured_agent_warns_and_does_not_open_the_input() {
    let mut app = make_app();
    app.diff_state.cursor_line = first_diff_line_idx(&app);

    app.start_ask_from_cursor();

    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.ask_context.is_none());
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("No agent command configured")),
        "message: {:?}",
        app.message
    );

    // The visual-mode trigger warns the same way and keeps the selection.
    app.message = None;
    app.enter_visual_mode_at_cursor();
    handle_visual_action(&mut app, Action::AskAgent);
    assert_eq!(app.input_mode, InputMode::VisualSelect);
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("No agent command configured"))
    );
}

#[test]
fn ask_from_cursor_requires_a_diff_line() {
    let mut app = make_app();
    app.agent_command = Some("cat".to_string());
    // Annotation 0 is the file header — not an askable row.
    app.diff_state.cursor_line = 0;

    app.start_ask_from_cursor();

    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.ask_context.is_none());
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("Move cursor to a diff line")),
        "message: {:?}",
        app.message
    );
}

#[test]
fn ask_from_cursor_captures_the_line_as_a_single_line_range() {
    let mut app = make_app();
    app.agent_command = Some("cat".to_string());
    app.diff_state.cursor_line = first_diff_line_idx(&app);

    app.start_ask_from_cursor();

    assert_eq!(app.input_mode, InputMode::AskAgent);
    let context = app.ask_context.as_ref().expect("ask context");
    assert_eq!(context.path, "src/a.rs");
    assert_eq!(context.range, LineRange::new(1, 1));
    assert_eq!(context.side, LineSide::New);
    assert_eq!(context.snippet, "line 1");
}

#[test]
fn visual_a_carries_the_selected_range_into_the_ask_input() {
    let mut app = make_app();
    app.agent_command = Some("cat".to_string());
    app.diff_state.cursor_line = first_diff_line_idx(&app);
    app.enter_visual_mode_at_cursor();
    handle_visual_action(&mut app, Action::CursorDown(1));

    handle_visual_action(&mut app, Action::AskAgent);

    assert_eq!(app.input_mode, InputMode::AskAgent);
    assert!(app.visual_selection.is_none());
    let context = app.ask_context.as_ref().expect("ask context");
    assert_eq!(context.path, "src/a.rs");
    assert_eq!(context.range, LineRange::new(1, 2));
    assert_eq!(context.side, LineSide::New);
    assert_eq!(context.snippet, "line 1\nline 2");
}

#[test]
fn completed_ask_stores_the_response_and_opens_the_viewer() {
    let mut app = make_app();
    app.agent_ask_generation = 7;
    app.agent_ask_state = Some(in_flight(7));
    let (tx, rx) = std::sync::mpsc::channel();
    app.agent_ask_rx = Some(rx);
    tx.send(AgentAskEvent::Done {
        generation: 7,
        result: Ok("Because the guard outlives the loop.".to_string()),
    })
    .unwrap();
    drop(tx);

    app.poll_agent_events();

    assert_eq!(app.input_mode, InputMode::AgentResponse);
    assert!(app.agent_ask_state.is_none());
    assert!(app.agent_ask_rx.is_none());
    let exchange = app.last_agent_response.as_ref().expect("stored exchange");
    assert_eq!(exchange.question, "Why is this locked?");
    assert_eq!(exchange.response, "Because the guard outlives the loop.");

    // Closing the viewer returns to the prior mode; `:ask show` reopens it.
    app.exit_agent_response();
    assert_eq!(app.input_mode, InputMode::Normal);
    app.show_agent_response();
    assert_eq!(app.input_mode, InputMode::AgentResponse);
}

#[test]
fn failed_ask_surfaces_an_error_and_keeps_no_response() {
    let mut app = make_app();
    app.agent_ask_generation = 3;
    app.agent_ask_state = Some(in_flight(3));
    let (tx, rx) = std::sync::mpsc::channel();
    app.agent_ask_rx = Some(rx);
    tx.send(AgentAskEvent::Done {
        generation: 3,
        result: Err("command not found: my-agent".to_string()),
    })
    .unwrap();
    drop(tx);

    app.poll_agent_events();

    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.last_agent_response.is_none());
    let msg = app.message.as_ref().expect("error message");
    assert_eq!(msg.message_type, MessageType::Error);
    assert!(msg.content.contains("command not found: my-agent"));
}

#[test]
fn ask_cancel_bumps_the_generation_and_discards_the_stale_result() {
    let mut app = make_app();
    app.agent_ask_generation = 7;
    app.agent_ask_state = Some(in_flight(7));
    let (tx, rx) = std::sync::mpsc::channel();
    app.agent_ask_rx = Some(rx);

    app.cancel_agent_ask();
    assert!(app.agent_ask_state.is_none());
    assert_eq!(app.agent_ask_generation, 8);

    // The detached request completes late; its result must be dropped.
    tx.send(AgentAskEvent::Done {
        generation: 7,
        result: Ok("too late".to_string()),
    })
    .unwrap();
    drop(tx);
    app.poll_agent_events();

    assert!(app.last_agent_response.is_none());
    assert_ne!(app.input_mode, InputMode::AgentResponse);
    assert!(
        app.agent_ask_rx.is_none(),
        "the detached request's channel should be released after draining"
    );
}

#[test]
fn cancel_without_a_request_in_flight_warns() {
    let mut app = make_app();
    app.cancel_agent_ask();
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("No agent request in flight"))
    );
}

#[test]
fn show_without_a_stored_response_warns() {
    let mut app = make_app();
    app.show_agent_response();
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(
        app.message
            .as_ref()
            .is_some_and(|m| m.content.contains("No agent response to show"))
    );
}
