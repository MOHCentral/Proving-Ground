// SPDX-License-Identifier: GPL-3.0-only

import { useMemo } from "react";
import { formatShortSha } from "../lib/markdown";
import type { PrSummary } from "../types";
import { CloseIcon } from "./Icons";

interface PrListSidebarProps {
  prs: PrSummary[];
  loading: boolean;
  error: string | null;
  prState: "open" | "closed" | "all";
  search: string;
  hideDrafts: boolean;
  selectedPrNumber: number | null;
  mobileOpen: boolean;
  onChangeState: (state: "open" | "closed" | "all") => void;
  onChangeSearch: (value: string) => void;
  onToggleHideDrafts: () => void;
  onRefresh: () => void;
  onSelectPr: (pr: PrSummary) => void;
  onCloseMobile: () => void;
}

export function PrListSidebar({
  prs,
  loading,
  error,
  prState,
  search,
  hideDrafts,
  selectedPrNumber,
  mobileOpen,
  onChangeState,
  onChangeSearch,
  onToggleHideDrafts,
  onRefresh,
  onSelectPr,
  onCloseMobile,
}: PrListSidebarProps) {
  const filtered = useMemo(() => {
    const query = search.trim().toLowerCase();
    return prs.filter((pr) => {
      if (hideDrafts && pr.draft) {
        return false;
      }
      if (!query) {
        return true;
      }
      return (
        String(pr.number).includes(query) ||
        pr.title.toLowerCase().includes(query) ||
        pr.author_login.toLowerCase().includes(query) ||
        pr.head_ref.toLowerCase().includes(query)
      );
    });
  }, [prs, search, hideDrafts]);

  return (
    <>
      <div
        className={`drawer-backdrop ${mobileOpen ? "open" : ""}`}
        aria-hidden="true"
        onClick={onCloseMobile}
      />
      <aside
        id="pr-queue-sidebar"
        aria-label="Pull request queue"
        className={`pr-sidebar ${mobileOpen ? "open" : ""}`}
      >
        <div className="sidebar-controls">
          <div className="sidebar-row">
            <label htmlFor="pr-search-input" className="sr-only">
              Search pull requests
            </label>
            <input
              id="pr-search-input"
              type="search"
              className="input"
              placeholder="Filter by #number, title, author, branch"
              value={search}
              onChange={(e) => onChangeSearch(e.target.value)}
            />
            {mobileOpen && (
              <button
                type="button"
                className="btn btn-sm"
                aria-label="Close PR queue"
                onClick={onCloseMobile}
              >
                <CloseIcon />
              </button>
            )}
          </div>

          <div className="sidebar-row">
            <div className="filter-group" role="group" aria-label="Pull request state">
              {(["open", "closed", "all"] as const).map((state) => (
                <button
                  key={state}
                  type="button"
                  className="filter-btn"
                  aria-pressed={prState === state}
                  onClick={() => onChangeState(state)}
                >
                  {state === "open" ? "Open" : state === "closed" ? "Closed" : "All"}
                </button>
              ))}
            </div>
            <button
              type="button"
              className="btn btn-sm"
              onClick={onRefresh}
              disabled={loading}
            >
              {loading ? "Loading" : "Refresh"}
            </button>
          </div>

          <label className="checkbox-label">
            <input
              type="checkbox"
              checked={hideDrafts}
              onChange={onToggleHideDrafts}
            />
            <span>Hide draft pull requests</span>
          </label>
        </div>

        {loading && prs.length === 0 ? (
          <div className="state-box" role="status">
            <h3>Loading pull requests</h3>
            <p>Fetching pull requests from GitHub.</p>
          </div>
        ) : error ? (
          <div className="state-box" role="alert">
            <h3>Could not load pull requests</h3>
            <p>{error}</p>
            <button type="button" className="btn btn-sm" onClick={onRefresh}>
              Try again
            </button>
          </div>
        ) : filtered.length === 0 ? (
          <div className="state-box">
            <h3>No matching pull requests</h3>
            <p>
              {prs.length === 0
                ? "This repository returned no pull requests for the selected filter."
                : "Adjust your search or draft filter to view available pull requests."}
            </p>
          </div>
        ) : (
          <ul className="pr-list">
            {filtered.map((pr) => {
              const isSelected = pr.number === selectedPrNumber;
              return (
                <li key={pr.number}>
                  <button
                    type="button"
                    className="pr-row-btn"
                    aria-current={isSelected ? "true" : undefined}
                    onClick={() => onSelectPr(pr)}
                  >
                    <div className="pr-row-head">
                      <span className="pr-number tabular">#{pr.number}</span>
                      <span>
                        {pr.draft ? "Draft" : pr.state === "closed" ? "Closed" : "Ready"}
                      </span>
                    </div>
                    <div className="pr-row-title">{pr.title}</div>
                    <div className="pr-row-meta">
                      <span>@{pr.author_login}</span>
                      <span className="pr-branch" title={pr.head_ref}>
                        {pr.head_ref}
                      </span>
                      <span className="mono">{formatShortSha(pr.head_sha)}</span>
                    </div>
                  </button>
                </li>
              );
            })}
          </ul>
        )}

        <div className="sidebar-footer tabular">
          <span>
            {filtered.length} shown ({prs.length} loaded)
          </span>
          <span>Sorted by updated</span>
        </div>
      </aside>
    </>
  );
}
