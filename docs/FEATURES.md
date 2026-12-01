# Features

A study of Figma Design's feature set, mapped onto misketch. Every feature here is a set of commands first (DESIGN.md §2): if a person can do it, the agent can do it through the same command.

**Status:** `done` · `partial` · `planned` (in scope, not started) · `later` (in scope after the design editor is solid) · `out` (not planned; reason given).

**Tier:** `1` the editor is unusable without it · `2` expected by anyone coming from Figma · `3` depth and polish.

## Where things stand

The work lands in layers: the headless engine first, then the interface on top of it. A feature is `done` only when a person can use it in the client *and* the agent can use it through the same command.

| Layer | State |
|---|---|
| Document model, per-actor undo, project folders, autosave | merged |
| Geometry: outlines, corner smoothing, arcs, booleans, bounds, hit testing, vector editing | merged |
| Layout: constraints, group fitting, auto layout (wrap, baseline, hug/fill, min/max), scale tool | merged |
| Text: fonts, shaping, layout, carets, mixed styles | merged |
| Components and instances, styles, variables with modes, comments | merged |
| Renderer: all paints, strokes, effects, masks, blend modes; tiles with lifting for drags; PNG/JPG/WebP/SVG/PDF export | merged |
| SVG and image import | merged |
| Editor: actors, 195 commands (every family in this document except prototyping), history with runs and gestures, snapping | merged |
| Agent: Claude Code as an actor in the file, tools over the command set, thread, stop / revert / follow, @mentions in comments, MCP server settings, `misketch mcp` | merged |
| Self-update, CI and the macOS release workflow | merged; first release dry run pending |
| Client: real projects, start screen and recents, layers, assets, history, top bar, command bar, menus, preferences, import and export | merged |
| Canvas: tiles, navigation, selection, move / resize / rotate with snapping, shape and text tools, in-place text editing, pen, pencil, vector edit mode, presence | merged; comments, rulers and guides, image drop in progress |
| Inspector: every property section, color picker, gradients, fonts, effects, auto layout, export, components, styles | merged; variables and layout grids in progress |
| Design review against DESIGN.md, keyboard and menu audit, checks on a real Mac | in progress / pending |

The tables below keep `planned` until the feature is usable end to end.

## 1. Files and projects

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| New project | Creates a file in a team or drafts | 1 | planned — creates a folder at the path the person chooses; all project data lives in it |
| Open / recent projects | File browser | 1 | planned — open folder, recent list on the start screen |
| Autosave | Continuous | 1 | planned — atomic writes shortly after each change |
| Pages | Add, rename, reorder, duplicate, delete; page background color | 1 | planned |
| Version history | Named versions, restore | 3 | later — snapshots inside `.misketch/`; the folder also works with git |
| Import | `.fig`, Sketch, images, SVG, PDF | 2 | planned for images and SVG; `.fig` and Sketch are `out` (closed or large formats) |
| Export | PNG, JPG, SVG, PDF, WebP; scales; suffixes; slices; export presets per layer | 2 | planned |
| Libraries across files | Publish and consume team libraries | 3 | later — link another project folder as a library |
| Branching, teams, permissions, sharing links | Cloud collaboration | — | out — local single-user client; the share dialog lists the person and the agent with their roles |

## 2. Canvas and navigation

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Infinite canvas, pan | Space-drag, hand tool, scroll, trackpad | 1 | planned |
| Zoom | Pinch, ctrl/cmd-scroll, `+` `-`, zoom to fit (`shift-1`), to selection (`shift-2`), to 100% (`shift-0`/`cmd-0`) | 1 | planned |
| Pixel grid | Visible at high zoom, snap to pixel | 2 | planned — dot grid from 400% |
| Rulers and guides | Drag guides from rulers, per page and per frame | 2 | planned |
| Layout grids | Grid, columns, rows on frames | 2 | planned |
| Smart guides and snapping | Snap to edges, centers, spacing; red distance lines | 1 | planned |
| Measure distances | Hold alt to see distances to hovered layer | 2 | planned |
| Outline mode | Wireframe view | 3 | later |
| Multiplayer cursors, observation mode | See others, follow | 1 | planned — the agent's cursor, selection and name tag; follow mode |

