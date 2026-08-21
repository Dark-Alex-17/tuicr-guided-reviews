//! Guided-review tour behavior: stepping through a loaded review plan and
//! jumping the diff cursor to a step's file and anchor line.

use std::path::Path;

use super::*;
use crate::model::review_plan::{PlanSection, PlanStep};

impl App {
    /// Open or close the tour panel; warns when no plan was loaded.
    pub fn toggle_tour_panel(&mut self) {
        if self.review_plan.is_none() {
            self.set_warning("No review plan loaded (--plan-file)");
            return;
        }
        if self.input_mode == InputMode::Tour {
            self.exit_tour_mode();
        } else {
            self.enter_tour_mode();
        }
    }

    /// Total number of steps across all plan sections.
    pub fn tour_step_count(&self) -> usize {
        self.review_plan
            .as_ref()
            .map(|plan| plan.sections.iter().map(|s| s.steps.len()).sum())
            .unwrap_or(0)
    }

    /// Jump to the step after `current_step` (or the first step when no step
    /// is active yet). Does not wrap: warns at the end of the plan.
    pub fn tour_next_step(&mut self) {
        if self.review_plan.is_none() {
            self.set_warning("No review plan loaded (--plan-file)");
            return;
        }
        let next = match self.tour_state.current_step {
            None => 0,
            Some(idx) => idx.saturating_add(1),
        };
        if next >= self.tour_step_count() {
            self.set_warning("Already at the last tour step");
            return;
        }
        self.jump_to_plan_step(next);
    }

    /// Jump to the step before `current_step`. Does not wrap: warns at the
    /// start of the plan (or when no step is active yet).
    pub fn tour_prev_step(&mut self) {
        if self.review_plan.is_none() {
            self.set_warning("No review plan loaded (--plan-file)");
            return;
        }
        match self.tour_state.current_step {
            None | Some(0) => self.set_warning("Already at the first tour step"),
            Some(idx) => {
                self.jump_to_plan_step(idx - 1);
            }
        }
    }

    /// Clear the active step, hiding the subtitle banner.
    pub fn tour_hide_banner(&mut self) {
        self.tour_state.current_step = None;
    }

    /// The step at `flat_idx` across all sections, with its section.
    fn tour_flat_step(&self, flat_idx: usize) -> Option<(&PlanSection, &PlanStep)> {
        let plan = self.review_plan.as_ref()?;
        let mut remaining = flat_idx;
        for section in &plan.sections {
            if remaining < section.steps.len() {
                return Some((section, &section.steps[remaining]));
            }
            remaining -= section.steps.len();
        }
        None
    }

    /// Diff-file index for a step's file, or `None` when the file is not in
    /// the loaded diff or is hidden by the file-tree filters.
    pub(crate) fn resolve_tour_file_idx(&self, file: &str) -> Option<usize> {
        let path = Path::new(file);
        self.diff_files.iter().position(|diff_file| {
            diff_file.display_path().as_path() == path && self.file_passes_filter(diff_file)
        })
    }

    /// Resolve a step to its diff location without mutating anything. Used
    /// by the tour panel to mark resolvable steps each frame.
    pub(crate) fn resolve_tour_target(&self, step: &PlanStep) -> Option<TourTarget> {
        let file_idx = self.resolve_tour_file_idx(&step.file)?;
        let line = step
            .hunks
            .first()
            .map(|hunk| hunk.start)
            .or_else(|| self.diff_files[file_idx].first_valid_line(LineSide::New));
        Some(TourTarget { file_idx, line })
    }

    /// Banner content for the active step, when one is set.
    pub fn tour_banner(&self) -> Option<TourBanner> {
        let flat_idx = self.tour_state.current_step?;
        let (section, step) = self.tour_flat_step(flat_idx)?;
        Some(TourBanner {
            step_number: flat_idx + 1,
            step_count: self.tour_step_count(),
            section_title: section.title.clone(),
            subtitle: step.subtitle.clone(),
        })
    }

    /// Open a plan step in the continuous diff. Reviewed files and hunks are
    /// revealed without changing their persisted reviewed state. Returns
    /// `false` (with a warning and no state damage) when the step's file is
    /// not in the current diff.
    pub fn jump_to_plan_step(&mut self, flat_idx: usize) -> bool {
        let Some((_, step)) = self.tour_flat_step(flat_idx) else {
            return false;
        };
        let file = step.file.clone();
        let hunk_start = step.hunks.first().map(|hunk| hunk.start);

        let Some(file_idx) = self.resolve_tour_file_idx(&file) else {
            self.set_warning(format!("Step's file not in this diff: {file}"));
            return false;
        };
        let path = self.diff_files[file_idx].display_path().clone();
        let anchor =
            hunk_start.or_else(|| self.diff_files[file_idx].first_valid_line(LineSide::New));
        let target_hunk = anchor.and_then(|line| {
            self.diff_files[file_idx]
                .hunks
                .iter()
                .position(|hunk| hunk.lines.iter().any(|l| l.new_lineno == Some(line)))
        });

        let previous_file_idx = self.diff_state.current_file_idx;
        let previous_single_file_view = self.is_single_file_view;
        let previous_revealed_file = self.revealed_reviewed_file.clone();
        let previous_revealed_hunk = self.revealed_reviewed_hunk.clone();

        self.is_single_file_view = false;
        self.revealed_reviewed_file = None;
        self.revealed_reviewed_hunk = None;
        self.diff_state.current_file_idx = file_idx;
        if self.session.is_file_reviewed(&path) {
            self.reveal_reviewed_file(file_idx);
        }
        if let Some(hunk_idx) = target_hunk
            && self.is_hunk_reviewed(file_idx, hunk_idx)
        {
            self.reveal_reviewed_hunk(file_idx, hunk_idx);
        }

        self.rebuild_annotations();
        let file_visible = self.line_annotations.iter().any(|annotation| {
            matches!(annotation, AnnotatedLine::FileHeader { file_idx: candidate } if *candidate == file_idx)
        });
        if !file_visible {
            self.diff_state.current_file_idx = previous_file_idx;
            self.is_single_file_view = previous_single_file_view;
            self.revealed_reviewed_file = previous_revealed_file;
            self.revealed_reviewed_hunk = previous_revealed_hunk;
            self.rebuild_annotations();
            self.set_warning(format!(
                "Step's file is hidden by the current diff or filters: {file}"
            ));
            return false;
        }

        self.jump_to_file(file_idx);
        if let Some(line) = anchor {
            self.go_to_source_line(line, LineSide::New);
        }
        self.center_cursor();
        self.focused_panel = FocusedPanel::Diff;
        if self.input_mode == InputMode::Tour {
            self.exit_tour_mode();
        }
        self.tour_state.current_step = Some(flat_idx);
        true
    }
}
