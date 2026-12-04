# Features

A study of Figma Design's feature set, mapped onto misketch. Every feature here is a set of commands first (DESIGN.md §2): if a person can do it, the agent can do it through the same command.

**Status:** `done` · `partial` · `planned` (in scope, not started) · `later` (in scope after the design editor is solid) · `out` (not planned; reason given).

**Tier:** `1` the editor is unusable without it · `2` expected by anyone coming from Figma · `3` depth and polish.

## Where things stand

Everything in tiers 1 and 2 below is built, and a feature counts as `done` only when a person can use it in the client *and* the agent can use it through the same command (the editor has more than 250 commands; every one is reachable by the agent).

How it was checked: each feature was exercised in the running client on Linux under a virtual display (screenshots and simulated input), and the engine pieces with measurements. The packaged app has been started and driven on a macOS Apple silicon runner: launch, the agent's tools, zoom, pan, drags, typing, the presentation window, the save panel, window tabs and a self-update all worked there. That run uses a virtual 2x display. It has also been used on a physical Mac (M5, built-in 2x display).

Tier 3 followed and was checked the same way, including a prototype played in the presentation window, a library linked from a second project folder, and Claude designing a screen from the thread with the installed Claude Code: prototyping with a presentation window, component properties, grid auto layout, rich typography, the newer effects, native tabs, libraries across files, handoff (code, status, annotations). Vector networks and the paint bucket came last. Of the rows below only screen reader support is still partial.

## 1. Files and projects

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| New project | Creates a file in a team or drafts | 1 | done — the save panel takes the project's name and place, and the folder is created there; all project data lives in it |
| Open / recent projects | File browser | 1 | done — open folder; the welcome page (*Welcome*) shows recent projects as artboards |
| Autosave | Continuous | 1 | done — atomic writes shortly after each change |
| Pages | Add, rename, reorder, duplicate, delete; page background color | 1 | done |
| Version history | Named versions, restore | 3 | done — named versions kept in `.misketch/versions/` (File > Save version, Version history); the folder also works with git |
| Import | `.fig`, Sketch, images, SVG, PDF | 2 | done for images and SVG (File > Import, drop, paste) and for web pages (File > Import web page…, `import.web`: a running page or site, rendered in a headless Chromium-based browser, as editable layers); `.fig` and Sketch are `out` (closed or large formats) |
| Export | PNG, JPG, SVG, PDF, WebP; scales; suffixes; slices; export presets per layer | 2 | done |
| Libraries across files | Publish and consume team libraries | 3 | done — link project folders (File › Libraries…), insert their components from Assets, review and accept updates |
| Branching, teams, permissions, sharing links | Cloud collaboration | — | out — one person with their agent: no roles, sharing or other people |

## 2. Canvas and navigation

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Infinite canvas, pan | Space-drag, hand tool, scroll, trackpad | 1 | done |
| Zoom | Pinch, ctrl/cmd-scroll, `+` `-`, zoom to fit (`shift-1`), to selection (`shift-2`), to 100% (`shift-0`/`cmd-0`) | 1 | done |
| Pixel grid | Visible at high zoom, snap to pixel | 2 | done — dot grid from 400% |
| Rulers and guides | Drag guides from rulers, per page and per frame | 2 | done |
| Layout grids | Grid, columns, rows on frames | 2 | done |
| Smart guides and snapping | Snap to edges, centers, spacing; red distance lines | 1 | done |
| Measure distances | Hold alt to see distances to hovered layer | 2 | done |
| Outline mode | Wireframe view | 3 | done |
| Multiplayer cursors, observation mode | See others, follow | 1 | done — the agent's cursor, selection and name tag; follow mode |

## 3. Layers and structure

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Frames | Containers with fills, clipping, presets (device sizes) | 1 | done |
| Groups | Bounds follow children; group / ungroup | 1 | done |
| Sections | Labeled regions for organizing | 2 | done |
| Layer list | Tree, drag to reorder and reparent, expand/collapse, hover highlight | 1 | done |
| Rename | Double-click; batch rename with patterns | 1 | done, including numbering and find/replace in names |
| Show/hide, lock | Per layer, shortcuts | 1 | done |
| Stacking order | Bring forward/backward, to front/back | 1 | done |
| Selection | Click, shift-click, marquee, deep select (cmd-click), enter/exit containers (enter, shift-enter), select all, select siblings (tab), select by same property | 1 | done, including select same |
| Move, resize, rotate | Drag, handles, keyboard nudge (1 / 10), proportional (shift), from center (alt), scale tool (`K`) | 1 | done, including the scale tool |
| Duplicate, copy/paste | Alt-drag, `cmd-D` with repeat offset, paste in place, paste over selection, copy/paste properties | 1 | done |
| Align and distribute | Six alignments, distribute spacing, tidy up | 1 | done |
| Flip | Horizontal, vertical | 2 | done |
| Masks | Alpha, vector, luminance | 2 | done |
| Boolean operations | Union, subtract, intersect, exclude; flatten | 2 | done |
| Constraints | Left/right/center/scale/left+right, per axis | 2 | done |
| Find and replace | Search layers and text | 3 | done |

