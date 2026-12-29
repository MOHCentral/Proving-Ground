// SPDX-License-Identifier: GPL-3.0-only

//! GitHub REST API client for PR browsing, artifact lookup/download, and review submission.

use std::path::Path;

use futures_util::StreamExt;
use reqwest::{Client, StatusCode, header};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use crate::artifacts::HostPlatform;
use crate::auth::AuthenticatedUser;
use crate::error::{PgError, PgResult};
use crate::review_format::{
    ParsedTestReport, TestVerdict, extract_notes_excerpt, parse_report_marker,
};

const DEFAULT_API_BASE: &str = "https://api.github.com";
const USER_AGENT: &str = "MOHCentral-Proving-Ground/0.1";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrLabel {
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrSummary {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub author_login: String,
    pub author_avatar: String,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub updated_at: String,
    pub html_url: String,
    pub labels: Vec<PrLabel>,
    pub comments_count: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrFileChange {
    pub filename: String,
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CiArtifact {
    pub id: u64,
    pub name: String,
    pub size_in_bytes: u64,
    pub archive_download_url: String,
    pub expired: bool,
    pub run_id: u64,
    pub run_url: String,
    pub matched_host: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CiStatus {
    pub state: String,
    pub run_id: Option<u64>,
    pub run_name: Option<String>,
    pub run_url: Option<String>,
    pub conclusion: Option<String>,
    pub matching_artifact: Option<CiArtifact>,
    pub all_artifacts: Vec<CiArtifact>,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrDetail {
    pub summary: PrSummary,
    pub body: String,
    pub created_at: String,
    pub changed_files: Vec<PrFileChange>,
    pub ci: CiStatus,
    pub reports: Vec<ParsedTestReport>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SubmittedReport {
    pub html_url: String,
    pub event_used: String,
    pub fallback_notice: Option<String>,
}

#[derive(Clone, Debug)]
pub struct GitHubClient {
    http: Client,
    api_base: String,
    token: Option<String>,
}

impl GitHubClient {
    /// Creates a GitHub API client targeting `https://api.github.com`.
    ///
    /// # Errors
    /// Returns `PgError::Http` if the TLS client cannot be initialized.
    pub fn new(token: Option<String>) -> PgResult<Self> {
        Self::with_base_url(DEFAULT_API_BASE, token)
    }

    /// Creates a GitHub API client targeting a custom API base URL (used in tests).
    ///
    /// # Errors
    /// Returns `PgError::Http` if the TLS client cannot be initialized.
    pub fn with_base_url(api_base: &str, token: Option<String>) -> PgResult<Self> {
        let http = Client::builder().user_agent(USER_AGENT).build()?;
        Ok(Self {
            http,
            api_base: api_base.trim_end_matches('/').to_string(),
            token: token.filter(|t| !t.trim().is_empty()),
        })
    }

    fn request(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        let mut req = self
            .http
            .request(method, url)
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &self.token {
            req = req.bearer_auth(token);
        }
        req
    }

    async fn parse_error(resp: reqwest::Response) -> PgError {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(String::from))
            .unwrap_or_else(|| {
                if text.trim().is_empty() {
                    format!("HTTP {status}")
                } else {
                    text
                }
            });
        PgError::GitHubApi { status, message }
    }

    /// Fetches the authenticated GitHub user profile.
    ///
    /// # Errors
    /// Returns `PgError::Auth` if no token is set, or `PgError::GitHubApi` / `PgError::Http` on failure.
    pub async fn get_viewer(&self) -> PgResult<AuthenticatedUser> {
        if self.token.is_none() {
            return Err(PgError::Auth("Not signed in to GitHub".into()));
        }
        let url = format!("{}/user", self.api_base);
        let resp = self.request(reqwest::Method::GET, &url).send().await?;
        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }

        let u: RawUser = resp.json().await?;
        Ok(AuthenticatedUser {
            login: u.login,
            name: u.name,
            avatar_url: u.avatar_url,
            html_url: u.html_url,
        })
    }

    /// Lists pull requests for the target repository.
    ///
    /// # Errors
    /// Returns `PgError::GitHubApi` or `PgError::Http` on API failures.
    pub async fn list_pull_requests(
        &self,
        owner: &str,
        repo: &str,
        state: &str,
        page: u32,
    ) -> PgResult<Vec<PrSummary>> {
        let valid_state = match state {
            "closed" | "all" => state,
            _ => "open",
        };
        let url = format!(
            "{}/repos/{owner}/{repo}/pulls?state={valid_state}&sort=updated&direction=desc&per_page=50&page={page}",
            self.api_base
        );
        let resp = self.request(reqwest::Method::GET, &url).send().await?;
        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }

        let raw: Vec<RawPr> = resp.json().await?;
        Ok(raw.into_iter().map(Into::into).collect())
    }

    /// Loads full PR details, changed files, CI build artifacts, and parsed Proving Ground reports.
    ///
    /// # Errors
    /// Returns `PgError::GitHubApi` or `PgError::Http` if loading the PR itself fails.
    pub async fn get_pull_request_detail(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        host: &HostPlatform,
    ) -> PgResult<PrDetail> {
        let pr_url = format!("{}/repos/{owner}/{repo}/pulls/{number}", self.api_base);
        let resp = self.request(reqwest::Method::GET, &pr_url).send().await?;
        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }
        let raw_pr: RawPr = resp.json().await?;
        let head_sha = raw_pr.head.sha.clone();
        let body = raw_pr.body.clone().unwrap_or_default();
        let created_at = raw_pr.created_at.clone();
        let summary: PrSummary = raw_pr.into();

        let files_fut = self.fetch_pr_files(owner, repo, number);
        let ci_fut = self.fetch_ci_status(owner, repo, &head_sha, host);
        let reports_fut = self.fetch_test_reports(owner, repo, number, &head_sha);
        let (changed_files, ci, reports) = tokio::join!(files_fut, ci_fut, reports_fut);

        Ok(PrDetail {
            summary,
            body,
            created_at,
            changed_files: changed_files.unwrap_or_default(),
            ci,
            reports: reports.unwrap_or_default(),
        })
    }

    async fn fetch_pr_files(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
    ) -> PgResult<Vec<PrFileChange>> {
        let url = format!(
            "{}/repos/{owner}/{repo}/pulls/{number}/files?per_page=100",
            self.api_base
        );
        let resp = self.request(reqwest::Method::GET, &url).send().await?;
        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }
        let files: Vec<PrFileChange> = resp.json().await?;
        Ok(files)
    }

    async fn fetch_test_reports(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        head_sha: &str,
    ) -> PgResult<Vec<ParsedTestReport>> {
        let mut reports = Vec::new();

        let reviews_url = format!(
            "{}/repos/{owner}/{repo}/pulls/{number}/reviews?per_page=100",
            self.api_base
        );
        if let Ok(resp) = self
            .request(reqwest::Method::GET, &reviews_url)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(raw_reviews) = resp.json::<Vec<RawReview>>().await {
                    for rev in raw_reviews {
                        let body = rev.body.unwrap_or_default();
                        if let Some(meta) = parse_report_marker(&body) {
                            let is_current_sha = meta.sha.eq_ignore_ascii_case(head_sha)
                                || (meta.sha.len() >= 7
                                    && head_sha
                                        .to_ascii_lowercase()
                                        .starts_with(&meta.sha.to_ascii_lowercase()));
                            reports.push(ParsedTestReport {
                                author: rev.user.login,
                                avatar_url: rev.user.avatar_url,
                                submitted_at: rev.submitted_at.unwrap_or_default(),
                                html_url: rev.html_url,
                                review_state: rev.state,
                                notes_excerpt: extract_notes_excerpt(&body),
                                metadata: meta,
                                is_current_sha,
                            });
                        }
                    }
                }
            }
        }

        let comments_url = format!(
            "{}/repos/{owner}/{repo}/issues/{number}/comments?per_page=100",
            self.api_base
        );
        if let Ok(resp) = self
            .request(reqwest::Method::GET, &comments_url)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(raw_comments) = resp.json::<Vec<RawIssueComment>>().await {
                    for c in raw_comments {
                        let body = c.body.unwrap_or_default();
                        if let Some(meta) = parse_report_marker(&body) {
                            let is_current_sha = meta.sha.eq_ignore_ascii_case(head_sha)
                                || (meta.sha.len() >= 7
                                    && head_sha
                                        .to_ascii_lowercase()
                                        .starts_with(&meta.sha.to_ascii_lowercase()));
                            reports.push(ParsedTestReport {
                                author: c.user.login,
                                avatar_url: c.user.avatar_url,
                                submitted_at: c.created_at,
                                html_url: c.html_url,
                                review_state: "COMMENT".to_string(),
                                notes_excerpt: extract_notes_excerpt(&body),
                                metadata: meta,
                                is_current_sha,
                            });
                        }
                    }
                }
            }
        }

        reports.sort_by(|a, b| b.submitted_at.cmp(&a.submitted_at));
        Ok(reports)
    }

    #[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
    async fn fetch_ci_status(
        &self,
        owner: &str,
        repo: &str,
        head_sha: &str,
        host: &HostPlatform,
    ) -> CiStatus {
        let runs_url = format!(
            "{}/repos/{owner}/{repo}/actions/runs?head_sha={head_sha}&per_page=25",
            self.api_base
        );
        let resp = match self.request(reqwest::Method::GET, &runs_url).send().await {
            Ok(r) => r,
            Err(err) => {
                return CiStatus {
                    state: "unavailable".into(),
                    run_id: None,
                    run_name: None,
                    run_url: None,
                    conclusion: None,
                    matching_artifact: None,
                    all_artifacts: Vec::new(),
                    message: format!("Could not query GitHub Actions: {err}"),
                };
            }
        };

        if !resp.status().is_success() {
            let err = Self::parse_error(resp).await;
            return CiStatus {
                state: "unavailable".into(),
                run_id: None,
                run_name: None,
                run_url: None,
                conclusion: None,
                matching_artifact: None,
                all_artifacts: Vec::new(),
                message: format!("Actions API error: {err}"),
            };
        }

        let runs = resp
            .json::<RunsResp>()
            .await
            .map_or_else(|_| Vec::new(), |r| r.workflow_runs);

        let Some(chosen_run) = select_build_run(&runs) else {
            return CiStatus {
                state: "missing".into(),
                run_id: None,
                run_name: None,
                run_url: None,
                conclusion: None,
                matching_artifact: None,
                all_artifacts: Vec::new(),
                message: "No CI Builds workflow run found for this commit. Use Local Build to compile this PR branch.".into(),
            };
        };

        if chosen_run.status != "completed" {
            return CiStatus {
                state: "pending".into(),
                run_id: Some(chosen_run.id),
                run_name: Some(chosen_run.name.clone()),
                run_url: Some(chosen_run.html_url.clone()),
                conclusion: chosen_run.conclusion.clone(),
                matching_artifact: None,
                all_artifacts: Vec::new(),
                message: format!(
                    "CI run '{}' is currently {}. Wait for it to finish or use Local Build.",
                    chosen_run.name, chosen_run.status
                ),
            };
        }

        if chosen_run.conclusion.as_deref() != Some("success") {
            let concl = chosen_run
                .conclusion
                .clone()
                .unwrap_or_else(|| "unknown".into());
            return CiStatus {
                state: "failed".into(),
                run_id: Some(chosen_run.id),
                run_name: Some(chosen_run.name.clone()),
                run_url: Some(chosen_run.html_url.clone()),
                conclusion: Some(concl.clone()),
                matching_artifact: None,
                all_artifacts: Vec::new(),
                message: format!(
                    "CI run '{}' finished with conclusion '{concl}'. You can inspect the run or try Local Build.",
                    chosen_run.name
                ),
            };
        }

        let artifacts_url = format!(
            "{}/repos/{owner}/{repo}/actions/runs/{}/artifacts?per_page=100",
            self.api_base, chosen_run.id
        );
        let art_resp = match self
            .request(reqwest::Method::GET, &artifacts_url)
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            _ => {
                return CiStatus {
                    state: "unavailable".into(),
                    run_id: Some(chosen_run.id),
                    run_name: Some(chosen_run.name.clone()),
                    run_url: Some(chosen_run.html_url.clone()),
                    conclusion: chosen_run.conclusion.clone(),
                    matching_artifact: None,
                    all_artifacts: Vec::new(),
                    message: "CI succeeded, but artifacts could not be listed.".into(),
                };
            }
        };

        let raw_artifacts = art_resp
            .json::<ArtifactsResp>()
            .await
            .map_or_else(|_| Vec::new(), |r| r.artifacts);

        let all_artifacts: Vec<CiArtifact> = raw_artifacts
            .into_iter()
            .map(|a| {
                let matched_host = !a.expired
                    && host
                        .preferred_artifacts
                        .iter()
                        .any(|preferred| preferred == &a.name);
                CiArtifact {
                    id: a.id,
                    name: a.name,
                    size_in_bytes: a.size_in_bytes,
                    archive_download_url: a.archive_download_url,
                    expired: a.expired,
                    run_id: chosen_run.id,
                    run_url: chosen_run.html_url.clone(),
                    matched_host,
                }
            })
            .collect();

        let matching_artifact = host.preferred_artifacts.iter().find_map(|preferred| {
            all_artifacts
                .iter()
                .find(|a| !a.expired && &a.name == preferred)
                .cloned()
        });

        let (state, message) = if let Some(ref art) = matching_artifact {
            (
                "ready".into(),
                format!(
                    "CI artifact '{}' ready ({:.1} MB).",
                    art.name,
                    (art.size_in_bytes as f64) / (1024.0 * 1024.0)
                ),
            )
        } else {
            (
                "missing_artifact".into(),
                format!(
                    "CI succeeded, but no unexpired artifact matched {}/{}. Use Local Build instead.",
                    host.os, host.arch
                ),
            )
        };

        CiStatus {
            state,
            run_id: Some(chosen_run.id),
            run_name: Some(chosen_run.name.clone()),
            run_url: Some(chosen_run.html_url.clone()),
            conclusion: chosen_run.conclusion.clone(),
            matching_artifact,
            all_artifacts,
            message,
        }
    }

    /// Streams a GitHub Actions artifact zip to `dest_path`.
    /// Requires a linked GitHub token because GitHub restricts artifact downloads to authenticated requests.
    ///
    /// # Errors
    /// Returns `PgError::Auth`, `PgError::GitHubApi`, `PgError::Http`, or `PgError::Io` on failure.
    pub async fn download_artifact_zip<F>(
        &self,
        archive_download_url: &str,
        dest_path: &Path,
        on_progress: F,
    ) -> PgResult<()>
    where
        F: Fn(u64, Option<u64>) + Send + Sync,
    {
        if self.token.is_none() {
            return Err(PgError::Auth(
                "Link your GitHub account before downloading CI build artifacts.".into(),
            ));
        }

        // `reqwest` strips Authorization headers automatically when redirecting across origins
        // (such as api.github.com -> Azure Blob Storage signed URL).
        let resp = self
            .request(reqwest::Method::GET, archive_download_url)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }

        if let Some(parent) = dest_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let total = resp.content_length();
        let mut file = tokio::fs::File::create(dest_path).await?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;

        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
            on_progress(downloaded, total);
        }
        file.flush().await?;
        Ok(())
    }

    /// Submits a structured Proving Ground test report as a GitHub PR review.
    /// Automatically falls back to `COMMENT` when reviewing your own PR.
    ///
    /// # Errors
    /// Returns `PgError::Auth`, `PgError::GitHubApi`, or `PgError::Http` on failure.
    #[allow(clippy::too_many_arguments)]
    pub async fn submit_test_report(
        &self,
        owner: &str,
        repo: &str,
        pr_number: u64,
        pr_author: &str,
        viewer_login: &str,
        commit_sha: &str,
        verdict: TestVerdict,
        body: &str,
    ) -> PgResult<SubmittedReport> {
        if self.token.is_none() {
            return Err(PgError::Auth(
                "Link your GitHub account before posting test results.".into(),
            ));
        }

        let is_own_pr = viewer_login.eq_ignore_ascii_case(pr_author);
        let desired_event = verdict.github_review_event();
        let (event_to_send, mut fallback_notice) = if is_own_pr && desired_event != "COMMENT" {
            (
                "COMMENT",
                Some("GitHub does not allow approving or requesting changes on your own PR, so this report was posted as a COMMENT review.".to_string()),
            )
        } else {
            (desired_event, None)
        };

        match self
            .post_review(owner, repo, pr_number, commit_sha, event_to_send, body)
            .await
        {
            Ok(html_url) => Ok(SubmittedReport {
                html_url,
                event_used: event_to_send.to_string(),
                fallback_notice,
            }),
            Err(PgError::GitHubApi { status, message })
                if status == StatusCode::UNPROCESSABLE_ENTITY.as_u16()
                    && event_to_send != "COMMENT" =>
            {
                let html_url = self
                    .post_review(owner, repo, pr_number, commit_sha, "COMMENT", body)
                    .await?;
                fallback_notice = Some(format!(
                    "GitHub rejected '{event_to_send}' ({message}), so this report was posted as a COMMENT review."
                ));
                Ok(SubmittedReport {
                    html_url,
                    event_used: "COMMENT".to_string(),
                    fallback_notice,
                })
            }
            Err(err) => Err(err),
        }
    }

    async fn post_review(
        &self,
        owner: &str,
        repo: &str,
        pr_number: u64,
        commit_sha: &str,
        event: &str,
        body: &str,
    ) -> PgResult<String> {
        let url = format!(
            "{}/repos/{owner}/{repo}/pulls/{pr_number}/reviews",
            self.api_base
        );
        let payload = serde_json::json!({
            "commit_id": commit_sha,
            "event": event,
            "body": body,
        });
        let resp = self
            .request(reqwest::Method::POST, &url)
            .json(&payload)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }
        let val: serde_json::Value = resp.json().await?;
        Ok(val
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string())
    }
}

