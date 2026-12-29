# Design System: MOHCentral Proving Ground

## Design Read

Reading this as: cross-platform desktop PR playtesting workbench for MOHCentral OpenMoHAA testers, in a tactical slate and brushed brass field-manual style, dial ENERGY 2 / RHYTHM 2 / MOTION 1.

## Identity & Character

Proving Ground is the companion testing workbench to MOHCentral's Reveille launcher. It exists for one concrete job: pick an open PR from `MOHCentral/openmohaa`, prepare its build (from GitHub Actions CI artifacts or a local CMake compile), launch a sandboxed local dedicated server and client, and record a verified pass/fail report back onto the PR.

The dark theme is the default because testers keep Proving Ground open beside an OpenMoHAA game window and streaming console logs. A complete light theme ("Field Manual Parchment") ships alongside it so testers working in bright rooms have identical contrast and hierarchy.

## Dials

- **ENERGY 2 (Balanced):** Clear contrast between active PR controls and quiet log/metadata surfaces. No neon glow, no blurred glass panels, no marketing banners.
- **RHYTHM 2 (Structured with intentional variation):** Persistent PR queue sidebar on the left, structured PR brief header at the top, elevated Launch Deck band, tabbed details/files/existing reports area, expandable console drawer at the bottom, and distinct QA Sign-Off panel.
- **MOTION 1 (Calm):** Tactile hover, active, and focus states only, plus a single static progress bar width transition when downloading/building. No endless pulsing dots, no floating cards, no entrance choreographies. All transitions disable under `prefers-reduced-motion: reduce`.

## Color Palette

Active palette: slate neutrals + one core brand accent (Campaign Brass) + semantic status hues used strictly for real build/server/review states.

### Dark Theme (default)

| Token | Hex | Purpose | Verified Contrast |
| --- | --- | --- | --- |
| `--void` | `#090b0e` | Console sink and recessed backdrops | Surface |
| `--bg` | `#13171c` | Primary app canvas | Surface |
| `--panel` | `#1a1f26` | Sidebar, cards, modals, launch deck | Surface |
| `--rise` | `#212831` | Hover fill, active row, table headers | Surface |
| `--line` | `#2a333e` | Structural dividers (non-interactive hairlines) | Decorative |
| `--line-strong` | `#6d7b8c` | Interactive input/button boundaries | 3.83:1 on `--panel`, 3.44:1 on `--rise` |
| `--ink` | `#e7e5e0` | Primary readable text | 14.29:1 on `--bg`, 13.16:1 on `--panel`, 11.81:1 on `--rise` |
| `--dim` | `#98a1ac` | Secondary metadata and descriptions | 6.88:1 on `--bg`, 6.33:1 on `--panel`, 5.68:1 on `--rise` |
| `--faint` | `#8a929e` | Timestamps and tertiary labels | 5.73:1 on `--bg`, 5.27:1 on `--panel`, 4.73:1 on `--rise` |
| `--brass` | `#d9a648` | One deliberate accent: active selection, focus ring, primary CTA | 8.14:1 on `--bg`, 7.49:1 on `--panel`, 6.72:1 on `--rise` |
| `--brass-ink` | `#211803` | Text on filled `--brass` buttons | 7.94:1 on `--brass` |
| `--ok` / `--ok-text` | `#5ca372` / `#7fc294` | Passed review, CI green, server ready | 7.92:1 on `--panel`, 7.11:1 on `--rise` |
| `--warn` / `--warn-text` | `#d98040` / `#e8a06b` | Outdated SHA, self-review fallback, pending build | 7.63:1 on `--panel` |
| `--bad` / `--bad-text` | `#c4594c` / `#e08375` | Failed build, issue reported, error state | 6.05:1 on `--panel`, 5.43:1 on `--rise` |

### Light Theme (Field Manual Parchment)

