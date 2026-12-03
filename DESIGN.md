# DESIGN.md

The design system for the misketch client: a design tool with an infinite canvas where people and an AI agent (Claude) work on the same file with the same abilities.

Everything here is a rule for the client's own interface. Token names are written as CSS custom properties for notation only; map them one-to-one onto whatever the UI layer uses. No value outside this file may appear in the interface.

---

## 1. Point of view

**One canvas, many hands.** The agent is not a feature of the tool; it is another participant in the file. It has a cursor, a name tag, a selection and an entry in the history, exactly like a person. Anything a person can do, the agent can do, through the same commands, and you can watch it happen.

The brief that every screen is held to:

| | |
|---|---|
| **Signature** | *Presence.* Every actor, human or agent, is drawn the same way: a cursor, a name tag, and a selection outline in their own color. It appears on the canvas, in the layer list, in the inspector, in the history and in comments. |
| **Support 1** | *Monochrome chrome.* The interface is paper, ink and greys. Color belongs to the work on the canvas and to the people (and agents) in the file. |
| **Support 2** | *Instrument type.* Monospace for every measurement, coordinate, token name, shortcut and status. Hairlines instead of boxes. |
| **Borrowed** | The restraint of a sober professional document: small type, one weight, plain declarative words. |
| **Refusals** | 1. No "AI look": no sparkles, wands, glows, shimmer, gradient text or purple reserved for the agent. 2. No agent-only surface: no feature that exists only in a chat sidebar. 3. No shadows, glass or rounded cards on docked panels. |

## 2. Parity rules

These are product rules that shape the interface. They outrank visual preferences.

1. **One command set.** Every change to a file is a named command (`frame.create`, `layer.rename`, `fill.set`). Menus, shortcuts, the command bar and the agent all call the same commands. If a control has no command, the agent cannot do it, so the control is not allowed to exist.
2. **Nothing invisible.** While the agent works, its cursor moves and its selection shows on the canvas. It never edits a file "in the background" of an open view.
3. **One history.** Every entry names its actor. Undo is per actor: your undo never reverts someone else's work. Any actor's run can be reverted as one step by anyone with edit rights.
4. **Same permissions.** The agent has a role in the file (viewer, commenter, editor) like any collaborator, shown in the same share dialog.
5. **Always identifiable.** Parity is about ability, not identity. An agent is always marked as an agent (section 7), and no human can take the agent marker.
6. **Addressed like a person.** You reach the agent where you reach people: an @mention in a comment, a message in the file thread, or the command bar. Its replies appear in the same places.

## 3. Color

### 3.1 Chrome (neutral, warm)

| Token | Light | Dark | Role |
|---|---|---|---|
| `--canvas` | `#ECEBE6` | `#100F0A` | Infinite canvas background |
| `--surface` | `#F7F7F4` | `#1B1913` | Panels, top bar, toolbar |
| `--surface-raised` | `#FDFCF9` | `#26241E` | Popovers, menus, dialogs, text fields |
| `--surface-hover` | `#EFEEE9` | `#2E2B25` | Hovered row or button |
| `--surface-active` | `#E6E4DE` | `#3C3935` | Pressed, or selected row |
| `--rule` | `rgba(23,20,15,.12)` | `rgba(237,236,236,.10)` | Hairlines between and inside panels |
| `--rule-strong` | `rgba(23,20,15,.24)` | `rgba(237,236,236,.20)` | Field borders, focused dividers |
| `--text` | `#17140F` | `#EDECEC` | Primary text, icons in use |
| `--text-2` | `#6B665E` | `#A8A49C` | Labels, secondary text, resting icons |
| `--text-3` | `#8A8478` | `#76726A` | Placeholders, disabled. Never for text a person must read |

Both themes are warm. Never use blue-greys or pure `#000` / `#FFF` for chrome.

### 3.2 Accent

One accent, used only for *your own* interaction state.

| Token | Light | Dark | Role |
|---|---|---|---|
| `--accent` | `#1F5EFF` | `#6E9BFF` | Your selection outline and handles, focus ring, primary button, links |
| `--accent-wash` | `rgba(31,94,255,.10)` | `rgba(110,155,255,.16)` | Your selection fill, marquee, selected row tint |
| `--on-accent` | `#FFFFFF` | `#100F0A` | Text on an accent fill |