## 3. Layers and structure

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Frames | Containers with fills, clipping, presets (device sizes) | 1 | planned |
| Groups | Bounds follow children; group / ungroup | 1 | planned |
| Sections | Labeled regions for organizing | 2 | planned |
| Layer list | Tree, drag to reorder and reparent, expand/collapse, hover highlight | 1 | planned |
| Rename | Double-click; batch rename with patterns | 1 | planned; batch rename tier 3 |
| Show/hide, lock | Per layer, shortcuts | 1 | planned |
| Stacking order | Bring forward/backward, to front/back | 1 | planned |
| Selection | Click, shift-click, marquee, deep select (cmd-click), enter/exit containers (enter, shift-enter), select all, select siblings (tab), select by same property | 1 | planned; select-same tier 3 |
| Move, resize, rotate | Drag, handles, keyboard nudge (1 / 10), proportional (shift), from center (alt), scale tool (`K`) | 1 | planned; scale tool tier 2 |
| Duplicate, copy/paste | Alt-drag, `cmd-D` with repeat offset, paste in place, paste over selection, copy/paste properties | 1 | planned |
| Align and distribute | Six alignments, distribute spacing, tidy up | 1 | planned |
| Flip | Horizontal, vertical | 2 | planned |
| Masks | Alpha, vector, luminance | 2 | planned |
| Boolean operations | Union, subtract, intersect, exclude; flatten | 2 | planned |
| Constraints | Left/right/center/scale/left+right, per axis | 2 | planned |
| Find and replace | Search layers and text | 3 | later |

## 4. Shapes and vectors

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Rectangle, ellipse, line, arrow, polygon, star | Shape tools; hold shift to constrain | 1 | planned |
| Corner radius | Uniform, per corner, corner smoothing | 1 | planned; smoothing tier 3 |
| Arcs | Start, sweep, ratio handles on ellipses | 2 | planned |
| Pen tool | Bezier paths, close path, continue path | 2 | planned |
| Vector edit mode | Move points, handles, bend, add/delete points, paint bucket | 2 | planned; bucket and vector networks are tier 3 |
| Pencil | Freehand with smoothing | 3 | later |
| Outline stroke, flatten | Convert to paths | 2 | planned |
| Images | Place image, image fills (fill, fit, crop, tile), adjustments | 1 | planned |

## 5. Fill, stroke and effects

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Solid fills, multiple fills, opacity, blend modes | Stacked paints per layer | 1 | planned |
| Gradients | Linear, radial, angular, diamond; on-canvas handles; stops | 2 | planned |
| Color picker | HSB square, hex/RGB/HSL, opacity, eyedropper, document colors | 1 | planned; eyedropper tier 2 |
| Strokes | Weight, inside/center/outside, per-side, dashes, caps, joins, arrowheads | 1 | planned |
| Effects | Drop shadow, inner shadow, layer blur, background blur | 2 | planned |
| Layer opacity and blend mode | Including pass through | 1 | planned |
| Noise, texture, glass, progressive blur | Newer effects | 3 | later |

## 6. Text

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Text tool | Click for auto-width, drag for fixed box; edit in place | 1 | planned |
| Typography | Family, weight, size, line height, letter spacing, paragraph spacing, align, vertical align, case, decoration | 1 | planned |
| Resizing modes | Auto width, auto height, fixed, truncate with max lines | 1 | planned |
| Mixed styles in one layer | Per-range styling and fills | 2 | planned |
| Fonts | System fonts, font picker with preview, missing-font handling | 1 | planned — plus fonts stored in the project folder |
| Lists, links, OpenType features, variable font axes | Rich typography | 3 | later |

