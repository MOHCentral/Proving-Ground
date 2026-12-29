// SPDX-License-Identifier: GPL-3.0-only

//! Formatting and parsing of structured Proving Ground test reports on GitHub PRs.

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

pub const MARKER_PREFIX: &str = "<!-- proving-ground:v1 ";
pub const MARKER_SUFFIX: &str = " -->";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestVerdict {
    Passed,
    Failed,
    Comment,
}

impl TestVerdict {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Passed => "PASS",
            Self::Failed => "ISSUE FOUND",
            Self::Comment => "NOTES",
        }
    }

    #[must_use]
    pub fn github_review_event(self) -> &'static str {
        match self {
            Self::Passed => "APPROVE",
            Self::Failed => "REQUEST_CHANGES",
            Self::Comment => "COMMENT",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TestReportMetadata {
    pub status: TestVerdict,
    pub sha: String,
    pub os: String,
    pub arch: String,
    pub game: String,
    pub map: String,
    pub build_source: String,
    pub mode: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ParsedTestReport {
    pub author: String,
    pub avatar_url: String,
    pub submitted_at: String,
    pub html_url: String,
    pub review_state: String,
    pub metadata: TestReportMetadata,
    pub notes_excerpt: String,
    pub is_current_sha: bool,
}

/// Formats a tester report into GitHub-flavored Markdown containing a hidden parseable marker.
#[must_use]
pub fn format_report_markdown(
    meta: &TestReportMetadata,
    notes: &str,
    log_excerpt: Option<&str>,
) -> String {
    let short_sha = if meta.sha.len() > 8 {
        &meta.sha[..8]
    } else {
        &meta.sha
    };
    let verdict_line = match meta.status {
        TestVerdict::Passed => "### Proving Ground Test Report: Passed",
        TestVerdict::Failed => "### Proving Ground Test Report: Issue Found",
        TestVerdict::Comment => "### Proving Ground Test Report: Notes",
    };

    let mut out = String::new();
    out.push_str(verdict_line);
    out.push_str("\n\n");
    out.push_str("| Field | Value |\n");
    out.push_str("| --- | --- |\n");
    let _ = writeln!(out, "| Result | **{}** |", meta.status.label());
    let _ = writeln!(out, "| Commit | `{short_sha}` (`{}`) |", meta.sha);
    let _ = writeln!(out, "| Platform | `{}` (`{}`) |", meta.os, meta.arch);
    let _ = writeln!(out, "| Game | {} |", meta.game);
    let _ = writeln!(out, "| Map | `{}` |", meta.map);
    let _ = writeln!(out, "| Mode | {} |", meta.mode);
    let _ = writeln!(out, "| Build source | {} |", meta.build_source);

    let trimmed_notes = notes.trim();
    if !trimmed_notes.is_empty() {
        out.push_str("\n**Tester notes:**\n\n");
        out.push_str(trimmed_notes);
        out.push('\n');
    }

    if let Some(excerpt) = log_excerpt {
        let cleaned = excerpt.trim();
        if !cleaned.is_empty() {
            out.push_str("\n<details>\n<summary>Console log excerpt</summary>\n\n```text\n");
            let truncated = if cleaned.len() > 4000 {
                &cleaned[cleaned.len() - 4000..]
            } else {
                cleaned
            };
            out.push_str(truncated);
            out.push_str("\n```\n</details>\n");
        }
    }

    if let Ok(json) = serde_json::to_string(meta) {
        out.push('\n');
        out.push_str(MARKER_PREFIX);
        out.push_str(&json);
        out.push_str(MARKER_SUFFIX);
        out.push('\n');
    }

    out
}

/// Extracts `TestReportMetadata` from a GitHub review or comment body if present.
#[must_use]
pub fn parse_report_marker(body: &str) -> Option<TestReportMetadata> {
    let start = body.find(MARKER_PREFIX)?;
    let rest = &body[start + MARKER_PREFIX.len()..];
    let end = rest.find(MARKER_SUFFIX)?;
    let json = rest[..end].trim();
    serde_json::from_str::<TestReportMetadata>(json).ok()
}

/// Extracts plain tester notes from a formatted Proving Ground report body.
#[must_use]
pub fn extract_notes_excerpt(body: &str) -> String {
    let heading = "**Tester notes:**";
    if let Some(pos) = body.find(heading) {
        let after = body[pos + heading.len()..].trim_start();
        let stop = after
            .find("<details>")
            .or_else(|| after.find(MARKER_PREFIX))
            .unwrap_or(after.len());
        return after[..stop].trim().to_string();
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_round_trips_and_extracts_notes() {
        let meta = TestReportMetadata {
            status: TestVerdict::Passed,
            sha: "32b1acea8834302ceea6530e5bdccfeef7086db8".into(),
            os: "macos".into(),
            arch: "aarch64".into(),
            game: "Allied Assault".into(),
            map: "dm/mohdm1".into(),
            build_source: "local_cmake".into(),
            mode: "Server + Client".into(),
        };

        let md = format_report_markdown(
            &meta,
            "Voting timeout fired cleanly after 30 seconds.",
            Some("Server Initialization Complete"),
        );
        assert!(md.contains("32b1acea"));
        assert!(md.contains("<summary>Console log excerpt</summary>"));
        assert!(!md.contains('\u{2014}'));

        let parsed = parse_report_marker(&md).expect("parse marker");
        assert_eq!(parsed, meta);

        let notes = extract_notes_excerpt(&md);
        assert_eq!(notes, "Voting timeout fired cleanly after 30 seconds.");
    }

    #[test]
    fn parse_returns_none_for_regular_comment() {
        assert!(parse_report_marker("Looks good to me!").is_none());
    }
}