### 3.3 Presence

Other actors' colors. Each is used for that actor's cursor, name tag and selection outline, and nowhere else. Tag text is always `--presence-ink` (`#17140F`) in both themes; every presence color keeps at least 4.5:1 against it.

| Token | Value | Assigned to |
|---|---|---|
| `--presence-agent` | `#F2662B` | Every agent. Reserved: never given to a human |
| `--presence-1` | `#5FA868` | Humans, in join order |
| `--presence-2` | `#D9A21B` | |
| `--presence-3` | `#E0709A` | |
| `--presence-4` | `#2FA9A0` | |
| `--presence-5` | `#8E86E8` | |
| `--presence-6` | `#C4835A` | |

With more than six other humans, colors repeat; the name tag disambiguates. Several agents share `--presence-agent` and differ by name.

### 3.4 Status

| Token | Light | Dark | Role |
|---|---|---|---|
| `--danger` | `#C9321F` | `#F0705E` | Destructive actions, errors |
| `--warning` | `#9A6A00` | `#E0B040` | Conflicts, missing fonts, detached styles |
| `--success` | `#2F7D3B` | `#6FBF7A` | Saved, published, checks passed |

Status colors mark text and 1px outlines, with a matching icon. Never use color alone and never fill a large area with them.

### 3.5 Rules

- No gradients anywhere in chrome.
- Presence and accent colors never appear as panel, button or icon decoration.
- The canvas shows the user's colors unaltered: no tint, overlay or dimming on content, except the 40% dim outside an isolated frame.

## 4. Typography

### 4.1 Families

- `--font-ui`: **Geist**, then `system-ui`, sans-serif. Weights 400 and 500 only.
- `--font-mono`: **Geist Mono**, then `ui-monospace`, monospace. Weight 400 only, tabular figures.

### 4.2 Scale

One scale. Nothing in the client is larger than 16px except content on the canvas.

| Token | Font | Size / line | Weight | Tracking | Use |
|---|---|---|---|---|---|
| `--type-title` | UI | 16 / 24 | 500 | -0.16px | Dialog titles, empty-state heading |
| `--type-body` | UI | 13 / 20 | 400 | 0 | Thread messages, comments, dialog text |
| `--type-ui` | UI | 12 / 16 | 400 | 0 | Rows, menus, buttons, field text |
| `--type-ui-strong` | UI | 12 / 16 | 500 | 0 | Selected row, panel titles, primary button |
| `--type-label` | Mono | 11 / 16 | 400 | 0.2px | Field labels (`X`, `W`, `R`), units, shortcuts, token names, status lines |
| `--type-tag` | Mono | 11 / 14 | 400 | 0 | Name tags, dimension badges on canvas |

### 4.3 Rules

- Sentence case everywhere. No uppercase labels, no tracked-out caps.
- Mono is for values and machine names: numbers with units, coordinates, hex values, layer counts, shortcuts, command ids, zoom level, agent status. Sans is for words people read.
- Hierarchy comes from `--text` versus `--text-2` and from weight 500, never from size jumps or color.
- Numbers in fields are right-aligned and tabular so they do not shift while scrubbing.

## 5. Space, shape and depth

### 5.1 Spacing

A 4px base: `4 / 8 / 12 / 16 / 24 / 32 / 48`.

| Measure | Value |
|---|---|
| Row height (layers, menus, history) | 28px |
| Control height (button, field, select) | 24px in panels, 28px in dialogs |
| Icon size / hit target | 16px / 24px minimum, 28px in toolbars |
| Panel padding | 12px horizontal, 8px between groups, hairline + 12px between sections |
| Layer indent per level | 16px |

### 5.2 Radius

| Token | Value | Use |
|---|---|---|
| `--radius-0` | 0 | Docked panels, top bar, rows, canvas badges |
| `--radius-1` | 3px | Name tags, checkboxes, color swatches |
| `--radius-2` | 4px | Buttons, fields, row hover fills |
| `--radius-3` | 8px | Popovers, menus, dialogs, floating toolbar |

No pills and no fully round shapes except avatars.

