// SPDX-License-Identifier: GPL-3.0-only

import { useEffect, useRef, useState } from "react";
import {
  importGhCli,
  loginWithPat,
  logoutGitHub,
  openExternalUrl,
  pollDeviceFlow,
  startDeviceFlow,
} from "../api/client";
import type { AuthenticatedUser, DeviceCodeResponse } from "../types";
import { CloseIcon } from "./Icons";

interface GitHubAuthModalProps {
  open: boolean;
  user: AuthenticatedUser | null;
  ghCliAvailable: boolean;
  oauthClientIdConfigured: boolean;
  defaultClientId: string;
  onClose: () => void;
  onAuthenticated: (user: AuthenticatedUser) => void;
  onLoggedOut: () => void;
}

type AuthTab = "gh" | "device" | "pat";

export function GitHubAuthModal({
  open,
  user,
  ghCliAvailable,
  oauthClientIdConfigured,
  defaultClientId,
  onClose,
  onAuthenticated,
  onLoggedOut,
}: GitHubAuthModalProps) {
  const [tab, setTab] = useState<AuthTab>(
    ghCliAvailable ? "gh" : oauthClientIdConfigured ? "device" : "pat",
  );
  const [pat, setPat] = useState("");
  const [clientId, setClientId] = useState(defaultClientId);
  const [device, setDevice] = useState<DeviceCodeResponse | null>(null);
  const [busy, setBusy] = useState(false);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const pollTimerRef = useRef<number | null>(null);

  useEffect(() => {
    setClientId(defaultClientId);
  }, [defaultClientId]);

  useEffect(() => {
    if (!open) {
      if (pollTimerRef.current !== null) {
        window.clearInterval(pollTimerRef.current);
        pollTimerRef.current = null;
      }
      setError(null);
      setStatusMsg(null);
      setDevice(null);
      return;
    }
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKey);
    return () => window.removeEventListener("keydown", handleKey);
  }, [open, onClose]);

  useEffect(() => {
    return () => {
      if (pollTimerRef.current !== null) {
        window.clearInterval(pollTimerRef.current);
      }
    };
  }, []);

  if (!open) {
    return null;
  }

  const handleGhImport = async () => {
    setBusy(true);
    setError(null);
    setStatusMsg("Importing token from gh CLI...");
    try {
      const authed = await importGhCli();
      onAuthenticated(authed);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
      setStatusMsg(null);
    }
  };

  const handlePatSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    setStatusMsg("Validating token with GitHub...");
    try {
      const authed = await loginWithPat(pat);
      setPat("");
      onAuthenticated(authed);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
      setStatusMsg(null);
    }
  };

  const handleStartDevice = async () => {
    setBusy(true);
    setError(null);
    setStatusMsg("Requesting GitHub device code...");
    try {
      const resp = await startDeviceFlow(clientId);
      setDevice(resp);
      setStatusMsg("Enter the code in your browser to finish linking.");
      await openExternalUrl(resp.verification_uri);

      if (pollTimerRef.current !== null) {
        window.clearInterval(pollTimerRef.current);
      }
      const intervalMs = Math.max(5, resp.interval) * 1000;
      pollTimerRef.current = window.setInterval(() => {
        void (async () => {
          try {
            const [poll, authed] = await pollDeviceFlow(resp.device_code, clientId);
            if (poll.status === "authorized" && authed) {
              if (pollTimerRef.current !== null) {
                window.clearInterval(pollTimerRef.current);
                pollTimerRef.current = null;
              }
              onAuthenticated(authed);
              onClose();
            } else if (poll.status === "expired") {
              if (pollTimerRef.current !== null) {
                window.clearInterval(pollTimerRef.current);
                pollTimerRef.current = null;
              }
              setDevice(null);
              setError("Device code expired. Start the flow again.");
            } else if (poll.status === "denied") {
              if (pollTimerRef.current !== null) {
                window.clearInterval(pollTimerRef.current);
                pollTimerRef.current = null;
              }
              setDevice(null);
              setError("Authorization was denied on GitHub.");
            }
          } catch (err) {
            if (pollTimerRef.current !== null) {
              window.clearInterval(pollTimerRef.current);
              pollTimerRef.current = null;
            }
            setError(err instanceof Error ? err.message : String(err));
          }
        })();
      }, intervalMs);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleLogout = async () => {
    setBusy(true);
    try {
      await logoutGitHub();
      onLoggedOut();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-labelledby="auth-modal-title"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
    >
      <div className="modal-card">
        <div className="modal-head">
          <h2 id="auth-modal-title">Link GitHub account</h2>
          <button type="button" className="btn btn-sm btn-ghost" aria-label="Close" onClick={onClose}>
            <CloseIcon />
          </button>
        </div>

        <div className="modal-body">
          {user && (
            <div className="notice notice-ok">
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <img src={user.avatar_url} alt="" className="avatar-img" width="24" height="24" />
                <span>
                  Signed in as <strong>@{user.login}</strong>
                </span>
              </div>
              <button type="button" className="btn btn-sm btn-danger" disabled={busy} onClick={() => void handleLogout()}>
                Sign out
              </button>
            </div>
          )}

          <p style={{ margin: 0, color: "var(--dim)", fontSize: 13.5 }}>
            Linking GitHub lets Proving Ground download private Actions artifacts and post test
            reports under your own handle. Tokens are stored in your operating system keychain.
          </p>

          <div className="tabs-bar" role="tablist" aria-label="GitHub sign-in methods">
            <button
              type="button"
              role="tab"
              className="tab-btn"
              aria-selected={tab === "gh"}
              onClick={() => setTab("gh")}
            >
              GitHub CLI
            </button>
            <button
              type="button"
              role="tab"
              className="tab-btn"
              aria-selected={tab === "device"}
              onClick={() => setTab("device")}
            >
              Device Flow
            </button>
            <button
              type="button"
              role="tab"
              className="tab-btn"
              aria-selected={tab === "pat"}
              onClick={() => setTab("pat")}
            >
              Personal Token
            </button>
          </div>

          {tab === "gh" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              <p style={{ margin: 0, fontSize: 13.5 }}>
                {ghCliAvailable
                  ? "GitHub CLI (gh) was detected on PATH. Import your active login token in one click."
                  : "GitHub CLI (gh) was not detected on PATH. Install it and run gh auth login, or use Device Flow / Personal Token."}
              </p>
              <div>
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busy || !ghCliAvailable}
                  onClick={() => void handleGhImport()}
                >
                  Import token from gh CLI
                </button>
              </div>
            </div>
          )}

          {tab === "device" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              <div className="field">
                <label htmlFor="oauth-client-id" className="field-label">
                  GitHub OAuth App Client ID
                </label>
                <input
                  id="oauth-client-id"
                  type="text"
                  className="input mono"
                  value={clientId}
                  onChange={(e) => setClientId(e.target.value)}
                  placeholder="Ov23li..."
                />
              </div>

              {device ? (
                <div className="device-code-box">
                  <div>
                    <div style={{ fontSize: 12, color: "var(--dim)" }}>One-time code</div>
                    <div className="device-code-value">{device.user_code}</div>
                  </div>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void openExternalUrl(device.verification_uri)}
                  >
                    Open GitHub page
                  </button>
                </div>
              ) : (
                <div>
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={busy || !clientId.trim()}
                    onClick={() => void handleStartDevice()}
                  >
                    Start browser sign-in
                  </button>
                </div>
              )}
            </div>
          )}

          {tab === "pat" && (
            <form onSubmit={(e) => void handlePatSubmit(e)} style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              <div style={{ fontSize: 13, color: "var(--dim)" }}>
                Create a classic token with <code>public_repo</code> and <code>read:user</code>{" "}
                scopes.{" "}
                <button
                  type="button"
                  className="btn btn-sm btn-ghost"
                  onClick={() =>
                    void openExternalUrl(
                      "https://github.com/settings/tokens/new?description=MOHCentral+Proving+Ground&scopes=public_repo,read:user",
                    )
                  }
                >
                  Open GitHub token page
                </button>
              </div>
              <div className="field">
                <label htmlFor="pat-input" className="field-label">
                  Personal access token
                </label>
                <input
                  id="pat-input"
                  type="password"
                  className="input mono"
                  value={pat}
                  onChange={(e) => setPat(e.target.value)}
                  placeholder="ghp_..."
                  autoComplete="off"
                />
              </div>
              <div>
                <button type="submit" className="btn btn-primary" disabled={busy || !pat.trim()}>
                  Validate and save token
                </button>
              </div>
            </form>
          )}

          {statusMsg && (
            <div className="notice" role="status">
              <span>{statusMsg}</span>
            </div>
          )}
          {error && (
            <div className="notice notice-bad" role="alert">
              <span>{error}</span>
            </div>
          )}
        </div>

        <div className="modal-foot">
          <button type="button" className="btn" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
