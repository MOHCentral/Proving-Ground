// SPDX-License-Identifier: GPL-3.0-only

import type { AssetsInspection, AuthenticatedUser, ThemeMode } from "../types";
import { MenuIcon, ReticleIcon } from "./Icons";

interface TopBarProps {
  repoLabel: string;
  theme: ThemeMode;
  assets: AssetsInspection | null;
  user: AuthenticatedUser | null;
  mobileDrawerOpen: boolean;
  onToggleMobileDrawer: () => void;
  onToggleTheme: () => void;
  onOpenAuth: () => void;
  onOpenSettings: () => void;
}

export function TopBar({
  repoLabel,
  theme,
  assets,
  user,
  mobileDrawerOpen,
  onToggleMobileDrawer,
  onToggleTheme,
  onOpenAuth,
  onOpenSettings,
}: TopBarProps) {
  return (
    <header className="topbar">
      <div className="topbar-left">
        <button
          type="button"
          className="btn btn-sm mobile-drawer-btn"
          aria-expanded={mobileDrawerOpen}
          aria-controls="pr-queue-sidebar"
          aria-label={mobileDrawerOpen ? "Close PR queue" : "Open PR queue"}
          onClick={onToggleMobileDrawer}
        >
          <MenuIcon />
          <span>PR Queue</span>
        </button>

        <div className="brand-mark">
          <ReticleIcon className="brand-icon" />
          <span className="brand-title">Proving Ground</span>
          <span className="brand-repo">{repoLabel}</span>
        </div>
      </div>

      <div className="topbar-actions">
        <button
          type="button"
          className={`btn btn-sm ${assets?.valid ? "btn-ghost" : "btn-danger"}`}
          onClick={onOpenSettings}
          title={assets?.message || "Configure MOHAA assets folder"}
        >
          <span>{assets?.valid ? "Assets ready" : "Set assets folder"}</span>
        </button>

        <button
          type="button"
          className="btn btn-sm"
          onClick={onToggleTheme}
          aria-label={theme === "dark" ? "Switch to light theme" : "Switch to dark theme"}
        >
          {theme === "dark" ? "Light theme" : "Dark theme"}
        </button>

        <button type="button" className="btn btn-sm" onClick={onOpenSettings}>
          Settings
        </button>

        <button
          type="button"
          className={`btn btn-sm ${user ? "" : "btn-primary"}`}
          onClick={onOpenAuth}
        >
          {user ? (
            <>
              <img
                src={user.avatar_url}
                alt=""
                className="avatar-img"
                width="20"
                height="20"
              />
              <span>@{user.login}</span>
            </>
          ) : (
            <span>Link GitHub</span>
          )}
        </button>
      </div>
    </header>
  );
}