fn select_build_run(runs: &[RawWorkflowRun]) -> Option<&RawWorkflowRun> {
    // Prefer a completed successful "Builds" workflow run, then any completed "Builds" run,
    // then the latest "Builds" run, and finally any run named with "build".
    let is_builds_workflow = |r: &RawWorkflowRun| {
        r.name.eq_ignore_ascii_case("Builds")
            || r.path
                .as_deref()
                .is_some_and(|p| p.ends_with("branches-build.yml"))
    };

    runs.iter()
        .find(|r| {
            is_builds_workflow(r)
                && r.status == "completed"
                && r.conclusion.as_deref() == Some("success")
        })
        .or_else(|| {
            runs.iter()
                .find(|r| is_builds_workflow(r) && r.status == "completed")
        })
        .or_else(|| runs.iter().find(|r| is_builds_workflow(r)))
}

#[derive(Deserialize)]
struct RawUser {
    login: String,
    name: Option<String>,
    avatar_url: String,
    html_url: String,
}

#[derive(Deserialize)]
struct RunsResp {
    workflow_runs: Vec<RawWorkflowRun>,
}

#[derive(Deserialize)]
struct ArtifactsResp {
    artifacts: Vec<RawArtifact>,
}

#[derive(Deserialize)]
struct RawUserRef {
    login: String,
    avatar_url: String,
}