| Token | Hex | Purpose | Verified Contrast |
| --- | --- | --- | --- |
| `--void` | `#e5decb` | Console sink and recessed backdrops | Surface |
| `--bg` | `#f3efe6` | Primary app canvas | Surface |
| `--panel` | `#faf7f0` | Sidebar, cards, modals, launch deck | Surface |
| `--rise` | `#eae3d5` | Hover fill, active row, table headers | Surface |
| `--line` | `#cfc7b8` | Structural dividers (non-interactive hairlines) | Decorative |
| `--line-strong` | `#7a7262` | Interactive input/button boundaries | 4.45:1 on `--panel`, 3.73:1 on `--rise` |
| `--ink` | `#14191f` | Primary readable text | 15.40:1 on `--bg`, 16.51:1 on `--panel`, 13.84:1 on `--rise` |
| `--dim` | `#46505c` | Secondary metadata and descriptions | 7.14:1 on `--bg`, 7.66:1 on `--panel`, 6.42:1 on `--rise` |
| `--faint` | `#55606e` | Timestamps and tertiary labels | 5.57:1 on `--bg`, 5.98:1 on `--panel`, 5.01:1 on `--rise` |
| `--brass` | `#8a5b0c` | One deliberate accent: active selection, focus ring, primary CTA | 5.11:1 on `--bg`, 5.48:1 on `--panel`, 4.59:1 on `--rise` |
| `--brass-ink` | `#faf7f0` | Text on filled `--brass` buttons | 5.48:1 on `--brass` |
| `--ok` / `--ok-text` | `#1c6b3d` / `#1c6b3d` | Passed review, CI green, server ready | 6.10:1 on `--panel`, 5.11:1 on `--rise` |
| `--warn` / `--warn-text` | `#9b4f12` / `#8c4814` | Outdated SHA, self-review fallback, pending build | 6.43:1 on `--panel` |
| `--bad` / `--bad-text` | `#9c2b23` / `#9c2b23` | Failed build, issue reported, error state | 7.05:1 on `--panel`, 5.91:1 on `--rise` |

## Typography

- **Display / Headings:** `"Bahnschrift", "DIN Alternate", "Arial Narrow", "Segoe UI Variable Display", system-ui, sans-serif`. Chosen to echo the stenciled field-manual aesthetic of MOHCentral's Reveille launcher with zero external render-blocking font requests.
- **UI Body:** `"Segoe UI Variable Text", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif`. Crisp native readability across Windows, macOS, and Linux WebViews.
- **Technical Data / Logs / SHAs:** `ui-monospace, "Cascadia Mono", "SFMono-Regular", Consolas, Menlo, monospace`. Strictly used for commit SHAs, ports, file paths, cvars, diff paths, and raw engine stdout/stderr logs.

## Shapes, Elevation & Identity Motif

- **Radii:** `4px` on status chips and small inputs, `6px` on buttons and form controls, `8px` on main panels and modals. Never uniform pill-shaped UI.
- **Elevation:** Stepped tonal slate (`--void` -> `--bg` -> `--panel` -> `--rise`) with crisp 1px borders. Drop shadows are reserved exclusively for floating modals and the mobile navigation drawer.
- **Identity Motif:** A clean circular brass reticle/crosshair mark paired with short brass horizontal anchor rules under major headings and a crisp 2px brass active marker on the selected PR queue row.

## Copy & Accessibility Rules

- No em dash characters anywhere in UI copy or docs.
- No decorative emoji scattered in labels, buttons, or headings.
- Every icon carries real semantic meaning and `aria-hidden="true"` when paired with text, or an explicit `aria-label` when icon-only.
- Every status indicator pairs a real state text label with color (never color alone).
- Every async view implements empty, loading, and error states describing what happened and the next step.
- Keyboard support: Tab order follows visual order, visible `2px solid var(--brass)` `:focus-visible` outline, Escape closes modals and mobile drawer.
- Base CSS sets `cursor: pointer` on enabled interactive elements and `cursor: not-allowed` on disabled controls.