## 4. Shapes and vectors

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Rectangle, ellipse, line, arrow, polygon, star | Shape tools; hold shift to constrain | 1 | done |
| Corner radius | Uniform, per corner, corner smoothing | 1 | done, including smoothing and on-canvas handles |
| Arcs | Start, sweep, ratio handles on ellipses | 2 | done |
| Pen tool | Bezier paths, close path, continue path | 2 | done |
| Vector edit mode | Move points, handles, bend, add/delete points, paint bucket, vector networks | 2 | done |
| Pencil | Freehand with smoothing | 3 | done |
| Outline stroke, flatten | Convert to paths | 2 | done |
| Images | Place image, image fills (fill, fit, crop, tile), adjustments | 1 | done |

## 5. Fill, stroke and effects

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Solid fills, multiple fills, opacity, blend modes | Stacked paints per layer | 1 | done |
| Gradients | Linear, radial, angular, diamond; on-canvas handles; stops | 2 | done |
| Color picker | HSB square, hex/RGB/HSL, opacity, eyedropper, document colors | 1 | done, including the eyedropper |
| Strokes | Weight, inside/center/outside, per-side, dashes, caps, joins, arrowheads | 1 | done |
| Effects | Drop shadow, inner shadow, layer blur, background blur | 2 | done |
| Layer opacity and blend mode | Including pass through | 1 | done |
| Noise, texture, glass, progressive blur | Newer effects | 3 | done — in the effect list of the inspector and in `effect.add`; vector exports embed these layers as images |

## 6. Text

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Text tool | Click for auto-width, drag for fixed box; edit in place | 1 | done |
| Typography | Family, weight, size, line height, letter spacing, paragraph spacing, align, vertical align, case, decoration | 1 | done |
| Resizing modes | Auto width, auto height, fixed, truncate with max lines | 1 | done |
| Mixed styles in one layer | Per-range styling and fills | 2 | done |
| Fonts | System fonts, font picker with preview, missing-font handling | 1 | done — plus fonts stored in the project folder |
| Lists, links, OpenType features, variable font axes | Rich typography | 3 | done — bulleted and numbered lists with levels (typed markers, Tab, ⇧⌘7/8), links, OpenType features and variable axes in Type details |

## 7. Auto layout

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Horizontal and vertical auto layout | `shift-A`; gap, padding, alignment | 1 | done |
| Sizing | Fixed, hug, fill; min/max width and height | 1 | done |
| Wrap | Wrapping rows with cross-axis gap | 2 | done |
| Space between, baseline alignment | Distribution options | 2 | done |
| Absolute position inside auto layout | Opt a child out of the flow | 2 | done |
| Canvas stacking, strokes in layout | First on top; include strokes | 3 | done |
| Reorder by dragging | Drag children within the flow | 2 | done |
| Grid auto layout | Rows and columns tracks | 3 | done — fixed, fill and hug tracks, gaps, cell placement and spans; drop into a cell on the canvas |

## 8. Components, styles and variables

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Components and instances | Create, instance, overrides, reset, detach, swap, go to main | 2 | done |
| Variants and component sets | Properties and values, variant switching | 2 | done — variant properties from names, variant switching; see component properties |
| Component properties | Boolean, text, instance swap; nested instance exposure | 3 | done — boolean, text, instance swap and variant properties, exposed nested instances, preferred values |
| Assets panel | Browse and insert components | 2 | done |
| Styles | Color, text, effect, grid styles; create, apply, detach | 2 | done |
| Variables | Color, number, string, boolean; collections, modes, aliases; bind to properties | 3 | done — collections, modes, aliases, binding from the inspector, a variables dialog |
| Design tokens export | — | 3 | done — variables live as `variables.json` in the project folder |

## 9. Prototyping

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Interactions | Triggers (click, hover, drag, after delay), actions (navigate, overlay, scroll to, back) | 3 | done — click, hover, press, drag, key, mouse enter/leave, after delay; navigate, overlays, swap, scroll to, back, open link |
| Transitions | Instant, dissolve, move, push, slide, smart animate, easing | 3 | done — instant, dissolve, move, push, slide, smart animate, with easing and duration |
| Flows and presentation | Starting points, device frames, play mode | 3 | done — starting points, device presets, a presentation window (⌥⌘↩) with Back and Restart; the agent plays prototypes in its own player |
| Scroll behavior | Overflow scrolling, fixed and sticky layers | 3 | done — overflow scrolling, fixed and sticky layers |

## 10. Handoff

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Inspect | Sizes, spacing, colors, typography of the selection | 2 | done — the inspector already shows exact values in mono |
| Code | CSS, iOS, Android snippets | 3 | done — CSS, SwiftUI and Jetpack Compose snippets in the Handoff section, copy as SVG and PNG; what a language cannot say exactly is left out with a comment. A whole frame as an HTML document or a React component with Tailwind classes (`layer.html`, `layer.react`), saved with its images by `code.export` |
| Token sync | Variables to and from a codebase | 2 | done — `tokens.import` and `tokens.export`: CSS custom properties (theme blocks as modes, Tailwind `@theme`) and design token JSON; writing into an existing CSS file changes only the values that differ. On demand, not watched |
| Annotations, measurements, ready-for-dev status | Dev Mode | 3 | done — a status on frames, components and sections with a badge on the canvas, annotations with pinned property values, ⌥-hover measurements (`layer.measure` for the agent) |
| MCP for code agents | Figma's Dev Mode MCP server | 1 | done — `misketch mcp` exposes the whole command set, not only read access |