#[derive(Deserialize)]
struct RawBranchRef {
    #[serde(rename = "ref")]
    ref_name: String,
    sha: String,
}

#[derive(Deserialize)]
struct RawPr {
    number: u64,
    title: String,
    state: String,
    #[serde(default)]
    draft: bool,
    body: Option<String>,
    user: RawUserRef,
    head: RawBranchRef,
    base: RawBranchRef,
    created_at: String,
    updated_at: String,
    html_url: String,
    #[serde(default)]
    labels: Vec<PrLabel>,
    #[serde(default)]
    comments: u64,
}

impl From<RawPr> for PrSummary {
    fn from(raw: RawPr) -> Self {
        Self {
            number: raw.number,
            title: raw.title,
            state: raw.state,
            draft: raw.draft,
            author_login: raw.user.login,
            author_avatar: raw.user.avatar_url,
            head_ref: raw.head.ref_name,
            head_sha: raw.head.sha,
            base_ref: raw.base.ref_name,
            updated_at: raw.updated_at,
            html_url: raw.html_url,
            labels: raw.labels,
            comments_count: raw.comments,
        }
    }
}

#[derive(Deserialize)]
struct RawReview {
    user: RawUserRef,
    state: String,
    body: Option<String>,
    submitted_at: Option<String>,
    html_url: String,
}

