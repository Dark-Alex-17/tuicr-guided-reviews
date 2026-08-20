//! Ask-agent behavior: collect a question about selected diff lines, pipe a
//! markdown payload to the configured `[agent] command` on a background
//! thread, and surface the stdout response in a scrollable viewer.

use super::*;
use crate::process::{CommandOutputError, CommandOutputErrorKind, run_command_output_with_stdin};

const NO_AGENT_COMMAND_MSG: &str = "No agent command configured ([agent] command in config.toml)";
const ASK_IN_FLIGHT_MSG: &str = "An agent request is already running — :ask cancel to detach";

impl App {
    /// True when `[agent] command` resolved to a usable command at startup.
    pub fn agent_configured(&self) -> bool {
        self.agent_command.is_some()
    }

    /// `:ask` — open the question input for the diff line under the cursor.
    /// The snippet is that single line's content for the cursor's side.
    pub fn start_ask_from_cursor(&mut self) {
        if !self.agent_configured() {
            self.set_warning(NO_AGENT_COMMAND_MSG);
            return;
        }
        if self.agent_ask_state.is_some() {
            self.set_warning(ASK_IN_FLIGHT_MSG);
            return;
        }
        let Some((line, side)) = self.get_line_at_cursor() else {
            self.set_warning("Move cursor to a diff line to ask about it");
            return;
        };
        let cursor = self.diff_state.cursor_line;
        let file_idx = match self.line_annotations.get(cursor) {
            Some(
                AnnotatedLine::DiffLine { file_idx, .. }
                | AnnotatedLine::SideBySideLine { file_idx, .. },
            ) => *file_idx,
            _ => {
                self.set_warning("Move cursor to a diff line to ask about it");
                return;
            }
        };
        let Some(snippet) = self.content_for_side(cursor, side).map(str::to_string) else {
            self.set_warning("Move cursor to a diff line to ask about it");
            return;
        };
        let Some(path) = self
            .diff_files
            .get(file_idx)
            .map(|file| file.display_path().display().to_string())
        else {
            self.set_warning("Move cursor to a diff line to ask about it");
            return;
        };
        self.enter_ask_agent_mode(AskContext {
            path,
            range: LineRange::new(line, line),
            side,
            snippet,
        });
    }

    /// Visual-mode `a` — open the question input for the selected range.
    /// Warns and stays in visual mode when no agent command is configured.
    pub fn start_ask_from_visual(&mut self) {
        if !self.agent_configured() {
            self.set_warning(NO_AGENT_COMMAND_MSG);
            return;
        }
        if self.agent_ask_state.is_some() {
            self.set_warning(ASK_IN_FLIGHT_MSG);
            return;
        }
        let (Some((range, side)), Some(snippet)) = (
            self.visual_selection_line_range(),
            self.visual_selection_text(),
        ) else {
            self.set_warning("Invalid selection - move cursor to a diff line");
            self.exit_visual_mode();
            return;
        };
        let path = self
            .diff_files
            .get(self.diff_state.current_file_idx)
            .map(|file| file.display_path().display().to_string())
            .unwrap_or_default();
        self.visual_selection = None;
        self.enter_ask_agent_mode(AskContext {
            path,
            range,
            side,
            snippet,
        });
    }

    fn enter_ask_agent_mode(&mut self, context: AskContext) {
        self.ask_context = Some(context);
        self.ask_buffer.clear();
        self.ask_cursor = 0;
        self.input_mode = InputMode::AskAgent;
    }

    /// Close the question input without sending anything.
    pub fn exit_ask_agent_mode(&mut self) {
        self.input_mode = InputMode::Normal;
        self.ask_buffer.clear();
        self.ask_cursor = 0;
        self.ask_context = None;
    }

    /// Send the typed question: build the payload on the main thread, then
    /// run the agent command on a background thread. The result lands in
    /// `poll_agent_events`.
    pub fn submit_ask_agent(&mut self) {
        let question = self.ask_buffer.trim().to_string();
        if question.is_empty() {
            self.set_message("Question cannot be empty");
            return;
        }
        let Some(context) = self.ask_context.clone() else {
            self.exit_ask_agent_mode();
            return;
        };
        let Some(command) = self.agent_command.clone() else {
            self.set_warning(NO_AGENT_COMMAND_MSG);
            self.exit_ask_agent_mode();
            return;
        };
        // Split like `$EDITOR`: shell-style quoting, executed without a shell.
        let Some(mut parts) = shlex::split(&command).filter(|parts| !parts.is_empty()) else {
            self.set_error(format!("Could not parse agent command: {command}"));
            self.exit_ask_agent_mode();
            return;
        };
        if self.agent_ask_state.is_some() {
            self.set_warning(ASK_IN_FLIGHT_MSG);
            return;
        }

        let tour = self.tour_banner();
        let payload = build_ask_payload(
            &question,
            &context.path,
            context.range,
            context.side,
            &context.snippet,
            tour.as_ref()
                .map(|banner| (banner.section_title.as_str(), banner.subtitle.as_str())),
        );
        self.exit_ask_agent_mode();

        self.agent_ask_generation = self.agent_ask_generation.wrapping_add(1);
        let generation = self.agent_ask_generation;
        self.agent_ask_state = Some(AgentAskInFlight {
            question,
            path: context.path,
            range: context.range,
            side: context.side,
            generation,
            started_at: Instant::now(),
        });

        let (tx, rx) = std::sync::mpsc::channel();
        self.agent_ask_rx = Some(rx);
        let program = parts.remove(0);
        let args = parts;
        let repo_root = self.local_repo_root.clone();
        std::thread::spawn(move || {
            let result =
                run_command_output_with_stdin(&program, repo_root.as_deref(), &args, &payload)
                    .map_err(|err| describe_agent_error(&program, &err));
            let _ = tx.send(AgentAskEvent::Done { generation, result });
        });
    }