## 11. Collaboration with the agent

Figma's collaboration features, reinterpreted for one person and one or more agents (DESIGN.md §2 and §7).

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Presence | Cursors, selections, avatars | 1 | done — the Actor component for the agent: one cursor per working thread, its tag saying what it is doing, fading in and out as runs start and end; layers it creates fade in, and a tree it builds lands layer by layer |
| Comments | Pin comments on the canvas, threads, resolve, @mention | 2 | done — a comment is a thread with Claude pinned to a point or a layer: sending it starts the thread and Claude's final message is the reply; the popover shows the messages with the same composer as the Agent tab, *Open thread* and *Resolve*. No @mention: there is no one but Claude to name. `comment.*` commands let MCP clients pin, reply, list and resolve |
| Threads | — (Figma has none) | 1 | done — the Agent tab of the right panel, beside Design and Prototype (drag the panel's edge to widen it; the width is kept across restarts): a list of threads, each its own conversation with its own model and thinking level; up to 100 work at once, each with its own Claude cursor; retry, dismiss a question, cancel a queued message, rename, delete; with a selection, the empty list offers the quick actions; messages tag layers (your selection, `@` by name, or clicked on the canvas) and carry reference images; each reply has a steps line (the current tool call while it works, `N steps · M changes · 48s` after) that opens to every call with its state and duration, and what the run cost; replies show paragraphs, lists, bold and inline code |
| Command bar | Quick actions (`cmd-/`, `cmd-K`) | 1 | done — runs any command; the last row asks Claude in a new thread, or with `cmd-enter` in the open one |
| History per actor | Undo is per user | 1 | done — plus revert a whole agent run, compare the page without one (*Compare*, hold `\`), and history kept across restarts |
| Follow | Observation mode | 2 | done |
| Agent control | — | 1 | done — stop, revert run, follow, from the thread, the history and the comment; *Show changes* selects what a run touched; *Jump to Claude* on the canvas edge goes to a working cursor out of view; with several threads at work each cursor tag names its thread; `esc` twice stops all runs |
| External MCP servers | Plugins and widgets | 2 | done — local and remote MCP servers passed to Claude Code, a project's own only once the person allows them; plugins as such are `out` |
| Variations | — | 3 | done — *Ask Claude for 3 variations*, then *Keep this variation* (`variation.keep`) |
| Design check | Accessibility and design lint plugins | 3 | done — `design.check` and the *Check design…* panel: text contrast, clipped text, tap target size, colors outside variables and styles, near-miss alignment and uneven spacing; Claude runs it on what it changed before it finishes |
| Project brief | — | 3 | done — *Project brief…* edits the project's `CLAUDE.md` |
| Usage | — | 3 | done — cost and tokens per thread and for the project |
| Figma AI features | First draft, rename layers, replace content, make image, remove background | 2 | covered by the agent using the command set, with quick actions (rename layers, tidy the layout, make it responsive) in a layer's context menu; image generation needs an MCP server that provides it |

## 12. Application

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Light and dark themes | System, light, dark | 1 | done |
| Welcome and brand | — | 3 | done — the mark (a curve from your anchor to Claude's) in the top bar, filled for Claude while it is in the file; *Welcome* (`app.welcome`) and About; your color is the accent. A sample project (`project.sample`) and example requests in an empty Agent view |
| Keyboard shortcuts | Figma-compatible defaults, shortcut reference | 1 | done |
| Menus and context menus | Main menu, right-click | 1 | done |
| Preferences | Nudge amounts, snapping toggles, theme | 2 | done — *Settings*, which also holds Claude's default model and thinking, notifications and the Claude Code in use |
| Screen readers | Accessibility | 3 | partial — controls, rows, messages and dialogs have roles and names, and thread changes are announced; the canvas's layers are not exposed one by one |
| Notifications | Desktop notifications | 2 | done — when a run ends or asks while misketch is not in front (packaged app) |
| Self-update | Desktop app updates itself | 1 | done — from GitHub releases; the download, checksum and bundle swap were run on a macOS runner against a local release server |
| Multiple windows and tabs | One tab per file | 3 | done — a project window holds projects as the app's own tabs (new and opened projects open as tabs of the current window), with a tab strip under the top bar, ⌃⇥ / ⌃⇧⇥, close by ×, middle-click or ⌘W, Move tab to new window and Merge all windows; background tabs keep their agent working and mark it on the tab; the windows and tabs open at quit reopen at the next launch (folders that are gone are skipped) |

## Out of scope

FigJam, Slides, Sites, Make, Buzz, Draw's brushes, the plugin and widget runtime, the community, cloud storage, real-time multiplayer between people, team administration and billing. The actor model (DESIGN.md §2) is built so that more than one human could be added later, but nothing in the client assumes a server.
