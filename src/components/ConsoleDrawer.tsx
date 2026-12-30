// SPDX-License-Identifier: GPL-3.0-only

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { openServerLog } from "../api/client";
import type { LogEvent } from "../types";

interface ConsoleDrawerProps {
  remoteLaunch: number;
  remoteStarting: boolean;
  logs: LogEvent[];
  serverRunning: boolean;
  onClearLogs: () => void;
  onSendCommand: (command: string) => Promise<void>;
}

type LogFilter = "all" | "build" | "server" | "client";

export function ConsoleDrawer({
  remoteLaunch,
  remoteStarting,
  logs,
  serverRunning,
  onClearLogs,
  onSendCommand,
}: ConsoleDrawerProps) {
  const [expanded, setExpanded] = useState(true);
  const [filter, setFilter] = useState<LogFilter>("all");
  // Freeze the current lines while reading, even if the live buffer rolls over.
  const [paused, setPaused] = useState<LogEvent[] | null>(null);
  const autoScroll = paused === null;
  const [search, setSearch] = useState("");
  const [logError, setLogError] = useState<string | null>(null);
  const [command, setCommand] = useState("");
  const [history, setHistory] = useState<string[]>([]);
  const [historyIdx, setHistoryIdx] = useState<number | null>(null);
  const [cmdError, setCmdError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const outputRef = useRef<HTMLDivElement>(null);

  function showServer() {
    setExpanded(true);
    setFilter("server");
    setPaused(null);
    setSearch("");
    setLogError(null);
    setCmdError(null);
  }

  useEffect(() => {
    if (remoteLaunch > 0) showServer();
  }, [remoteLaunch]);

  const lines = paused ?? logs;
  const visibleLogs = useMemo(() => {
    const needle = search.trim().toLowerCase();
    return lines.filter((entry) => (filter === "all" || entry.source === filter)
      && (!needle || entry.line.toLowerCase().includes(needle)));
  }, [lines, filter, search]);

  useLayoutEffect(() => {
    const output = outputRef.current;
    if (expanded && autoScroll && output) output.scrollTop = output.scrollHeight;
  }, [visibleLogs, expanded, autoScroll]);

  async function handleOpenLog() {
    setLogError(null);
    try {
      await openServerLog();
    } catch (error) {
      setLogError(String(error));
    }
  }

  const handleCopy = async () => {
    const text = visibleLogs.map((l) => `[${l.source}] ${l.line}`).join("\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  };

  const handleSubmitCmd = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = command.trim();
    if (!trimmed) {
      return;
    }
    setCmdError(null);
    if (filter === "build" || filter === "client") {
      setFilter("server");
    }
    try {
      await onSendCommand(trimmed);
      setHistory((prev) => {
        const deduped = prev[prev.length - 1] === trimmed ? prev : [...prev, trimmed];
        return deduped.length > 50 ? deduped.slice(deduped.length - 50) : deduped;
      });
      setHistoryIdx(null);
      setCommand("");
    } catch (err) {
      setCmdError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCmdKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowUp") {
      if (history.length === 0) {
        return;
      }
      e.preventDefault();
      const nextIdx = historyIdx === null ? history.length - 1 : Math.max(0, historyIdx - 1);
      setHistoryIdx(nextIdx);
      setCommand(history[nextIdx]);
    } else if (e.key === "ArrowDown") {
      if (historyIdx === null) {
        return;
      }
      e.preventDefault();
      const nextIdx = historyIdx + 1;
      if (nextIdx >= history.length) {
        setHistoryIdx(null);
        setCommand("");
      } else {
        setHistoryIdx(nextIdx);
        setCommand(history[nextIdx]);
      }
    }
  };

  return (
    <section className="console-drawer" aria-label="Console output">
      <div className="console-header">
        <div className="console-tabs" role="group" aria-label="Console source filter">
          <button
            type="button"
            className="console-tab"
            aria-expanded={expanded}
            onClick={() => setExpanded((prev) => !prev)}
          >
            {expanded ? "Hide console" : "Show console"} ({logs.length})
          </button>
          {(["all", "build", "server", "client"] as const).map((src) => (
            <button
              key={src}
              type="button"
              className="console-tab"
              aria-pressed={filter === src}
              onClick={() => {
                setFilter(src);
                setPaused(null);
                setSearch("");
                setExpanded(true);
              }}
            >
              {src === "all"
                ? "All"
                : src === "build"
                  ? "Build"
                  : src === "server"
                    ? "Server"
                    : "Client"}
            </button>
          ))}
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
          <input type="search" className="input console-search" aria-label="Filter console lines"
            placeholder="Filter lines" value={search} onChange={(e) => setSearch(e.target.value)} />
          <button type="button" className="btn btn-sm" onClick={() => void handleOpenLog()}
            title="Open the latest server log on this computer">Open log</button>
          <button
            type="button"
            className="btn btn-sm btn-ghost"
            aria-pressed={autoScroll}
            onClick={() => setPaused(autoScroll ? logs : null)}
          >
            {autoScroll ? "Pause scroll" : "Resume scroll"}
          </button>
          <button
            type="button"
            className="btn btn-sm btn-ghost"
            disabled={visibleLogs.length === 0}
            onClick={() => void handleCopy()}
          >
            {copied ? "Copied" : "Copy"}
          </button>
          <button
            type="button"
            className="btn btn-sm btn-ghost"
            disabled={logs.length === 0}
            onClick={() => { setPaused(null); setSearch(""); onClearLogs(); }}
          >
            Clear
          </button>
        </div>
      </div>

      {logError && <div className="notice notice-bad" role="alert">{logError}</div>}
      {expanded && (
        <>
          <div
            ref={outputRef}
            className="console-output"
            role="log"
            tabIndex={0}
            onScroll={({ currentTarget: el }) => {
              const bottom = el.scrollHeight - el.clientHeight - el.scrollTop <= 2;
              if (!bottom && autoScroll) setPaused(logs);
              if (bottom && !autoScroll && el.scrollHeight > el.clientHeight) setPaused(null);
            }}
            aria-live="off"
            aria-label="Streamed build, server, and client output"
          >
            {visibleLogs.length === 0 && !remoteStarting ? (
              <span style={{ color: "var(--faint)" }}>
                {search ? "No matching lines." : paused ? "Scroll paused. Resume to see new output." : "No output yet. Start a build or session to stream logs here."}
              </span>
            ) : (
              visibleLogs.map((entry, idx) => (
                <div key={`${entry.source}-${idx}`} className="log-line">
                  <span className={`log-src log-src-${entry.source}`}>{entry.source}</span>
                  <span>{entry.line}</span>
                </div>
              ))
            )}
            {remoteStarting && filter === "build" && (
              <button type="button" className="btn btn-sm" onClick={showServer}>
                Local build complete. View Linux progress in Server
              </button>
            )}
          </div>

          {cmdError && (
            <div className="notice notice-bad" role="alert" style={{ margin: "6px 14px" }}>
              <span>{cmdError}</span>
            </div>
          )}

          <form className="console-cmd-form" onSubmit={(e) => void handleSubmitCmd(e)}>
            <label htmlFor="server-command-input" className="sr-only">
              Dedicated server console command
            </label>
            <input
              id="server-command-input"
              type="text"
              className="input mono"
              disabled={!serverRunning}
              value={command}
              onChange={(e) => {
                setCommand(e.target.value);
                setHistoryIdx(null);
              }}
              onKeyDown={handleCmdKeyDown}
              placeholder={
                serverRunning
                  ? "Send server command (for example: status, map dm/mohdm1)"
                  : remoteStarting ? "Commands available when the Linux server is ready"
                  : "Start a dedicated server to send console commands"
              }
            />
            <button type="submit" className="btn btn-sm" disabled={!serverRunning || !command.trim()}>
              Send
            </button>
          </form>
        </>
      )}
    </section>
  );
}
