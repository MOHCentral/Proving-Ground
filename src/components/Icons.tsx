// SPDX-License-Identifier: GPL-3.0-only

export function ReticleIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 28 28"
      fill="none"
      aria-hidden="true"
      width="26"
      height="26"
    >
      <circle cx="14" cy="14" r="9" stroke="currentColor" strokeWidth="2.1" />
      <circle cx="14" cy="14" r="2.2" fill="currentColor" />
      <line x1="14" y1="2" x2="14" y2="7" stroke="currentColor" strokeWidth="2.1" />
      <line x1="14" y1="21" x2="14" y2="26" stroke="currentColor" strokeWidth="2.1" />
      <line x1="2" y1="14" x2="7" y2="14" stroke="currentColor" strokeWidth="2.1" />
      <line x1="21" y1="14" x2="26" y2="14" stroke="currentColor" strokeWidth="2.1" />
    </svg>
  );
}

export function MenuIcon() {
  return (
    <svg viewBox="0 0 20 20" width="16" height="16" fill="none" aria-hidden="true">
      <line x1="3" y1="5" x2="17" y2="5" stroke="currentColor" strokeWidth="1.8" />
      <line x1="3" y1="10" x2="17" y2="10" stroke="currentColor" strokeWidth="1.8" />
      <line x1="3" y1="15" x2="17" y2="15" stroke="currentColor" strokeWidth="1.8" />
    </svg>
  );
}

export function CloseIcon() {
  return (
    <svg viewBox="0 0 20 20" width="16" height="16" fill="none" aria-hidden="true">
      <line x1="5" y1="5" x2="15" y2="15" stroke="currentColor" strokeWidth="1.8" />
      <line x1="15" y1="5" x2="5" y2="15" stroke="currentColor" strokeWidth="1.8" />
    </svg>
  );
}
