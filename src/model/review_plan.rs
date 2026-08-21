//! Guided review plan loaded from `--plan-file`.
//!
//! A plan is a JSON document that orders a review into sections of steps,
//! each pointing at a file (and optionally specific hunks) with a subtitle
//! explaining what to look at there. Unknown fields are ignored so plan
//! generators can add metadata without breaking older tuicr builds. Whether
//! a step's `file` actually appears in the loaded diff is resolved lazily,
//! not at load time.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::Deserialize;

/// Top-level review plan document.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReviewPlan {
    /// Pull-request metadata, present when the plan was generated for a PR.
    #[serde(default)]
    pub pr: Option<PlanPrMeta>,
    /// Free-form change classification, e.g. `"api-service"`.
    #[serde(default)]
    pub taxonomy: Option<String>,
    /// Ordered sections grouping the steps of the tour.
    #[serde(default)]
    pub sections: Vec<PlanSection>,
    /// Changed files the plan deliberately leaves out of the tour.
    #[serde(default)]
    pub unassigned_files: Vec<PlanUnassignedFile>,
}

/// PR metadata block; every field is optional.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlanPrMeta {
    #[serde(default)]
    pub number: Option<u64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
}

/// An ordered group of steps under one heading.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlanSection {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// Why this section comes at this point in the tour.
    #[serde(default)]
    pub rationale: Option<String>,
    #[serde(default)]
    pub steps: Vec<PlanStep>,
}

/// A single stop in the tour: a file plus what to look at there.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlanStep {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub file: String,
    /// Hunks this step covers; empty means the whole file.
    #[serde(default)]
    pub hunks: Vec<PlanHunk>,
    #[serde(default)]
    pub subtitle: String,
    /// Related code worth reading alongside this step.
    #[serde(default)]
    pub context_refs: Vec<PlanContextRef>,
}

/// New-side line span of a diff hunk.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PlanHunk {
    pub start: u32,
    pub end: u32,
}

/// Pointer to related code outside the step's own file and hunks.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlanContextRef {
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub lines: Option<PlanHunk>,
    #[serde(default)]
    pub why: Option<String>,
}

/// A changed file the plan intentionally skips, with the reason.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlanUnassignedFile {
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub reason: Option<String>,
}

impl ReviewPlan {
    /// Read, parse, and validate a review plan file.
    pub fn load(path: &Path) -> Result<ReviewPlan, String> {
        let contents = fs::read_to_string(path)
            .map_err(|err| format!("failed to read review plan {}: {err}", path.display()))?;
        let plan: ReviewPlan = serde_json::from_str(&contents)
            .map_err(|err| format!("invalid review plan JSON: {err}"))?;
        plan.validate()?;
        Ok(plan)
    }