### 5.3 Depth

Three levels only.

| Level | Treatment | Use |
|---|---|---|
| Docked | Flat `--surface`, separated from the canvas by one `--rule` hairline | Panels, top bar |
| Floating | `--surface-raised`, 1px `--rule-strong` border, shadow `0 4px 16px rgba(23,20,15,.10)` (dark: `rgba(0,0,0,.45)`) | Menus, popovers, toolbar, command bar |
| Modal | Floating treatment plus a `rgba(23,20,15,.24)` scrim over everything | Dialogs |

No blur, no translucency, no inner glows, no stacked shadows.

## 6. Layout of the client

```
┌──────────────────────────────────────────────────────────────────────┐
│ top bar 40px: file · page ▾            actors · share · zoom         │
├──────────┬───────────────────────────────────────────────┬───────────┤
│ layers   │                                               │ inspector │
│ 240px    │                   canvas                      │ 264px     │
│          │                                               │           │
│ ──────── │              ┌──────────────┐                 │ ───────── │
│ history  │              │   toolbar    │                 │ thread    │
└──────────┴──────────────┴──────────────┴─────────────────┴───────────┘
```

- **Canvas** fills everything not taken by a panel. It is the only region with color. A 1px dot grid in `--rule` appears from 400% zoom; rulers are optional and off by default.
- **Top bar** (40px): file name and page switcher at the left; at the right, the actor row (avatars of everyone in the file, the agent included), share, and the zoom level in mono. On macOS, dragging empty top bar space more than 4px moves the window and a double-click there does the system's title bar action; a click stays a click.
- **Project tabs**: a project window holds one or more projects, the app's own tabs (not the system's). With two or more, a 28px strip under the top bar in `--surface` with a `--rule` hairline below shows one tab per project, sharing the width equally, divided by hairlines. Each tab shows the project name centered in `--type-ui`, truncated; the shown project's tab is `--surface-raised` with `--text`, the others `--text-2` (hover `--surface-hover`). A tab whose project has the agent at work in the background carries the agent's 6px square marker after its name. A quiet close icon button appears at a tab's left on hover; middle-click also closes. Pressing a tab shows that project (tabs act on press, as system tabs do). New and opened projects become tabs of the current window; Move tab to new window and Merge all windows split and join them. With one project there is no strip.
- **Left panel** (240px, resizable 200–400): *Layers* above, *History* below, split by a draggable hairline. The upper region has two modes, *Layers* and *Assets*: both names sit in its title row, the current one in `--text`, the other in `--text-2` (hover `--text`); click a name to switch. No tabs, no underline.
- **Right panel** (264px, fixed): *Inspector* for the current selection above, *Thread* below. The Inspector has two modes, *Design* (how the selection looks) and *Prototype* (what it does when the prototype is played), switched in its title row exactly as *Layers* and *Assets* are. The title row stays put while the sections scroll.
- **Toolbar**: floating, bottom center, 40px tall, one row of tools. It is the only floating element present at rest.
- **Command bar** (`⌘K`): floating, top center, 560px wide. Runs any command by name and takes a plain-language request for the agent in the same field.
- Both side panels collapse with `⌘\`. With panels hidden, presence, toolbar and command bar still work, so the canvas alone is a complete interface.
- Minimum window 960 × 600. Below 1200px wide the right panel overlays the canvas instead of pushing it.

## 7. Actors and presence (the signature)

One component, **Actor**, draws every participant. It has the same four parts for humans and agents.

### 7.1 Parts

| Part | Spec |
|---|---|
| **Cursor** | The same 16px arrow for everyone, filled with the actor's presence color, 1px `--surface-raised` outline. Your own cursor is the system cursor. |
| **Name tag** | Attached 12px right and 14px below the cursor tip. Height 18px, padding 0 6px, `--radius-1`, presence color fill, `--presence-ink` text in `--type-tag`. |
| **Selection** | 1px outline in the presence color around what the actor has selected, plus the name tag at the outline's top-left. No handles: handles belong only to your own selection. |
| **Avatar** | 20px circle in the top bar, 2px ring in the presence color. Click to follow that actor's viewport. |

### 7.2 Marking an agent

An agent uses the Actor component unchanged, with three fixed differences:

- its color is always `--presence-agent`;
- its name tag starts with a 6px solid square in `--presence-ink` before the name (humans have no marker);
- its avatar is a rounded square (`--radius-2`) instead of a circle.

Nothing else. No icon of a robot, star or spark.

### 7.3 Status line

A name tag may carry a short status after the name, separated by a middle dot, in the same mono type:

`■ Claude · reading 12 layers` `■ Claude · editing` `■ Claude · needs an answer` `Ana · typing`

| State | Canvas | Tag |
|---|---|---|
| Idle | Cursor parked at the last position, 60% opacity | Name only |
| Reading | 1px *dashed* outline in the presence color on the layers being inspected | `reading N layers` |
| Editing | Solid 1px selection outline; changes appear as they are made | `editing` |
| Waiting on a person | Cursor stays at the object in question | `needs an answer`, and a thread message |
| Done | Outline clears after 600ms | `done · N changes` for 4s, then name only |
| Stopped or failed | Outline clears at once | `stopped` in the tag; reason in the thread |

Humans get the same states where they apply (idle, editing, typing).

### 7.4 Presence beyond the canvas

- **Layers:** a row selected by another actor shows a 2px bar in their color on its left edge.
- **Inspector:** a field another actor is changing shows a 1px outline in their color and their tag above it; the field is read-only for you until they release it.
- **History:** each row is `actor marker · command label · time`. An agent run is one collapsible group headed by the request that started it, with **Revert run** on hover.
- **Thread and comments:** messages are left-aligned rows, never bubbles. Each begins with the avatar and name; agent messages use the square avatar. A message that changed the file ends with a mono line such as `14 changes · view in history`.
- **Follow mode:** following any actor frames your viewport with a 2px border in their color and a tag reading `following Claude · esc to stop`.

### 7.5 Control

Shown wherever an agent run is visible (tag menu, thread, history group): **Stop**, **Revert run**, **Follow**. `Esc` twice stops every agent run you started.

## 8. Components

**Button.** 24px tall, `--radius-2`, `--type-ui`. Three kinds: *primary* (`--accent` fill, `--on-accent` text, at most one per view), *default* (1px `--rule-strong` border, `--text`), *quiet* (no border, `--text-2`, fill on hover). Destructive actions use the default kind with `--danger` text.

**Icon button.** 24px square (28px in the toolbar), 16px icon in `--text-2`; hover `--surface-hover` and `--text`; active tool `--surface-active` and `--text`. Every icon button has a tooltip with its name and shortcut.

**Field.** 24px tall, `--surface-raised`, 1px `--rule` border, `--radius-2`. A mono label sits inside at the left in `--text-3` (`X`, `Y`, `W`, `H`, `°`); the value is mono, right-aligned. Dragging the label scrubs the value. Focus: 1px `--accent` border plus a 2px `--accent-wash` ring. Fields accept arithmetic (`240/3`) and units. A field whose value can come from a variable shows a variable button at its right on hover; while bound it shows the variable's name in the token treatment (mono `--type-label`, `--surface-active` fill, `--radius-1`, 4px side padding) with a detach button after it. Numbers with a unit (`%`) may have no letter label.

**Panel section.** A `--type-ui-strong` title row (28px) with quiet icon buttons at the right, then content. Sections are divided by one hairline. No cards, no nested boxes, no section backgrounds.

**Row** (layers, history, menus). 28px, 16px icon, label, optional mono trailing value. Hover `--surface-hover`; your selection `--accent-wash` with `--text`. Rename in place on double-click.

**Menu and popover.** Floating level. Rows as above; shortcut in mono `--text-3` at the right; groups divided by a hairline with 4px margin. Popovers close on Esc or a press outside.

**Setting row.** A setting named in `--type-ui` `--text-2` in a 72px label column, its control (select, field, color row) filling the rest of the row. Used where controls need a name rather than a one-letter field label: variable modes, scroll behavior, prototype settings, interaction details and component properties.

**Type details.** An inspector popover from the Text section's title row with a segmented row of tabs at its top (Basics, Features, and Axes for variable fonts). Basics holds the list segmented row and level, paragraph settings, vertical trim and the link; Features lists each OpenType feature as a setting row with a Default / On / Off select, then stylistic sets as 24px toggles labelled `01`–`20` in mono, hairline-bordered, `--surface-active` while on; Axes gives each axis a setting row with its field and a slider below.

**Handoff section.** The last Design section, for developer handoff, about the first selected layer. On top-level frames, components and sections, a setting row "Status" with None / Ready for dev / Completed. Then *Annotations*, a `--type-label` heading with add at the right: each annotation is its text in `--type-ui` `--text`, then its pinned properties as chips (property in `--text-2`, resolved value in mono `--text`, on `--surface-active`, `--radius-1`), with edit and remove at the right; adding or editing opens an inspector popover with the note field, a checkbox per property that applies to the layer, and Add or Save. Last, *Code*, collapsed by default behind a chevron: a segmented row CSS / SwiftUI / Compose, the code in `--type-label` mono on `--surface-raised` with a hairline border and `--radius-2`, then Copy (the language shown) and Copy SVG side by side, and for CSS the variables it uses, name in `--text` and value in `--text-2`.

**Interaction row.** A settings icon button that opens the interaction popover, the summary "trigger → action" in `--type-ui` `--text` (truncated), and a remove button at the right.

**Component property.** On a main component, each property is two rows: its name in a field labelled with the property type's icon (visible for boolean, text, instance, component for variant) with delete at the right, then a setting row for its default (or its values) with move up at the right. On an instance, each property is a setting row (checkbox, text field or select) with reset at the right while the instance sets its own value; an exposed nested instance's properties follow under its name in `--type-ui-strong`. A layer inside a main component gets the apply-property icon (component) in its section's title row; once bound, the section's first row shows the property's name in the token treatment (mono, `--surface-active`, as a bound variable) with detach at the right.

**Inspector popover.** A popover opened from an inspector row (color picker, effect settings, interaction settings, style, font, component and variable pickers): 240px wide (the inspector's content width), 12px padding, floating to the left of the panel level with its row and following the row as the panel scrolls.

**Color picker.** Saturation/brightness square 160px tall; hue and alpha sliders with a 12px track (`--radius-1`, hairline border) and an 8 × 16px square thumb with a 1px `--text` border; a segmented Hex / RGB / HSL / HSB switch; inputs with a 72px alpha field; document colors as 12px swatches. Translucent colors sit on a checkerboard of 4px cells in `--surface-raised` and `--surface-active`. Gradient stops are 8 × 16px markers on the same 12px track, the chosen one bordered in `--accent`.

**Segmented control.** A field-like 24px box of equal options (icons with tooltips, or short labels); the chosen one `--surface-active` with `--text`, the others `--text-2`.

**Export preview.** In the inspector's Export section, the selection rendered on a checkerboard in a 96px-tall box, contained, with a hairline border.

**Search list.** A search field (accent border while open) over 28px rows, eight visible, grouped under mono `--text-2` headers; rows may carry a swatch, a check mark and a mono `--text-3` detail.

**Command bar.** One 40px field, then up to eight result rows. Each result shows the command label, its id in mono `--text-3`, and its shortcut. The last row is always `Ask Claude: "<what you typed>"`.

**Find bar** (`⌘F`). Floating, at the top right of the canvas, 8px from its edges, 320px wide, 8px padding. A field row (the search field, the match count in mono `--type-label` `--text-3`, then previous, next, replace and close icon buttons), an optional replace row (field and a default *Replace all* button), then up to eight result rows (28px, layer icon and name, text matches with the matching line in `--text-2`). Esc closes it and returns focus to the canvas.

**Presentation window** (Present, `⌥⌘↩`). A window of its own that plays the prototype. The presentation screen is centered on the prototype's background (document color, not chrome) and scaled to fit, or shown at 100%. The only chrome is a 40px bottom bar in `--surface` with a top hairline: the current screen's name in `--type-ui` `--text-2` at the left; at the right a quiet *Restart* icon button, a quiet *Flows* menu button and a Fit / 100% select. Over a hotspot the pointer is a pointing hand. A click that hits nothing interactive flashes a 1px `--accent` outline around every hotspot once, fading out over `--duration-2`. Esc or closing the window stops the player. Transitions inside the prototype are the document's own motion: they run at their specified duration and easing, and with Reduce Motion they cut to the destination.

**Toolbar.** Tools in one row with hairline dividers between groups: move, frame, shape, pen, text, comment, hand. No labels; tooltips only.

**Dialog.** Modal level, 400px wide, 16px padding, title in `--type-title`, actions right-aligned with the primary action last. The wide variant, for tables such as local variables, is 800 × 520px with a close button in the title row instead of actions.

**Tooltip.** `--text` fill with `--surface` text (inverted), `--type-ui`, `--radius-2`, shows after 500ms.

**Canvas overlays.** Dimension badge: mono `--type-tag`, `--accent` fill, `--on-accent` text, square corners. Smart guides and distance lines: 1px `--danger`. Frame titles: `--type-ui` in `--text-2` above the frame, cut off at the frame's width; a frame narrower than 64px on screen shows none, so a zoomed-out page is not covered in names. Overlays keep a constant screen size at every zoom level. Selection outlines and hover: 1px `--accent`. Resize handles: 8px squares, `--surface-raised` fill, 1px `--accent` border. Vector anchors: 6px squares in the same treatment, filled `--accent` when selected. Bezier handle ends and shape knobs (corner radius, arc start, end and ratio, point count, star ratio): 4px dots, same treatment; knobs show only on a single selected shape at least 64px wide and tall on screen, corner-radius knobs sit at least 12px inside their corner and the point-count knob 12px inside the top point. Rulers: 24px thick on `--surface`, ticks 8px in `--rule-strong`, labels mono `--type-tag` in `--text-2`, your selection's extent shaded `--accent-wash`. Eyedropper loupe: 9 × 9 magnified screen pixels of 12px each, hanging 16px below and right of the pointer (flipped to stay on the canvas), a 1px `--rule-strong` border, the picked pixel ringed by 1px `--text` outside and 1px `--surface-raised` inside, and its hex in a dimension badge underneath. Prototype mode (shift-E, or the inspector's Design / Prototype switch): connection noodles are 2px curves leaving the side of the source facing the destination and entering the near side of the destination frame, with an 8px arrowhead; `--accent` for connections of your selection and the one being dragged, `--text-3` for the rest, and the selected connection 4px wide; a press within 8px of a noodle selects it. The connection handle is a 12px `--accent` circle with a 2px `--surface-raised` ring, 12px right of the middle of your selected layer's right edge. Flow starting points are tags above the frame's title: `--accent` fill, a 12px play icon and the flow's name in mono `--type-tag` `--on-accent`, tag height and padding as the dimension badge. Grid auto layout: a selected grid shows its track edges as 1px `--rule-strong` lines; dragging into or within a grid shows them too and fills the target cell with `--accent-wash` inside a 1px `--accent` outline. Dev Mode marks are canvas chrome, never exported or presented: a frame's status follows its title, 8px after it, as a badge the dimension badge's height and padding with a 12px check icon and the label in mono `--type-tag`, a `--surface-raised` fill and a 1px outline, in `--success` for Ready for dev and `--text-2` for Completed. An annotated layer has a pin at its top-right corner, 4px out: an 18px `--surface-raised` square with a 1px `--rule-strong` outline (`--accent` while open) and a 12px text icon in `--text-2`, further pins of the same layer 4px apart to its right. Hovering or clicking a pin shows its note 4px below it on the floating level, 240px wide with 8px padding: the note in `--type-ui` `--text`, then each pointed-out property in mono `--type-tag`, its name in `--text-2` and value in `--text`. Vector edit mode has three tools, chosen with V, P and B (no toolbar slot): move, pen and paint bucket (both crosshair). A selected segment is drawn 2px in `--accent`; the paint bucket's hovered region is filled `--accent-wash` inside a 1px `--accent` outline; several points at one spot (a vector network's junction) show as one anchor. A selected layer with a progressive blur shows the ramp as a 1px `--accent` line between 6px anchor squares, the full-strength end filled.

**Asset tile** (Assets panel). Two columns with an 8px gap inside the panel padding. A 64px tall thumbnail well in `--canvas` with `--radius-2`, the component drawn centered and scaled to fit with 8px inset, then the name in `--type-ui` `--text-2` (one line, truncated). Hover: the well gets a 1px `--rule-strong` outline; pressed or dragging: `--accent`. Groups (page, then each `/` folder in names) are headed by a 28px row in `--type-label` `--text-2`.

**Libraries.** Other projects linked as libraries appear in the Assets panel after the file's own components, one group per library headed by its name, with the same asset tiles. When a library has changed components, styles or variables this file uses, a 6px `--accent` square follows the *Assets* name in the panel's title row and a row at the top of the Assets panel reads `N library updates` in `--text-2` with a quiet *Review* button. The *Libraries* dialog (Assets panel, File menu, command bar) lists each linked library as name in `--type-ui`, folder and counts in mono `--type-label` `--text-2`, and a missing folder in `--danger`; per library a default *N updates* button opens the list of updates (a checkbox and name per update) with *Update selected* and *Update all*, and a quiet destructive *Unlink*. *Link a library…* opens the system folder picker.

**Empty states.** One line of `--type-body` in `--text-2` and one quiet button. No illustration.

**Icons.** One set: 16px grid, 1.5px stroke, square caps, no fill, `currentColor`. No emoji and no two-tone icons.

## 9. Motion

Motion explains what changed and who changed it. It never decorates.

| Token | Value | Use |
|---|---|---|
| `--duration-1` | 80ms | Hover, press, focus |
| `--duration-2` | 160ms | Popovers, menus, panel collapse, selection outline appearing |
| `--duration-3` | 240ms | Viewport moves (zoom to fit, follow, jump to layer) |
| `--ease` | `cubic-bezier(0.2, 0, 0, 1)` | Everything |

- **Remote cursors** are interpolated between updates so they glide; never teleport one except across pages.
- **Agent cursors travel.** Before an agent changes an object, its cursor moves to it (120–240ms depending on distance), so the eye arrives before the change does. Batch edits of more than 20 objects skip per-object travel: the cursor goes to the group's bounds and the tag counts up.
- **Canvas edits are never animated.** An object changes at once whoever changed it; only the presence outline fades in.
- **No loops.** No shimmer, pulse, spinner or typing dots. Work in progress is shown by the mono status line and its changing count.
- **Reduced motion:** all durations become 0; remote cursors still update position; viewport moves cut.

## 10. Voice and copy

- Plain, short, declarative. Name the thing and the action: "Rename layer", "Detach style", "Revert run".
- Sentence case, no exclamation marks, no trailing periods on labels and buttons.
- The agent is called by its name, **Claude**, and described with the same verbs as a person: "Claude renamed 14 layers", "Ana moved Frame 3". Never "AI-generated", "magic" or "smart".
- Agent messages are held to the same standard as the interface: what it did, what it could not do, what it needs. No greetings, no apologies, no enthusiasm.
- Errors say what happened and what to do next: "Font Söhne is missing. Replace it or install it." Never a bare code.
- Numbers always carry units in mono: `24px`, `120%`, `8 layers`.

## 11. Accessibility

- `--text` and `--text-2` meet 4.5:1 on every surface token in both themes. `--text-3` does not, and is limited to placeholders and disabled states.
- Focus is always visible: 1px `--accent` border plus 2px `--accent-wash` ring; never removed.
- Every command is reachable by keyboard through the command bar, and every panel by `F6` cycling.
- Actors are never identified by color alone: the name tag, the agent's square marker and the avatar shape carry the same information.
- Hit targets are at least 24 × 24px.
- Presence changes are announced to assistive technology as text: "Claude is editing Frame 3".

## 12. Do and don't

**Do**
- Draw the agent with the Actor component and nothing more.
- Give every new control a command first, then a place in the interface.
- Keep chrome neutral; let the file and its participants carry all color.
- Set every value and machine name in mono.
- Separate with hairlines and space.

**Don't**
- Add an "AI" button, badge, color or icon to a feature.
- Let the agent change something without its cursor and selection showing where.
- Put the agent in a chat bubble, or people in a different message style from the agent.
- Add a shadow, a card or a rounded container inside a docked panel.
- Introduce a third font weight, a second accent or a size above 16px.