#[derive(Deserialize)]
struct RawIssueComment {
    user: RawUserRef,
    body: Option<String>,
    created_at: String,
    html_url: String,
}

#[derive(Deserialize)]
struct RawWorkflowRun {
    id: u64,
    name: String,
    path: Option<String>,
    status: String,
    conclusion: Option<String>,
    html_url: String,
}

#[derive(Deserialize)]
struct RawArtifact {
    id: u64,
    name: String,
    size_in_bytes: u64,
    archive_download_url: String,
    expired: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_server<F>(handler: F) -> String
    where
        F: Fn(String, String) -> (u16, &'static str, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handler = std::sync::Arc::new(handler);

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0_u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let first_line = req.lines().next().unwrap_or_default().to_string();
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or_default().to_string();
                    let (status, content_type, resp_body) = handler(first_line, body);
                    let response = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });

        format!("http://{addr}")
    }

    #[tokio::test]
    async fn lists_pull_requests_from_mock_api() {
        let base = spawn_mock_server(|req_line, _| {
            if req_line.contains("/repos/MOHCentral/openmohaa/pulls?") {
                let json = r#"[
                    {
                        "number": 278,
                        "title": "Harden voting",
                        "state": "open",
                        "draft": true,
                        "body": "Test description",
                        "user": {"login": "tester", "avatar_url": "https://example.com/a.png"},
                        "head": {"ref": "feat/voting", "sha": "32b1acea8834302ceea6530e5bdccfeef7086db8"},
                        "base": {"ref": "main", "sha": "b261ac08"},
                        "created_at": "2026-12-29T10:00:00Z",
                        "updated_at": "2026-12-29T12:00:00Z",
                        "html_url": "https://github.com/MOHCentral/openmohaa/pull/278",
                        "labels": [{"name": "voting", "color": "d9a648"}],
                        "comments": 2
                    }
                ]"#;
                (200, "application/json", json.to_string())
            } else {
                (404, "application/json", r#"{"message":"not found"}"#.to_string())
            }
        })
        .await;

        let client = GitHubClient::with_base_url(&base, None).expect("client");
        let prs = client
            .list_pull_requests("MOHCentral", "openmohaa", "open", 1)
            .await
            .expect("prs");
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0].number, 278);
        assert!(prs[0].draft);
        assert_eq!(prs[0].author_login, "tester");
    }

    #[tokio::test]
    async fn self_review_falls_back_to_comment() {
        let base = spawn_mock_server(|req_line, body| {
            if req_line.starts_with("POST /repos/MOHCentral/openmohaa/pulls/278/reviews") {
                assert!(
                    body.contains(r#""event":"COMMENT""#),
                    "expected COMMENT fallback, got body: {body}"
                );
                (
                    200,
                    "application/json",
                    r#"{"html_url":"https://github.com/MOHCentral/openmohaa/pull/278#pullrequestreview-1"}"#
                        .to_string(),
                )
            } else {
                (404, "application/json", r#"{"message":"not found"}"#.to_string())
            }
        })
        .await;

        let client = GitHubClient::with_base_url(&base, Some("tok".into())).expect("client");
        let res = client
            .submit_test_report(
                "MOHCentral",
                "openmohaa",
                278,
                "Appelpitje",
                "appelpitje",
                "32b1acea",
                TestVerdict::Passed,
                "Tested OK",
            )
            .await
            .expect("submit");
        assert_eq!(res.event_used, "COMMENT");
        assert!(res.fallback_notice.is_some());
    }

    #[tokio::test]
    async fn other_author_approve_retries_comment_on_422() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls_clone = calls.clone();
        let base = spawn_mock_server(move |req_line, body| {
            if req_line.starts_with("POST /repos/MOHCentral/openmohaa/pulls/100/reviews") {
                let n = calls_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    assert!(body.contains(r#""event":"APPROVE""#));
                    (
                        422,
                        "application/json",
                        r#"{"message":"Cannot approve pull request"}"#.to_string(),
                    )
                } else {
                    assert!(body.contains(r#""event":"COMMENT""#));
                    (
                        200,
                        "application/json",
                        r#"{"html_url":"https://github.com/MOHCentral/openmohaa/pull/100#review-2"}"#
                            .to_string(),
                    )
                }
            } else {
                (404, "application/json", "{}".to_string())
            }
        })
        .await;

        let client = GitHubClient::with_base_url(&base, Some("tok".into())).expect("client");
        let res = client
            .submit_test_report(
                "MOHCentral",
                "openmohaa",
                100,
                "someone_else",
                "reviewer",
                "deadbeef",
                TestVerdict::Passed,
                "Looks good",
            )
            .await
            .expect("submit");
        assert_eq!(res.event_used, "COMMENT");
        assert!(res.fallback_notice.is_some());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