## 7. Auto layout

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Horizontal and vertical auto layout | `shift-A`; gap, padding, alignment | 1 | planned |
| Sizing | Fixed, hug, fill; min/max width and height | 1 | planned |
| Wrap | Wrapping rows with cross-axis gap | 2 | planned |
| Space between, baseline alignment | Distribution options | 2 | planned |
| Absolute position inside auto layout | Opt a child out of the flow | 2 | planned |
| Canvas stacking, strokes in layout | First on top; include strokes | 3 | planned |
| Reorder by dragging | Drag children within the flow | 2 | planned |
| Grid auto layout | Rows and columns tracks | 3 | later |

## 8. Components, styles and variables

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Components and instances | Create, instance, overrides, reset, detach, swap, go to main | 2 | planned |
| Variants and component sets | Properties and values, variant switching | 2 | later |
| Component properties | Boolean, text, instance swap; nested instance exposure | 3 | later |
| Assets panel | Browse and insert components | 2 | planned |
| Styles | Color, text, effect, grid styles; create, apply, detach | 2 | planned |
| Variables | Color, number, string, boolean; collections, modes, aliases; bind to properties | 3 | later |
| Design tokens export | — | 3 | later — variables as JSON in the project folder |

## 9. Prototyping

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Interactions | Triggers (click, hover, drag, after delay), actions (navigate, overlay, scroll to, back) | 3 | later |
| Transitions | Instant, dissolve, move, push, slide, smart animate, easing | 3 | later |
| Flows and presentation | Starting points, device frames, play mode | 3 | later |
| Scroll behavior | Overflow scrolling, fixed and sticky layers | 3 | later |

## 10. Handoff

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Inspect | Sizes, spacing, colors, typography of the selection | 2 | planned — the inspector already shows exact values in mono |
| Code | CSS, iOS, Android snippets | 3 | later — copy as CSS and copy as SVG first |
| Annotations, measurements, ready-for-dev status | Dev Mode | 3 | later |
| MCP for code agents | Figma's Dev Mode MCP server | 1 | planned — `misketch mcp` exposes the whole command set, not only read access |

## 11. Collaboration with the agent

Figma's collaboration features, reinterpreted for one person and one or more agents (DESIGN.md §2 and §7).

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Presence | Cursors, selections, avatars | 1 | planned — the Actor component for the agent |
| Comments | Pin comments on the canvas, threads, resolve, @mention | 2 | planned — @mention Claude in a comment to ask for a change at that spot |
| File thread | — (Figma has none) | 1 | planned — the thread panel: messages to and from the agent |
| Command bar | Quick actions (`cmd-/`, `cmd-K`) | 1 | planned — runs any command; the last row asks Claude |
| History per actor | Undo is per user | 1 | planned — plus revert a whole agent run |
| Follow | Observation mode | 2 | planned |
| Agent control | — | 1 | planned — stop, revert run, follow; `esc` twice stops all runs |
| External MCP servers | Plugins and widgets | 2 | planned — local and remote MCP servers passed to Claude Code; plugins as such are `out` |
| Figma AI features | First draft, rename layers, replace content, make image, remove background | 2 | covered by the agent using the command set; image generation needs an MCP server that provides it |

## 12. Application

| Feature | Figma behavior | Tier | Status |
|---|---|---|---|
| Light and dark themes | System, light, dark | 1 | planned |
| Keyboard shortcuts | Figma-compatible defaults, shortcut reference | 1 | planned |
| Menus and context menus | Main menu, right-click | 1 | planned |
| Preferences | Nudge amounts, snapping toggles, theme | 2 | planned |
| Self-update | Desktop app updates itself | 1 | planned — from GitHub releases |
| Multiple windows and tabs | One tab per file | 3 | later — one window per project first |

## Out of scope

FigJam, Slides, Sites, Make, Buzz, Draw's brushes, the plugin and widget runtime, the community, cloud storage, real-time multiplayer between people, team administration and billing. The actor model (DESIGN.md §2) is built so that more than one human could be added later, but nothing in the client assumes a server.