    /// Structural checks that serde alone cannot express with useful error
    /// messages: required strings are deserialized with `#[serde(default)]`
    /// and rejected here so errors can name the offending section/step id.
    fn validate(&self) -> Result<(), String> {
        if self.sections.is_empty() {
            return Err("review plan: sections must not be empty".to_string());
        }
        let mut seen_step_ids = HashSet::new();
        for section in &self.sections {
            if section.id.is_empty() {
                return Err("review plan: section id must not be empty".to_string());
            }
            if section.title.is_empty() {
                return Err(format!(
                    "review plan: section \"{}\": title must not be empty",
                    section.id
                ));
            }
            if section.steps.is_empty() {
                return Err(format!(
                    "review plan: section \"{}\": steps must not be empty",
                    section.id
                ));
            }
            for step in &section.steps {
                if step.id.is_empty() {
                    return Err(format!(
                        "review plan: section \"{}\": step id must not be empty",
                        section.id
                    ));
                }
                if step.file.is_empty() {
                    return Err(format!(
                        "review plan: section \"{}\" step \"{}\": file must not be empty",
                        section.id, step.id
                    ));
                }
                if step.subtitle.is_empty() {
                    return Err(format!(
                        "review plan: section \"{}\" step \"{}\": subtitle must not be empty",
                        section.id, step.id
                    ));
                }
                if !seen_step_ids.insert(step.id.as_str()) {
                    return Err(format!("review plan: duplicate step id \"{}\"", step.id));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_and_validate(json: &str) -> Result<ReviewPlan, String> {
        let plan: ReviewPlan =
            serde_json::from_str(json).map_err(|err| format!("invalid review plan JSON: {err}"))?;
        plan.validate()?;
        Ok(plan)
    }

    #[test]
    fn should_parse_valid_full_plan() {
        let json = r#"{
            "pr": {
                "number": 123,
                "title": "Add user handler",
                "url": "https://example.com/pr/123",
                "base": "main",
                "head_sha": "abc123",
                "summary": "Adds the user read path."
            },
            "generated_at": "2024-01-01T00:00:00Z",
            "taxonomy": "api-service",
            "sections": [
                {
                    "id": "read-path",
                    "title": "Act 1: The read path",
                    "rationale": "why this comes here",
                    "steps": [
                        {
                            "id": "read-path-1",
                            "file": "api/handlers/user.go",
                            "hunks": [{ "start": 42, "end": 88 }],
                            "subtitle": "Router mounts the handler",
                            "context_refs": [
                                {
                                    "file": "api/router.go",
                                    "lines": { "start": 10, "end": 30 },
                                    "why": "route registration"
                                }
                            ]
                        }
                    ]
                }
            ],
            "unassigned_files": [{ "file": "go.sum", "reason": "generated" }]
        }"#;
        let plan = parse_and_validate(json).expect("full plan should parse");
        let pr = plan.pr.as_ref().expect("pr block should be present");
        assert_eq!(pr.number, Some(123));
        assert_eq!(pr.base.as_deref(), Some("main"));
        assert_eq!(plan.taxonomy.as_deref(), Some("api-service"));
        assert_eq!(plan.sections.len(), 1);
        let section = &plan.sections[0];
        assert_eq!(section.id, "read-path");
        assert_eq!(section.rationale.as_deref(), Some("why this comes here"));
        let step = &section.steps[0];
        assert_eq!(step.id, "read-path-1");
        assert_eq!(step.file, "api/handlers/user.go");
        assert_eq!(step.hunks[0].start, 42);
        assert_eq!(step.hunks[0].end, 88);
        assert_eq!(step.context_refs[0].file, "api/router.go");
        assert_eq!(
            step.context_refs[0]
                .lines
                .map(|lines| (lines.start, lines.end)),
            Some((10, 30))
        );
        assert_eq!(plan.unassigned_files[0].file, "go.sum");
    }

    #[test]
    fn should_parse_minimal_plan() {
        let json = r#"{
            "sections": [
                {
                    "id": "s1",
                    "title": "Section",
                    "steps": [
                        { "id": "s1-1", "file": "src/main.rs", "subtitle": "Entry point" }
                    ]
                }
            ]
        }"#;
        let plan = parse_and_validate(json).expect("minimal plan should parse");
        assert!(plan.pr.is_none());
        assert!(plan.sections[0].steps[0].hunks.is_empty());
        assert!(plan.sections[0].steps[0].context_refs.is_empty());
        assert!(plan.unassigned_files.is_empty());
    }

    #[test]
    fn should_reject_empty_sections() {
        let err = parse_and_validate(r#"{ "sections": [] }"#).expect_err("should be rejected");
        assert_eq!(err, "review plan: sections must not be empty");
    }

    #[test]
    fn should_reject_missing_subtitle() {
        let json = r#"{
            "sections": [
                {
                    "id": "s1",
                    "title": "Section",
                    "steps": [{ "id": "s1-1", "file": "src/main.rs" }]
                }
            ]
        }"#;
        let err = parse_and_validate(json).expect_err("should be rejected");
        assert_eq!(
            err,
            "review plan: section \"s1\" step \"s1-1\": subtitle must not be empty"
        );
    }

    #[test]
    fn should_reject_duplicate_step_ids() {
        let json = r#"{
            "sections": [
                {
                    "id": "s1",
                    "title": "Section",
                    "steps": [
                        { "id": "dup", "file": "a.rs", "subtitle": "first" }
                    ]
                },
                {
                    "id": "s2",
                    "title": "Other",
                    "steps": [
                        { "id": "dup", "file": "b.rs", "subtitle": "second" }
                    ]
                }
            ]
        }"#;
        let err = parse_and_validate(json).expect_err("should be rejected");
        assert_eq!(err, "review plan: duplicate step id \"dup\"");
    }

    #[test]
    fn should_ignore_unknown_top_level_fields() {
        let json = r#"{
            "some_future_field": { "nested": true },
            "sections": [
                {
                    "id": "s1",
                    "title": "Section",
                    "steps": [
                        { "id": "s1-1", "file": "src/main.rs", "subtitle": "Entry point" }
                    ]
                }
            ]
        }"#;
        let plan = parse_and_validate(json).expect("unknown fields should be ignored");
        assert_eq!(plan.sections.len(), 1);
    }

    #[test]
    fn should_parse_shipped_example_plan() {
        let json = include_str!("../../examples/review-plan.json");
        let plan = parse_and_validate(json).expect("examples/review-plan.json should be valid");
        let pr = plan
            .pr
            .as_ref()
            .expect("example plan should have a pr block");
        assert_eq!(pr.number, Some(512));
        assert_eq!(pr.base.as_deref(), Some("main"));
        assert_eq!(plan.taxonomy.as_deref(), Some("api-service"));
        assert_eq!(plan.sections.len(), 2);
        assert!(
            plan.sections.iter().all(|section| section.steps.len() == 2),
            "example plan should keep 2 steps per section"
        );
        let first_step = &plan.sections[0].steps[0];
        assert_eq!(first_step.file, "api/ratelimit/bucket.go");
        assert_eq!(first_step.hunks[0].start, 18);
        assert_eq!(first_step.context_refs.len(), 1);
        assert_eq!(plan.sections[1].steps[0].hunks.len(), 2);
        assert_eq!(plan.unassigned_files.len(), 2);
    }

    #[test]
    fn should_error_when_plan_file_is_missing() {
        let err = ReviewPlan::load(Path::new("/nonexistent/tuicr-review-plan.json"))
            .expect_err("missing file should error");
        assert!(
            err.starts_with("failed to read review plan /nonexistent/tuicr-review-plan.json:"),
            "unexpected error: {err}"
        );
    }
}
