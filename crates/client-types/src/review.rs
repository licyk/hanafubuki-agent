// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use hanafubuki_agent_contracts::AgentSessionId;
use serde::Deserialize;
use serde::Serialize;
use std::path::PathBuf;

/// One issue the reviewer flagged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReviewFinding {
    pub title: String,
    pub body: String,
    pub confidence_score: f32,
    /// 0 (P0, drop everything) to 3 (P3, nice to have), when given.
    pub priority: Option<i32>,
    pub code_location: Option<AgentReviewCodeLocation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReviewCodeLocation {
    pub absolute_file_path: PathBuf,
    pub line_range: AgentReviewLineRange,
}

/// Inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentReviewLineRange {
    pub start: u32,
    pub end: u32,
}

/// What a review found, read from its reviewer's final answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReviewOutput {
    pub findings: Vec<AgentReviewFinding>,
    /// The reviewer's verdict, `patch is correct` or `patch is incorrect`
    /// as the rubric asks; empty when it gave none.
    pub overall_correctness: String,
    /// Why; the whole answer when it was not the JSON the rubric asks for.
    pub overall_explanation: String,
    pub overall_confidence_score: f32,
    /// The review session, a child of the reviewed one.
    pub child_session: AgentSessionId,
}

impl AgentReviewOutput {
    /// The review as the user reads it: the explanation, then the findings,
    /// each with its location and body.
    pub fn render_text(&self) -> String {
        let mut sections = Vec::new();
        let explanation = self.overall_explanation.trim();
        if !explanation.is_empty() {
            sections.push(explanation.to_string());
        }
        if !self.findings.is_empty() {
            sections.push(findings_block(&self.findings).trim().to_string());
        }
        if sections.is_empty() {
            REVIEW_FALLBACK_MESSAGE.to_string()
        } else {
            sections.join("\n\n")
        }
    }
}

/// What a review looks at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AgentReviewTarget {
    /// The working tree's staged, unstaged and untracked changes.
    UncommittedChanges,
    /// What `HEAD` adds to `branch`, from their merge base.
    BaseBranch { branch: String },
    /// What one commit changed; `title` is its subject, when known.
    Commit { sha: String, title: Option<String> },
    /// The user's own request, as the review's first message.
    Custom { instructions: String },
}

/// What the review targets are chosen from: the working directory's
/// repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReviewTargets {
    /// The local branches, the default one (`main`, else `master`) first.
    pub branches: Vec<String>,
    /// `None` while `HEAD` is detached.
    pub current_branch: Option<String>,
    /// The latest 100 commits of `HEAD`, newest first.
    pub commits: Vec<AgentReviewCommit>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReviewCommit {
    pub sha: String,
    /// The first line of its message.
    pub subject: String,
}

const REVIEW_FALLBACK_MESSAGE: &str = "Reviewer failed to output a response.";

/// The findings as plain text: a header, then each finding's title,
/// location and indented body.
pub fn findings_block(findings: &[AgentReviewFinding]) -> String {
    let mut lines = vec![String::new()];
    lines.push(if findings.len() > 1 {
        "Full review comments:".to_string()
    } else {
        "Review comment:".to_string()
    });
    for finding in findings {
        lines.push(String::new());
        lines.push(match &finding.code_location {
            Some(location) => format!(
                "- {} — {}:{}-{}",
                finding.title,
                location.absolute_file_path.display(),
                location.line_range.start,
                location.line_range.end
            ),
            None => format!("- {}", finding.title),
        });
        lines.extend(finding.body.lines().map(|line| format!("  {line}")));
    }
    lines.join("\n")
}
