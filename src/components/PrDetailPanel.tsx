// SPDX-License-Identifier: GPL-3.0-only

import { useMemo, useState } from "react";
import { openExternalUrl } from "../api/client";
import { formatRelativeDate, formatShortSha, renderSafeMarkdown } from "../lib/markdown";
import {
  LAUNCH_MODE_OPTIONS,
  TARGET_GAME_OPTIONS,
  type AuthenticatedUser,
  type CachedBuildInfo,
  type HostPlatform,
  type PrDetail,
  type SubmittedReport,
  type TestVerdict,
} from "../types";
import type { LaunchConfigState } from "./LaunchDeck";

export type DetailTab = "description" | "files" | "reports" | "signoff";

interface PrDetailPanelProps {
  detail: PrDetail;
  host: HostPlatform;
  user: AuthenticatedUser | null;
  cachedBuild: CachedBuildInfo | null;
  launchConfig: LaunchConfigState;
  activeTab: DetailTab;
  onChangeTab: (tab: DetailTab) => void;
  hasRemoteLogs: boolean;
  onSubmitReport: (input: {
    verdict: TestVerdict;
    notes: string;
    includeLogExcerpt: boolean;
  }) => Promise<SubmittedReport>;
  onOpenAuth: () => void;
}

export function PrDetailPanel({
  detail,
  host,
  user,
  cachedBuild,
  launchConfig,
  activeTab,
  onChangeTab,
  hasRemoteLogs,
  onSubmitReport,
  onOpenAuth,
}: PrDetailPanelProps) {
  const [verdict, setVerdict] = useState<TestVerdict>("passed");
  const [notes, setNotes] = useState("");
  const [includeLog, setIncludeLog] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [submitted, setSubmitted] = useState<SubmittedReport | null>(null);

  const sanitizedBody = useMemo(() => renderSafeMarkdown(detail.body), [detail.body]);
  const isOwnPr =
    user !== null && user.login.toLowerCase() === detail.summary.author_login.toLowerCase();

  const gameLabel =
    TARGET_GAME_OPTIONS.find((g) => g.value === launchConfig.targetGame)?.label ??
    launchConfig.targetGame;
  const modeLabel =
    LAUNCH_MODE_OPTIONS.find((m) => m.value === launchConfig.mode)?.label ?? launchConfig.mode;

  const handleLinkClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const anchor = (e.target as HTMLElement).closest("a");
    if (!anchor) {
      return;
    }
    const href = anchor.getAttribute("href");
    if (href && (href.startsWith("https://") || href.startsWith("http://"))) {
      e.preventDefault();
      void openExternalUrl(href);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitError(null);
    setSubmitted(null);
    setSubmitting(true);
    try {
      const result = await onSubmitReport({
        verdict,
        notes,
        includeLogExcerpt: includeLog,
      });
      setSubmitted(result);
    } catch (err) {
      setSubmitError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <div className="tabs-bar" role="tablist" aria-label="Pull request details">
        <button
          type="button"
          role="tab"
          className="tab-btn"
          aria-selected={activeTab === "description"}
          onClick={() => onChangeTab("description")}
        >
          Description
        </button>
        <button
          type="button"
          role="tab"
          className="tab-btn"
          aria-selected={activeTab === "files"}
          onClick={() => onChangeTab("files")}
        >
          Changed files ({detail.changed_files.length})
        </button>
        <button
          type="button"
          role="tab"
          className="tab-btn"
          aria-selected={activeTab === "reports"}
          onClick={() => onChangeTab("reports")}
        >
          Test reports ({detail.reports.length})
        </button>
        <button
          type="button"
          role="tab"
          className="tab-btn"
          aria-selected={activeTab === "signoff"}
          onClick={() => onChangeTab("signoff")}
        >
          QA Sign-off
        </button>
      </div>

      {activeTab === "description" && (
        <div className="tab-panel" role="tabpanel" aria-label="Description">
          {sanitizedBody ? (
            <div
              className="markdown-body"
              onClick={handleLinkClick}
              dangerouslySetInnerHTML={{ __html: sanitizedBody }}
            />
          ) : (
            <div className="state-box">
              <h3>No description provided</h3>
              <p>
                This pull request does not include a description body. Check the Changed files tab
                or open the PR on GitHub for more context.
              </p>
            </div>
          )}
        </div>
      )}

      {activeTab === "files" && (
        <div className="tab-panel" role="tabpanel" aria-label="Changed files">
          {detail.changed_files.length === 0 ? (
            <div className="state-box">
              <h3>No file changes returned</h3>
              <p>GitHub did not return modified files for this pull request.</p>
            </div>
          ) : (
            <div className="table-scroll" role="region" aria-label="Changed files table" tabIndex={0}>
              <table className="data-table">
                <thead>
                  <tr>
                    <th>File</th>
                    <th>Status</th>
                    <th>Added</th>
                    <th>Removed</th>
                  </tr>
                </thead>
                <tbody>
                  {detail.changed_files.map((file) => (
                    <tr key={file.filename}>
                      <td className="mono">{file.filename}</td>
                      <td>{file.status}</td>
                      <td className="stat-add tabular">+{file.additions}</td>
                      <td className="stat-del tabular">-{file.deletions}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      )}

      {activeTab === "reports" && (
        <div className="tab-panel" role="tabpanel" aria-label="Test reports">
          {detail.reports.length === 0 ? (
            <div className="state-box">
              <h3>No Proving Ground reports yet</h3>
              <p>
                Be the first tester to record a result for commit{" "}
                <span className="mono">{formatShortSha(detail.summary.head_sha)}</span>. Open the
                QA Sign-off tab after testing.
              </p>
            </div>
          ) : (
            <div className="reports-list">
              {detail.reports.map((report, idx) => (
                <article
                  key={`${report.html_url}-${idx}`}
                  className="report-card"
                >
                  <div className="report-card-head">
                    <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                      <img
                        src={report.avatar_url}
                        alt=""
                        className="avatar-img"
                        width="20"
                        height="20"
                      />
                      <strong>@{report.author}</strong>
                      <span
                        className={`chip ${
                          report.metadata.status === "passed"
                            ? "chip-ok"
                            : report.metadata.status === "failed"
                              ? "chip-bad"
                              : "chip-brass"
                        }`}
                      >
                        {report.metadata.status === "passed"
                          ? "PASS"
                          : report.metadata.status === "failed"
                            ? "ISSUE FOUND"
                            : "NOTES"}
                      </span>
                      <span
                        className={`chip ${report.is_current_sha ? "chip-ok" : "chip-warn"}`}
                      >
                        {report.is_current_sha ? "Current commit" : "Outdated SHA"}
                      </span>
                    </div>
                    <button
                      type="button"
                      className="btn btn-sm btn-ghost"
                      onClick={() => void openExternalUrl(report.html_url)}
                    >
                      View on GitHub
                    </button>
                  </div>

                  <div className="report-meta">
                    <span className="mono">{formatShortSha(report.metadata.sha)}</span>
                    <span>
                      {report.metadata.os} ({report.metadata.arch})
                    </span>
                    <span>{report.metadata.game}</span>
                    <span className="mono">{report.metadata.map}</span>
                    <span>{report.metadata.build_source}</span>
                    <span>{formatRelativeDate(report.submitted_at)}</span>
                  </div>

                  {report.notes_excerpt && <p className="report-notes">{report.notes_excerpt}</p>}
                </article>
              ))}
            </div>
          )}
        </div>
      )}

      {activeTab === "signoff" && (
        <div className="tab-panel" role="tabpanel" aria-label="QA Sign-off">
          <form className="review-form" onSubmit={(e) => void handleSubmit(e)}>
            <div className="context-strip">
              <span>
                Commit: <strong className="mono">{formatShortSha(detail.summary.head_sha)}</strong>
              </span>
              <span>
                Platform:{" "}
                <strong className="mono">
                  {host.os}/{host.arch}
                </strong>
              </span>
              <span>
                Game: <strong>{gameLabel}</strong>
              </span>
              <span>
                Map: <strong className="mono">{launchConfig.map || "dm/mohdm1"}</strong>
              </span>
              <span>
                Mode: <strong>{modeLabel}</strong>
              </span>
              <span>
                Build:{" "}
                <strong>
                  {cachedBuild ? cachedBuild.source : "not recorded"}
                </strong>
              </span>
            </div>

            {!user && (
              <div className="notice notice-warn">
                <span>Link your GitHub account to post a test report under your username.</span>
                <button type="button" className="btn btn-sm btn-primary" onClick={onOpenAuth}>
                  Link GitHub
                </button>
              </div>
            )}

            {isOwnPr && verdict !== "comment" && (
              <div className="notice notice-warn">
                <span>
                  This is your own pull request. GitHub restricts self-approvals, so Proving Ground
                  will submit this report as a COMMENT review while keeping the PASS/ISSUE marker.
                </span>
              </div>
            )}

            <div className="verdict-row" role="group" aria-label="Test result">
              <button
                type="button"
                className="verdict-btn verdict-pass"
                aria-pressed={verdict === "passed"}
                onClick={() => setVerdict("passed")}
              >
                <strong>Tested OK (Pass)</strong>
                <span>Submits an APPROVE review (or COMMENT on own PR)</span>
              </button>
              <button
                type="button"
                className="verdict-btn verdict-fail"
                aria-pressed={verdict === "failed"}
                onClick={() => setVerdict("failed")}
              >
                <strong>Found issue</strong>
                <span>Submits REQUEST_CHANGES (or COMMENT on own PR)</span>
              </button>
              <button
                type="button"
                className="verdict-btn verdict-comment"
                aria-pressed={verdict === "comment"}
                onClick={() => setVerdict("comment")}
              >
                <strong>Notes only</strong>
                <span>Submits a COMMENT review with your observations</span>
              </button>
            </div>

            <div className="field">
              <label htmlFor="review-notes" className="field-label">
                Tester notes (what you checked, steps, or issues observed)
              </label>
              <textarea
                id="review-notes"
                className="textarea"
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
                placeholder="Describe what you tested on this commit..."
              />
            </div>

            {hasRemoteLogs ? (
              <p>Remote console logs stay local because they can include SSH and server details.</p>
            ) : (
              <label className="checkbox-label">
                <input
                  type="checkbox"
                  checked={includeLog}
                  onChange={(e) => setIncludeLog(e.target.checked)}
                />
                <span>Include last 40 console log lines in a collapsible details block</span>
              </label>
            )}

            {submitError && (
              <div className="notice notice-bad" role="alert">
                <span>{submitError}</span>
              </div>
            )}

            {submitted && (
              <div className="notice notice-ok" role="status">
                <span>
                  Report submitted as {submitted.event_used}.
                  {submitted.fallback_notice ? ` ${submitted.fallback_notice}` : ""}
                </span>
                {submitted.html_url && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void openExternalUrl(submitted.html_url)}
                  >
                    Open review on GitHub
                  </button>
                )}
              </div>
            )}

            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
              <button
                type="submit"
                className={`btn ${
                  verdict === "passed"
                    ? "btn-ok"
                    : verdict === "failed"
                      ? "btn-danger"
                      : "btn-primary"
                }`}
                disabled={submitting || !user}
              >
                {submitting ? "Submitting" : "Submit report to GitHub"}
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
}
