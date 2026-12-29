// SPDX-License-Identifier: GPL-3.0-only

import { useEffect, useState } from "react";
import {
  clearPrCache,
  detectAssetsPath,
  inspectAssetsPath,
  pickFolder,
} from "../api/client";
import {
  TARGET_GAME_OPTIONS,
  type AppSettings,
  type AssetsInspection,
  type TargetGame,
} from "../types";
import { CloseIcon } from "./Icons";

interface SettingsModalProps {
  open: boolean;
  settings: AppSettings;
  assets: AssetsInspection | null;
  onClose: () => void;
  onSave: (settings: AppSettings) => Promise<void>;
  onCacheCleared: () => void;
}

export function SettingsModal({
  open,
  settings,
  assets,
  onClose,
  onSave,
  onCacheCleared,
}: SettingsModalProps) {
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [inspection, setInspection] = useState<AssetsInspection | null>(assets);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setDraft(settings);
      setInspection(assets);
      setStatus(null);
      setError(null);
    }
  }, [open, settings, assets]);

  useEffect(() => {
    if (!open) {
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

  if (!open) {
    return null;
  }

  const handleBrowseAssets = async () => {
    try {
      const selected = await pickFolder("Select MOHAA assets folder (parent of main/)");
      if (selected) {
        setDraft((prev) => ({ ...prev, mohaa_assets_dir: selected }));
        const info = await inspectAssetsPath(selected);
        setInspection(info);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleAutoDetect = async () => {
    try {
      const found = await detectAssetsPath();
      if (found) {
        setDraft((prev) => ({ ...prev, mohaa_assets_dir: found }));
        setInspection(await inspectAssetsPath(found));
        setStatus(`Detected game data at ${found}`);
      } else {
        setStatus("No MOHAA folder found in standard locations. Pick it manually.");
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleBrowseCache = async () => {
    try {
      const selected = await pickFolder("Select cache directory for PR builds");
      if (selected) {
        setDraft((prev) => ({ ...prev, cache_dir: selected }));
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleClearCache = async () => {
    setError(null);
    try {
      await clearPrCache();
      onCacheCleared();
      setStatus("Cleared downloaded artifacts, local builds, and test sandboxes.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await onSave(draft);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-modal-title"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
    >
      <form className="modal-card" onSubmit={(e) => void handleSubmit(e)}>
        <div className="modal-head">
          <h2 id="settings-modal-title">Settings</h2>
          <button type="button" className="btn btn-sm btn-ghost" aria-label="Close" onClick={onClose}>
            <CloseIcon />
          </button>
        </div>

        <div className="modal-body">
          <div className="field">
            <label htmlFor="settings-assets" className="field-label">
              MOHAA assets folder (parent of main/, mainta/, maintt/)
            </label>
            <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
              <input
                id="settings-assets"
                type="text"
                className="input mono"
                style={{ flex: 1, minWidth: 200 }}
                value={draft.mohaa_assets_dir}
                onChange={(e) => setDraft((prev) => ({ ...prev, mohaa_assets_dir: e.target.value }))}
                placeholder="/path/to/mohaa"
              />
              <button type="button" className="btn btn-sm" onClick={() => void handleBrowseAssets()}>
                Browse
              </button>
              <button type="button" className="btn btn-sm" onClick={() => void handleAutoDetect()}>
                Auto-detect
              </button>
            </div>
            {inspection && (
              <span
                style={{
                  fontSize: 12,
                  color: inspection.valid ? "var(--ok-text)" : "var(--warn-text)",
                }}
              >
                {inspection.message}
              </span>
            )}
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
            <div className="field">
              <label htmlFor="settings-owner" className="field-label">
                Repository owner
              </label>
              <input
                id="settings-owner"
                type="text"
                className="input mono"
                value={draft.repo_owner}
                onChange={(e) => setDraft((prev) => ({ ...prev, repo_owner: e.target.value }))}
              />
            </div>
            <div className="field">
              <label htmlFor="settings-repo" className="field-label">
                Repository name
              </label>
              <input
                id="settings-repo"
                type="text"
                className="input mono"
                value={draft.repo_name}
                onChange={(e) => setDraft((prev) => ({ ...prev, repo_name: e.target.value }))}
              />
            </div>
          </div>

          <div className="field">
            <label htmlFor="settings-cache" className="field-label">
              Cache directory (artifacts, local builds, sandboxes)
            </label>
            <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
              <input
                id="settings-cache"
                type="text"
                className="input mono"
                style={{ flex: 1, minWidth: 200 }}
                value={draft.cache_dir}
                onChange={(e) => setDraft((prev) => ({ ...prev, cache_dir: e.target.value }))}
              />
              <button type="button" className="btn btn-sm" onClick={() => void handleBrowseCache()}>
                Browse
              </button>
              <button type="button" className="btn btn-sm btn-danger" onClick={() => void handleClearCache()}>
                Clear cache
              </button>
            </div>
          </div>

          <div className="field">
            <label htmlFor="settings-local-repo" className="field-label">
              Optional local OpenMoHAA git clone (speeds up Local Build)
            </label>
            <input
              id="settings-local-repo"
              type="text"
              className="input mono"
              value={draft.local_repo_override}
              onChange={(e) =>
                setDraft((prev) => ({ ...prev, local_repo_override: e.target.value }))
              }
              placeholder="Leave blank to manage an isolated mirror automatically"
            />
          </div>

          <div className="field">
            <label htmlFor="settings-client-id" className="field-label">
              GitHub OAuth App Client ID (for Device Flow)
            </label>
            <input
              id="settings-client-id"
              type="text"
              className="input mono"
              value={draft.github_client_id}
              onChange={(e) => setDraft((prev) => ({ ...prev, github_client_id: e.target.value }))}
              placeholder="Optional when using gh CLI or Personal Token"
            />
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
            <div className="field">
              <label htmlFor="settings-default-game" className="field-label">
                Default game
              </label>
              <select
                id="settings-default-game"
                className="select"
                value={draft.default_target_game}
                onChange={(e) =>
                  setDraft((prev) => ({
                    ...prev,
                    default_target_game: e.target.value as TargetGame,
                  }))
                }
              >
                {TARGET_GAME_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </div>
            <div className="field">
              <label htmlFor="settings-default-map" className="field-label">
                Default map
              </label>
              <input
                id="settings-default-map"
                type="text"
                className="input mono"
                value={draft.default_map}
                onChange={(e) => setDraft((prev) => ({ ...prev, default_map: e.target.value }))}
              />
            </div>
          </div>

          <div className="deck-flags">
            <label className="checkbox-label">
              <input
                type="checkbox"
                checked={draft.default_no_sound}
                onChange={(e) =>
                  setDraft((prev) => ({ ...prev, default_no_sound: e.target.checked }))
                }
              />
              <span>Default: no sound</span>
            </label>
            <label className="checkbox-label">
              <input
                type="checkbox"
                checked={draft.default_start_minimized}
                onChange={(e) =>
                  setDraft((prev) => ({ ...prev, default_start_minimized: e.target.checked }))
                }
              />
              <span>Default: start minimized</span>
            </label>
            <label className="checkbox-label">
              <input
                type="checkbox"
                checked={draft.default_server_only_build}
                onChange={(e) =>
                  setDraft((prev) => ({ ...prev, default_server_only_build: e.target.checked }))
                }
              />
              <span>Default: build server binaries only</span>
            </label>
          </div>

          <div className="field">
            <label htmlFor="settings-server-cvars" className="field-label">
              Extra server launch arguments
            </label>
            <input
              id="settings-server-cvars"
              type="text"
              className="input mono"
              value={draft.extra_server_cvars}
              onChange={(e) => setDraft((prev) => ({ ...prev, extra_server_cvars: e.target.value }))}
              placeholder="+set timelimit 20"
            />
          </div>

          <div className="field">
            <label htmlFor="settings-client-cvars" className="field-label">
              Extra client launch arguments
            </label>
            <input
              id="settings-client-cvars"
              type="text"
              className="input mono"
              value={draft.extra_client_cvars}
              onChange={(e) => setDraft((prev) => ({ ...prev, extra_client_cvars: e.target.value }))}
              placeholder="+set cg_chat 1"
            />
          </div>

          {status && (
            <div className="notice notice-ok" role="status">
              <span>{status}</span>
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
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={saving}>
            {saving ? "Saving" : "Save settings"}
          </button>
        </div>
      </form>
    </div>
  );
}
