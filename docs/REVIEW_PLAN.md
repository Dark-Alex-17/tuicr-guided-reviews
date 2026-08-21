# Review plan format (`--plan-file`)

tuicr can follow a **guided review tour** described by an external JSON file:

```sh
tuicr --plan-file review-plan.json            # working-tree diff + tour
tuicr --plan-file review-plan.json -r main..HEAD
tuicr pr 512 --plan-file review-plan.json     # any diff source works
```

tuicr never generates plans — it only displays them. **Any tool or agent can produce one**:
the agent works with the file on disk, writes the JSON, and hands the path to tuicr. This page
documents the format for those plan-generating tools. A complete example ships as
[`examples/review-plan.json`](../examples/review-plan.json) (kept valid by a unit test).

## The document shape

A plan orders a review into **sections** (acts of the tour) containing **steps** (stops), each
pointing at a file — optionally at specific line ranges — with a one-line `subtitle` narrating
what to look at there.

```jsonc
{
  "pr": {                            // optional block; every field inside is optional
    "number": 512,
    "title": "Add rate limiting to the public API",
    "url": "https://example.com/acme/api/pull/512",
    "base": "main",
    "head_sha": "0f3c2a1d…",
    "summary": "One-paragraph overview of the change."
  },
  "generated_at": "2026-08-20T12:00:00Z",  // optional, ignored by tuicr
  "taxonomy": "api-service",               // optional; shown in the tour panel header
  "sections": [                            // REQUIRED, at least 1 — ordered; this IS the tour
    {
      "id": "limiter-core",                // required, non-empty
      "title": "Act 1: The rate limiter",  // required, non-empty
      "rationale": "Why this comes first", // optional; rendered dim under the title
      "steps": [                           // REQUIRED, at least 1 — ordered
        {
          "id": "limiter-core-1",          // required, non-empty, unique across the whole plan
          "file": "api/ratelimit/bucket.go", // required — repo-relative path as tuicr displays it
          "hunks": [{ "start": 18, "end": 74 }], // optional — NEW-side line ranges
          "subtitle": "Token bucket: capacity, refill rate, take() fast path.", // required, non-empty
          "context_refs": [                // optional — displayed only, never jumped to
            {
              "file": "api/ratelimit/clock.go",
              "lines": { "start": 5, "end": 22 },
              "why": "The injectable clock the bucket refills against."
            }
          ]
        }
      ]
    }
  ],
  "unassigned_files": [                    // optional — changed files the tour skips, with reasons
    { "file": "go.sum", "reason": "generated" }
  ]
}
```

## Field reference

### Top level

| Field              | Required | Meaning                                                                                  |
| ------------------ | -------- | ---------------------------------------------------------------------------------------- |
| `pr`               | no       | PR metadata block; all fields inside are optional. The title appears in the panel header. |
| `taxonomy`         | no       | Free-form change classification (e.g. `"api-service"`); shown in the panel header.        |
| `sections`         | **yes**  | Ordered, non-empty array. The section/step order defines the tour order.                  |
| `unassigned_files` | no       | Changed files deliberately left out of the tour; listed dim at the bottom of the panel.   |

### `sections[]`

| Field       | Required | Meaning                                             |
| ----------- | -------- | ---------------------------------------------------- |
| `id`        | **yes**  | Non-empty identifier; used in load-error messages.   |
| `title`     | **yes**  | Non-empty heading rendered in the panel and banner.  |
| `rationale` | no       | Why this section comes at this point in the review.  |
| `steps`     | **yes**  | Ordered, non-empty array of steps.                   |

### `sections[].steps[]`

| Field          | Required | Meaning                                                                                                                                  |
| -------------- | -------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `id`           | **yes**  | Non-empty and **unique across the entire plan** (not just within its section).                                                             |
| `file`         | **yes**  | Repo-relative path exactly as tuicr displays it in the file tree (for renames, the new path).                                              |
| `hunks`        | no       | Array of `{ "start": N, "end": N }` **new-side** line-number ranges. The jump anchor is the first hunk's `start`; omit to anchor at the file's first changed line. |
| `subtitle`     | **yes**  | Non-empty one-liner narrating the step; shown in the panel and in the banner above the diff.                                               |
| `context_refs` | no       | Related code worth reading alongside (`file` + optional `lines` + optional `why`). Rendered as dim indented lines in the panel; tuicr never jumps to them. |

### `unassigned_files[]`

| Field    | Required | Meaning                        |
| -------- | -------- | ------------------------------ |
| `file`   | **yes*** | Path of the skipped file.      |
| `reason` | no       | Why the tour does not cover it. |

\* `unassigned_files` entries are display-only and not validated at load time; an empty `file`
renders as an empty row rather than failing the load.

## Validation: load time vs jump time

When `--plan-file` is passed, tuicr validates the plan **at startup** and exits non-zero with a
message on stderr if it is invalid. Load-time checks:

- The file reads and parses as JSON.
- `sections` is non-empty; every section has a non-empty `id`, a non-empty `title`, and at
  least one step.
- Every step has a non-empty `id`, `file`, and `subtitle`; step ids are unique plan-wide.

**Not validated at load time:** whether a step's `file` exists in the loaded diff. Files may be
filtered out (`.tuicrignore`, file-tree filters), renamed, or the plan may be stale relative to
the branch. File resolution happens lazily **at jump time**: jumping to a step whose file is not
in the current diff shows a warning (`Step's file not in this diff: …`) and leaves the view
untouched, and the tour panel simply renders that step without a resolvable anchor. A plan can
therefore safely mention files the reviewer has hidden or that no longer exist.

## Forward compatibility

**Unknown fields are ignored at every level** of the document. Plan generators are free to embed
extra metadata (scoring, provenance, tool-specific hints) without breaking older tuicr builds —
`generated_at` is exactly such a field: conventional, but not read by tuicr. Do not rely on
tuicr rejecting misspelled optional fields; only the required fields above are enforced.

## What tuicr does with the plan

- `:tour` opens/closes the tour panel listing sections and steps; `Enter` jumps to the selected
  step's file and anchor line in the diff. A `✓` marks steps whose file is already reviewed.
- `:tour next` / `:tour prev` walk the plan in order from anywhere (no wrapping).
- While a step is active, a banner above the diff shows
  `Tour [i/N] <section title> ▸ <subtitle>`, wrapping across up to four lines; `:tour hide`
  dismisses it.
- The active tour step is included in the payload sent by the ask-agent feature (`:ask`), so an
  answering agent sees where in the tour the question was asked.

See [KEYBINDINGS.md — Guided tour](KEYBINDINGS.md#guided-tour) for the interactive reference.

## Tips for plan generators

- Order sections to tell the story of the change (core abstraction first, wiring second, tests
  where they clarify behavior), not in file-path order — reviewers already have the file tree.
- Keep subtitles to one sentence; they render on a single banner line above the diff.
- Take `hunks` line numbers from the **new** side of the diff (e.g. the post-image line numbers
  in `git diff`); the first hunk's `start` is the jump anchor.
- Use `unassigned_files` to show the reviewer that leftovers were considered, not forgotten.
- List generated or mechanical files under `unassigned_files` instead of dedicating steps to
  them.