    /// `:ask cancel` — detach from a hung agent. Clears the in-flight state
    /// and bumps the generation counter so the late-arriving result is
    /// discarded on drain. The spawned process itself is not killed.
    pub fn cancel_agent_ask(&mut self) {
        if self.agent_ask_state.take().is_none() {
            self.set_warning("No agent request in flight");
            return;
        }
        self.agent_ask_generation = self.agent_ask_generation.wrapping_add(1);
        self.set_message("Detached from the agent request — the process is not killed");
    }

    /// Pump a pending agent result. Called from the per-tick drain.
    pub fn poll_agent_events(&mut self) {
        let Some(rx) = self.agent_ask_rx.as_ref() else {
            return;
        };
        let AgentAskEvent::Done { generation, result } = match rx.try_recv() {
            Ok(event) => event,
            Err(_) => return,
        };
        if self.agent_ask_state.as_ref().map(|s| s.generation) != Some(generation) {
            // A `:ask cancel` (or a newer request) superseded this one. With
            // no in-flight state left, the drained channel is done too.
            if self.agent_ask_state.is_none() {
                self.agent_ask_rx = None;
            }
            return;
        }
        self.agent_ask_rx = None;
        let Some(in_flight) = self.agent_ask_state.take() else {
            return;
        };
        match result {
            Ok(response) => {
                self.last_agent_response = Some(AgentExchange {
                    question: in_flight.question,
                    path: in_flight.path,
                    range: in_flight.range,
                    side: in_flight.side,
                    response,
                });
                match self.input_mode {
                    InputMode::Normal | InputMode::VisualSelect | InputMode::Tour => {
                        self.open_agent_response();
                    }
                    _ => self.set_message("Agent replied — :ask show"),
                }
            }
            Err(err) => self.set_error(format!("Agent request failed: {err}")),
        }
    }

    /// `:ask show` — reopen the latest agent response.
    pub fn show_agent_response(&mut self) {
        if self.last_agent_response.is_none() {
            self.set_warning("No agent response to show");
            return;
        }
        self.open_agent_response();
    }

    fn open_agent_response(&mut self) {
        self.overlay_return_mode = self.input_mode;
        self.input_mode = InputMode::AgentResponse;
        self.help_state.scroll_offset = 0;
    }

    /// Close the response viewer, returning to the mode it opened from.
    pub fn exit_agent_response(&mut self) {
        self.input_mode = self.overlay_return_mode;
    }
}

/// Markdown payload written to the agent's stdin. Pure so tests can pin the
/// exact shape external agent commands are asked to parse.
pub(crate) fn build_ask_payload(
    question: &str,
    path: &str,
    range: LineRange,
    side: LineSide,
    snippet: &str,
    tour: Option<(&str, &str)>,
) -> String {
    let side = match side {
        LineSide::New => "new",
        LineSide::Old => "old",
    };
    let mut payload = format!(
        "## Question\n{question}\n\n## Location\n{path} lines {start}-{end} ({side} side)\n\n## Selected code\n```\n{snippet}\n```\n",
        start = range.start,
        end = range.end,
    );
    if let Some((section, subtitle)) = tour {
        payload.push_str(&format!(
            "\n## Tour context\nSection: {section}\nStep: {subtitle}\n"
        ));
    }
    payload
}

/// Human-readable failure text for a finished-or-failed agent command.
fn describe_agent_error(program: &str, err: &CommandOutputError) -> String {
    match err.kind {
        CommandOutputErrorKind::NotFound => format!("command not found: {program}"),
        CommandOutputErrorKind::SpawnFailed => {
            format!("could not run {program}: {}", err.stderr)
        }
        CommandOutputErrorKind::Unsuccessful => {
            let status = match err.status {
                Some(code) => format!("exit status {code}"),
                None => "terminated by signal".to_string(),
            };
            if err.stderr.trim().is_empty() {
                format!("{program} failed ({status})")
            } else {
                format!("{program} failed ({status}): {}", err.stderr.trim())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_without_tour_context_matches_the_documented_shape() {
        let payload = build_ask_payload(
            "Why is this locked?",
            "src/auth.rs",
            LineRange::new(42, 88),
            LineSide::New,
            "let guard = lock();\nguard.check();",
            None,
        );
        assert_eq!(
            payload,
            "## Question\nWhy is this locked?\n\n\
             ## Location\nsrc/auth.rs lines 42-88 (new side)\n\n\
             ## Selected code\n```\nlet guard = lock();\nguard.check();\n```\n"
        );
    }

    #[test]
    fn payload_appends_tour_context_when_a_step_is_active() {
        let payload = build_ask_payload(
            "What changed?",
            "api/router.go",
            LineRange::new(7, 7),
            LineSide::Old,
            "old line",
            Some(("Act 1: The read path", "Router mounts the handler")),
        );
        assert!(payload.starts_with("## Question\nWhat changed?\n"));
        assert!(payload.contains("api/router.go lines 7-7 (old side)"));
        assert!(payload.ends_with(
            "```\nold line\n```\n\n\
             ## Tour context\n\
             Section: Act 1: The read path\n\
             Step: Router mounts the handler\n"
        ));
    }

    #[test]
    fn payload_keeps_the_snippet_inside_one_fence() {
        let payload = build_ask_payload(
            "q",
            "a.rs",
            LineRange::new(1, 2),
            LineSide::New,
            "line 1\nline 2",
            None,
        );
        assert_eq!(payload.matches("```").count(), 2);
        assert!(payload.contains("```\nline 1\nline 2\n```"));
    }
}
