# DESIGN.md

The design system for the misketch client: a design tool with an infinite canvas where one person and their AI agent, Claude, work on the same file with the same abilities. There are no roles and no collaborators.

Everything here is a rule for the client's own interface. Token names are written as CSS custom properties for notation only; map them one-to-one onto whatever the UI layer uses. No value outside this file may appear in the interface.

---

## 1. Point of view

**One canvas, two hands.** misketch is one person working with their agent. Claude is not a feature of the tool; it is the other participant in the file. It has a cursor, a name tag, a selection and an entry in the history. Anything you can do, Claude can do, through the same commands, and you can watch it happen.

The brief that every screen is held to:

| | |
|---|---|
| **Signature** | *Presence.* Claude is drawn as an actor: a cursor, a name tag and a selection outline in its color. It appears on the canvas, in the layer list, in the inspector, in the history, in threads and in comments. |
| **Support 1** | *Two hands.* The interface is paper, ink and greys. Color belongs to the work on the canvas and to the two in the file: you in green, Claude in orange. |
| **Support 2** | *Instrument type.* Monospace for every measurement, coordinate, token name, shortcut and status. Hairlines instead of boxes. |
| **Borrowed** | The restraint of a sober professional document: small type, one weight, plain declarative words. |
| **Refusals** | 1. No "AI look": no sparkles, wands, glows, shimmer, gradient text or purple reserved for the agent. 2. No agent-only surface: no feature that exists only in a chat sidebar. 3. No shadows, glass or rounded cards on docked panels. |

## 2. Parity rules

These are product rules that shape the interface. They outrank visual preferences.

1. **One command set.** Every change to a file is a named command (`frame.create`, `layer.rename`, `fill.set`). Menus, shortcuts, the command bar and the agent all call the same commands. If a control has no command, the agent cannot do it, so the control is not allowed to exist.
2. **Nothing invisible.** While Claude works, its cursor moves, its selection shows on the canvas and what it builds appears as it builds it. It never edits a file "in the background" of an open view.
3. **One history.** Every entry names its actor. Undo is per actor: your undo never reverts Claude's work. Any of Claude's runs can be reverted as one step.
4. **Always identifiable.** Parity is about ability, not identity. An agent is always marked as an agent (section 7), and nothing else takes the agent marker.
5. **Addressed in threads.** You reach Claude in a thread: in the *Agent* tab, in a comment pinned on the canvas (a thread anchored to a point or a layer) or from the command bar. Its replies appear in the same places. Every thread action is also a command (`thread.new`, `thread.stop`), so the command bar and the agent reach it without the panel.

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

One accent, used only for *your own* interaction state. It is your color: `--presence-you` made deep enough (light) or bright enough (dark) to read on chrome. Beside Claude's orange it makes the two hands of the file.

| Token | Light | Dark | Role |
|---|---|---|---|
| `--accent` | `#17804A` | `#6CC287` | Your selection outline and handles, focus ring, primary button, links, the tool in your hand |
| `--accent-wash` | `rgba(23,128,74,.12)` | `rgba(108,194,135,.18)` | Your selection fill, marquee, selected row tint, your message in a thread |
| `--on-accent` | `#FFFFFF` | `#100F0A` | Text on an accent fill |

### 3.3 Presence

The actors' colors. Tag text is always `--presence-ink` (`#17140F`) in both themes; both colors keep at least 4.5:1 against it.

| Token | Value | Used for |
|---|---|---|
| `--presence-agent` | `#F2662B` | Every agent actor: cursor, name tag, selection outline, markers. Reserved: nothing else uses it |
| `--presence-you` | `#5FA868` | You, where an author is marked beside Claude: the history marker, the comment pin and your anchor in the mark |

Every agent actor is named Claude and shares `--presence-agent`: one joins the file per working thread, and its status line and its thread tell them apart.

### 3.4 Status

| Token | Light | Dark | Role |
|---|---|---|---|
| `--danger` | `#C9321F` | `#F0705E` | Destructive actions, errors |
| `--warning` | `#9A6A00` | `#E0B040` | Conflicts, missing fonts, detached styles |
| `--success` | `#2F7D3B` | `#6FBF7A` | Saved, published, checks passed |

Status colors mark text and 1px outlines, with a matching icon. Never use color alone and never fill a large area with them.

### 3.5 Rules

- No gradients anywhere in chrome.
- Presence and accent colors never appear as decoration. They show who: your selection and the tool in your hand, Claude's cursor and outlines, and the two anchors of the mark (section 8, *Mark*).
- The canvas shows the user's colors unaltered: no tint, overlay or dimming on content, except the 40% dim outside an isolated frame.

## 4. Typography

### 4.1 Families

- `--font-ui`: **Geist**, then `system-ui`, sans-serif. Weights 400 and 500 only.
- `--font-mono`: **Geist Mono**, then `ui-monospace`, monospace. Weight 400 only, tabular figures.

### 4.2 Scale

One scale. Nothing in the client is larger than 16px except content on the canvas and the wordmark.

| Token | Font | Size / line | Weight | Tracking | Use |
|---|---|---|---|---|---|
| `--type-wordmark` | UI | 28 / 32 | 500 | 0 | The name beside the mark, on the welcome page and in About; nothing else |
| `--type-title` | UI | 16 / 24 | 500 | -0.16px | Dialog titles, empty-state heading |
| `--type-body` | UI | 13 / 20 | 400 | 0 | Thread messages, comments, dialog text |
| `--type-code` | Mono | 13 / 20 | 400 | 0 | Inline code in a reply of Claude's |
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
| Thread row (two lines of 16px plus 4px above and below) | 40px |
| Control height (button, field, select) | 24px in panels, 28px in dialogs |
| Icon size / hit target | 16px / 24px minimum, 28px in toolbars |
| Panel padding | 12px horizontal, 8px between groups, hairline + 12px between sections |
| Layer indent per level | 16px |
| Right panel width | 264px at first, between 264px and 480px |
| Composer | Text area of 2 to 8 lines of `--type-body` with 8px padding; a row of 24px controls under it, 4px from the box's sides and bottom |
| Your message in a thread | A block with 8px padding |
| Step row | 24px |
| Comment popover | 264px wide; its messages at most 320px tall |
| *Jump to Claude* | 24px tall, as wide as its words; 96px of canvas is kept for it when it is placed |

### 5.2 Radius

| Token | Value | Use |
|---|---|---|
| `--radius-0` | 0 | Docked panels, top bar, rows, canvas badges |
| `--radius-1` | 3px | Name tags, checkboxes, color swatches, layer tags, inline code |
| `--radius-2` | 4px | Buttons, fields, row hover fills, your message in a thread, the composer box |
| `--radius-3` | 8px | Popovers, menus, dialogs, floating toolbar |

No pills and no fully round shapes except avatars and your actor marker.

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
│ top bar 40px: mark · file · page ▾                      update · zoom│
├──────────┬──────────────────────────────────────────┬────────────────┤
│ layers   │                                          │ Design ·       │
│ 240px    │                  canvas                  │ Prototype ·    │
│          │                                          │ Agent          │
│ ──────── │             ┌──────────────┐             │ 264–480px      │
│ history  │             │   toolbar    │             │                │
└──────────┴─────────────┴──────────────┴─────────────┴────────────────┘
```

- **Canvas** fills everything not taken by a panel. It is the only region with color. A 1px dot grid in `--rule` appears from 400% zoom; rulers are optional and off by default.
- **Top bar** (40px): the live mark (section 8, *Mark*), then the file name and page switcher at the left; at the right, only the zoom level in mono, with the update affordance before it while there is one. On macOS, dragging empty top bar space more than 4px moves the window and a double-click there does the system's title bar action; a click stays a click.
- **Project tabs**: a project window holds one or more projects, the app's own tabs (not the system's). With two or more, a 28px strip under the top bar in `--surface` with a `--rule` hairline below shows one tab per project, sharing the width equally, divided by hairlines. Each tab shows the project name centered in `--type-ui`, truncated; the shown project's tab is `--surface-raised` with `--text`, the others `--text-2` (hover `--surface-hover`). A tab whose project has a thread at work in the background carries the agent's 6px square marker after its name. A quiet close icon button appears at a tab's left on hover; middle-click also closes. Pressing a tab shows that project (tabs act on press, as system tabs do). New and opened projects become tabs of the current window; Move tab to new window and Merge all windows split and join them. With one project there is no strip. Quitting keeps the open windows and their tabs: the next launch reopens the same projects as tabs in the same order and windows, each showing the tab it showed (a project whose folder is gone is left out, silently); `misketch <folder>` opens that project instead, and when every tab was closed before quitting, launch reopens the last project as before.
- **Left panel** (240px, resizable 200–400): *Layers* above, *History* below, split by a draggable hairline. The upper region has two modes, *Layers* and *Assets*: both names sit in its title row, the current one in `--text`, the other in `--text-2` (hover `--text`); click a name to switch. No tabs, no underline.
- **Right panel** (264px at first; resizable 264–480px by dragging the hairline on its left edge): one 28px title row names three modes, *Design* (how the selection looks), *Prototype* (what it does when the prototype is played) and *Agent* (your threads with Claude), switched exactly as *Layers* and *Assets* are: the current one in `--text`, the others in `--text-2` (hover `--text`). *Design* and *Prototype* sit at the left; *Agent* stands apart at the row's right end, inset 12px as the left names are. While any thread works or needs an answer, a 6px `--presence-agent` square follows the *Agent* name, 4px after it, whichever mode shows. *Design* and *Prototype* are the Inspector for the current selection; *Agent* takes the panel's full height, and the canvas stays as the last Inspector mode left it. The title row stays put while the content scrolls. Where the hairline is left when a drag ends is kept app-wide, as the window's size and place are (it suits this machine's screen, not one project): every project window opens with it, after a restart too.
- **Agent mode**: the project's conversations with Claude, kept and many. Two views share a 28px header row under the mode names and one composer at the bottom (section 8, from *Thread row* to *Asking about a selection*):
  - *List*: the header reads `Threads` in `--type-ui-strong` with a quiet *MCP servers…* icon button (settings) at the right; under it a 28px *New thread* row, then one thread row per thread, scrolling. Sending from the composer here starts a new thread and opens it.
  - *Open thread*: the header holds a quiet back icon button (chevron left, tooltip `Back to threads`) at the left, placed 8px from the panel edge so its icon lines up with the 12px padding, then the thread's title in `--type-ui-strong`, truncated (`New thread` in `--text-2` until the first message), then a quiet *More* icon button at the right with *Rename*, *Show comment* (pinned threads), *Follow* (while its actor is in the file), *Stop* (while it works), a hairline, *Project brief…* and *MCP servers…*, a hairline and *Delete thread…*. Then the messages, then the composer.
  - *Rename* turns the title into a field in place (Field treatment, 24px); Enter saves, Esc cancels. Double-click on the title does the same. *Delete thread…* opens a dialog (section 10 has the copy); it is disabled while the thread works.
  - Opening a thread from the list, the command bar, a layer menu or a comment's *Open thread* switches the right panel to *Agent* and shows the open view; back returns to the list with that thread's row selected.

- **Toolbar**: floating, bottom center, 40px tall, one row of tools. It is the only floating element present at rest.
- **Command bar** (`⌘K`): floating, top center, 560px wide. Runs any command by name and takes a plain-language request for Claude in the same field: `↩` starts a new thread, `⌘↩` continues the open one.
- Both side panels collapse with `⌘\`. With panels hidden, presence, toolbar and command bar still work, so the canvas alone is a complete interface.
- Minimum window 960 × 600. Below 1200px wide the right panel overlays the canvas instead of pushing it.

## 7. Actors and presence (the signature)

One component, **Actor**, draws every participant: you and Claude.

### 7.1 Parts

| Part | Spec |
|---|---|
| **Cursor** | A 16px arrow filled with the actor's presence color, 1px `--surface-raised` outline. Your own cursor is the system cursor, so only agents' cursors are drawn. |
| **Name tag** | Attached 12px right and 14px below the cursor tip. Height 18px, padding 0 6px, `--radius-1`, presence color fill, `--presence-ink` text in `--type-tag`. |
| **Selection** | 1px outline in the presence color around what an agent has selected, plus the name tag at the outline's top-left. No handles: handles belong only to your own selection. |
| **Avatar** | 20px with a 2px ring in the presence color: a circle for you, a rounded square for Claude. It marks a comment pin's author. |

### 7.2 Marking an agent

An agent uses the Actor component unchanged, with three fixed differences:

- its color is always `--presence-agent`;
- its name tag starts with a 6px solid square in `--presence-ink` before the name;
- its avatar is a rounded square (`--radius-2`) instead of a circle.

Nothing else. No icon of a robot, star or spark.

### 7.3 Status line

A name tag may carry a short status after the name, separated by a middle dot, in the same mono type:

`■ Claude · reading Header` `■ Claude · drafting 8 layers` `■ Claude · creating 12 layers` `■ Claude · needs an answer`

While more than one thread works, the tag names its thread before the status, the title cut to 24 characters with `…`: `■ Claude · Tidy header · creating Nav`.

An agent actor is in the file only while its thread works or waits on an answer. It joins when the run starts (its cursor appears at its first target) and leaves when the run ends.

| State | Canvas | Tag |
|---|---|---|
| Reading | 1px *dashed* outline in the presence color on the layers being inspected | `reading <layer name>` for one layer, `reading N layers` for more |
| Drafting | Claude is still writing a new tree of layers: the cursor moves to where its first frame goes once that is known | `drafting N layers`, counting up |
| Editing | Solid 1px selection outline; changes appear as they are made | The activity (`creating 12 layers`, `renaming Header`), or `editing` |
| Waiting on you | Cursor stays at the object in question until you answer in the thread or dismiss the question | `needs an answer`, and a thread message |
| Done | Outline clears after 600ms | `done · N changes` for 4s; then cursor and tag fade out and the actor leaves |
| Stopped or failed | Outline clears at once | `stopped` for 4s; then cursor and tag fade out and the actor leaves; reason in the thread |

A thread that waits for a free slot (`waiting`) has no actor in the file, so no cursor.

**Activity words.** While an agent works, its tag and its thread name what it is doing, from the command it runs: `reading`, `drafting`, `creating`, `renaming`, `moving`, `resizing`, `styling`, `deleting`, `editing`, each followed by the layer's name for one layer or `N layers` for more. A command with no layer target reads `editing`; work outside the file (reading the project folder, searching the web) reads `working` on the tag, while the steps line names the tool (section 8, *Steps line*).

### 7.4 Presence beyond the canvas

- **Layers:** a row selected by an agent shows a 2px `--presence-agent` bar on its left edge.
- **Inspector:** a field an agent is changing shows a 1px `--presence-agent` outline and its tag above it; the field is read-only for you until it releases it.
- **History:** each row is `actor marker · command label · time`, the label followed by what it changed where that is a layer (`Move · Sign up`, `Delete · 3 layers`), the time written as a thread row writes it (section 8). History is kept with the project, so undo and *Revert run* work after misketch restarts; it is dropped when the file changed elsewhere. An agent run is one collapsible group headed by the request that started it, with **Revert run** on hover, and **Stop** on hover while the run works and a thread owns it (an MCP client's run has no Stop: the client decides when it stops). Entries keep their actor's marker and name after the actor has left the file, and Revert run keeps working.
- **Threads and comments:** your messages are a quiet filled block and Claude's replies are plain text, with no avatar or name (section 8, *Open thread*). A reply carries its steps line and, after a run that changed the file, the controls over that run.
- **Follow mode:** following an agent actor frames your viewport with a 2px border in its color and a tag reading `following Claude · esc to stop`. It ends when the actor leaves the file.

### 7.5 Control

Shown wherever an agent run is visible (open thread, thread row menu, comment popover, history group): **Stop**, **Revert run**, **Follow**.

- **Stop** acts on one thread: the one whose run it is shown with. Stop on a history run group stops that run's thread; `thread.stop` (`⌘.`) stops the open thread, so only the open thread's More menu shows `⌘.` next to Stop. Stopping a waiting thread cancels its request before it starts. A run whose Claude Code process has not stopped 5s after Stop is ended by misketch: the run ends as stopped, with a problem that says so (section 10), and its slot goes to the next thread.
- `Esc` twice stops every thread you started, in every window (`agent.stop`, *Stop all threads*).
- **Revert run** reverts one run as one step, whether or not its actor is still in the file.
- **Follow** follows that thread's actor; it is offered only while the actor is in the file: under the working reply, in the thread row and open thread menus, and on a working run's history group.
- **Dismiss** on a `needs an answer` question ends the wait without answering: the cursor fades out and the actor leaves.

## 8. Components

**Button.** 24px tall, `--radius-2`, `--type-ui`. Three kinds: *primary* (`--accent` fill, `--on-accent` text, at most one per view), *default* (1px `--rule-strong` border, `--text`), *quiet* (no border, `--text-2`, fill on hover). Destructive actions use the default kind with `--danger` text.

**Icon button.** 24px square (28px in the toolbar), 16px icon in `--text-2`; hover `--surface-hover` and `--text`; a toggled state `--surface-active` and `--text`; the toolbar's active tool `--accent` fill with an `--on-accent` icon, the tool in your hand. Every icon button has a tooltip with its name and shortcut.

**Field.** 24px tall, `--surface-raised`, 1px `--rule` border, `--radius-2`. A mono label sits inside at the left in `--text-3` (`X`, `Y`, `W`, `H`, `°`); the value is mono, right-aligned. Dragging the label scrubs the value. Focus: 1px `--accent` border plus a 2px `--accent-wash` ring. Fields accept arithmetic (`240/3`) and units. A field whose value can come from a variable shows a variable button at its right on hover; while bound it shows the variable's name in the token treatment (mono `--type-label`, `--surface-active` fill, `--radius-1`, 4px side padding) with a detach button after it. Numbers with a unit (`%`) may have no letter label.

**Panel section.** A `--type-ui-strong` title row (28px) with quiet icon buttons at the right, then content. Sections are divided by one hairline. No cards, no nested boxes, no section backgrounds.

**Row** (layers, history, menus). 28px, 16px icon, label, optional mono trailing value. Hover `--surface-hover`; your selection `--accent-wash` with `--text`. Rename in place on double-click.

**Menu and popover.** Floating level. Rows as above; shortcut in mono `--text-3` at the right; groups divided by a hairline with 4px margin. Popovers close on Esc or a press outside.

**Setting row.** A setting named in `--type-ui` `--text-2` in a 72px label column, its control (select, field, color row) filling the rest of the row. Used where controls need a name rather than a one-letter field label: variable modes, scroll behavior, prototype settings, interaction details and component properties.

**Type details.** An inspector popover from the Text section's title row with a segmented row of tabs at its top (Basics, Features, and Axes for variable fonts). Basics holds the list segmented row and level, paragraph settings, vertical trim and the link; Features lists each OpenType feature as a setting row with a Default / On / Off select, then stylistic sets as 24px toggles labelled `01`–`20` in mono, hairline-bordered, `--surface-active` while on; Axes gives each axis a setting row with its field and a slider below.

**Handoff section.** The last Design section, for developer handoff, about the first selected layer. On top-level frames, components and sections, a setting row "Status" with None / Ready for dev / Completed. Then *Annotations*, a `--type-label` heading with add at the right: each annotation is its text in `--type-ui` `--text`, then its pinned properties as chips (property in `--text-2`, resolved value in mono `--text`, on `--surface-active`, `--radius-1`), with edit and remove at the right; adding or editing opens an inspector popover with the note field, a checkbox per property that applies to the layer, and Add or Save. Last, *Code*, collapsed by default behind a chevron: a *Language* select (CSS, HTML, React, SwiftUI, Compose), the code in `--type-label` mono on `--surface-raised` with a hairline border and `--radius-2`, then Copy (the language shown) and Copy SVG side by side, for HTML and React a default *Save to exports* under them (`code.export`: the file and its images, in the project's `exports/`), and for CSS the variables it uses, name in `--text` and value in `--text-2`. The well shows at most 200 lines, each cut at 200 characters, then `N more lines` in `--text-3`; Copy takes all of it.

**Interaction row.** A settings icon button that opens the interaction popover, the summary "trigger → action" in `--type-ui` `--text` (truncated), and a remove button at the right.

**Component property.** On a main component, each property is two rows: its name in a field labelled with the property type's icon (visible for boolean, text, instance, component for variant) with delete at the right, then a setting row for its default (or its values) with move up at the right. On an instance, each property is a setting row (checkbox, text field or select) with reset at the right while the instance sets its own value; an exposed nested instance's properties follow under its name in `--type-ui-strong`. A layer inside a main component gets the apply-property icon (component) in its section's title row; once bound, the section's first row shows the property's name in the token treatment (mono, `--surface-active`, as a bound variable) with detach at the right.

**Inspector popover.** A popover opened from an inspector row (color picker, effect settings, interaction settings, style, font, component and variable pickers): 240px wide (the inspector's content width), 12px padding, floating to the left of the panel level with its row and following the row as the panel scrolls.

**Color picker.** Saturation/brightness square 160px tall; hue and alpha sliders with a 12px track (`--radius-1`, hairline border) and an 8 × 16px square thumb with a 1px `--text` border; a segmented Hex / RGB / HSL / HSB switch; inputs with a 72px alpha field; document colors as 12px swatches. Translucent colors sit on a checkerboard of 4px cells in `--surface-raised` and `--surface-active`. Gradient stops are 8 × 16px markers on the same 12px track, the chosen one bordered in `--accent`.

**Segmented control.** A field-like 24px box of equal options (icons with tooltips, or short labels); the chosen one `--surface-active` with `--text`, the others `--text-2`.

**Select.** A field-like 24px box (`--surface-raised`, 1px `--rule` border, `--rule-strong` on hover, `--radius-2`, 8px left and 4px right padding): the chosen option in `--type-ui` `--text` (none chosen: `Mixed` in `--text-3`) and a 16px chevron down in `--text-2`. It opens a menu of the options with the chosen one checked. *Quiet kind*, for a compact row where a box would be noise (the composer's model and thinking): no border and no fill at rest, label in `--text-2`, hover `--surface-hover` with `--text`, `--surface-active` while open, as wide as its label; the top bar's page switcher treatment. A quiet select always has a tooltip naming what it chooses.

**Export preview.** In the inspector's Export section, the selection rendered on a checkerboard in a 96px-tall box, contained, with a hairline border.

**Search list.** A search field (accent border while open) over 28px rows, eight visible, grouped under mono `--text-2` headers; rows may carry a swatch, a check mark and a mono `--text-3` detail.

**Command bar.** One 40px field, then up to eight result rows. Each result shows the command label, its id in mono `--text-3`, and its shortcut. With nothing typed, the commands you ran from it last come first (up to three), then, with layers selected, *Ask Claude about this*, *Rename layer*, *Duplicate*, *Group selection*, *Add auto layout*, *Create component* and *Copy as PNG*, then the rest. The last row is always `Ask Claude: "<what you typed>"`, with `new thread` in its id column and `↩` as its shortcut: it starts a new thread. Holding ⌘ turns it into continuing the thread open in *Agent*: the id column reads `in <thread title>` (truncated) and the shortcut `⌘↩`; if that thread works, the request queues there. With the list shown there is no open thread, and ⌘ changes nothing. Either way the *Agent* tab then shows that thread, so the request and its reply are in view.

**Thread row.** 40px, 12px side padding, 4px above and below, two lines:

1. The title in `--type-ui` `--text`, truncated, preceded for a pinned thread by a 12px pin icon in `--text-2` and 4px; at the right the time of last activity in mono `--type-label` `--text-2`: `14:05` today, `Mon` within the week, `3 Dec` before.
2. The status line in mono `--type-label` `--text-2`, truncated. While the thread works: the agent's 6px square marker in `--presence-agent`, 4px, then `<activity> · N changes · Ns` (`editing · 4 changes · 12s`; past a minute `1m 12s`); the activity truncates first, the count and time always show. Otherwise one of `waiting`, `needs an answer` (in `--text`, so it reads first without relying on color), `stopped`, `N changes` (all of the thread's runs) or `no changes`.

Hover `--surface-hover`, and the time gives way to a quiet *More* icon button with *Open*, *Rename*, *Show comment* (pinned threads), *Follow* (while its actor is in the file), *Stop* (while it works; no shortcut, since `⌘.` stops the open thread), a hairline and *Delete thread…*; right-click opens the same menu. Selected (the thread you opened last, or the keyboard highlight) `--accent-wash` with the title in `--type-ui-strong`. Click opens the thread; double-click renames in place. Order: working threads, newest start first; then waiting threads in the order they will start; then all others by last activity, newest first. A row keeps its place while hovered, focused or renaming, and moves only when its state changes. The *New thread* row above the list is a Row: plus icon, `New thread`, `⌥⌘N` in mono `--text-3`. With no threads, the list holds the empty state line (section 10) and no button: the composer under it is the action. While something is selected, the quick actions (*Asking about a selection*) stand under that line as 28px rows named as their commands are; with nothing selected, the three example requests of section 10 do, here and in an empty thread, each a 28px row of its own words. Pressing an example puts its words in the composer, to change before sending (`thread.example`). While Claude Code cannot be found, the empty state line reads the problem instead (what is wrong and what to do); with threads, the problem stands under the *New thread* row as a problem line (the 16px warning icon, 4px, then the text in `--type-body` `--danger`; 12px side padding, 8px above and below), above the rows.

**Open thread.** Messages 16px apart, 12px side padding, kept scrolled to the newest while a reply streams. No avatar, name or header: the shape says who wrote. Hovering a message shows its time as a tooltip (`14:05`, with the date before today).

- *Your message*: a block filled `--accent-wash`, your color, `--radius-2`, 8px padding: the text in `--type-body` `--text` with its layer tags, and 8px under it the reference images it carried.
- *Claude's reply*: plain text in `--type-body` `--text`, no fill and no border, with light formatting only: paragraphs 8px apart; bulleted and numbered lists, items 4px apart with the marker in `--text-2` in a 16px column; bold in weight 500; inline code in `--type-code` on `--surface-active` with `--radius-1`. No headings, tables, quotes or images; anything else shows as written. A problem is `--danger` text after a 16px warning icon.

Under a reply, 4px apart, whichever apply:

- The *Steps line*.
- Under a working reply, quiet *Follow* and *Stop*. A waiting thread shows instead the waiting sentence (section 10) in `--type-body` `--text-2`, with *Stop* on a row under it.
- After a run that changed the file, quiet *Show changes* (selects the layers the run touched that still exist), *View in history*, *Compare* and *Revert run*; once reverted, only *View in history*.
- On a reply that asks a question: quiet *Dismiss*. Answering is sending a message.
- On the latest reply, when its run stopped or failed: quiet *Retry*, which sends the same request again in this thread with the thread's current model and thinking. It is disabled while Claude Code cannot be found.

Controls are quiet buttons 4px apart, shifted 8px left so their labels line up with the text, wrapping when the panel is narrow. *Queued messages* follow the working reply in sending order: your message block with its text in `--text-2`, and under it `queued` in mono `--type-label` `--text-2` and quiet *Cancel*, which removes it unsent. When the run ends, the first queued message is sent and becomes an ordinary message. A thread with no messages shows the empty state line.

**Steps line.** Under each reply of Claude's whose run called a tool or changed the file, in the open thread and the comment popover. A step is one tool call. It is one line of mono `--type-label` `--text-2`.

- While the run works: the agent's 6px square marker, 4px, then the current step's label and its running time (`creating Header · 12s`); once there is more than one step, `N steps · ` comes before the label. The label truncates first. Before the first step the label is `working`.
- When the run is over: `N steps · M changes · 48s` (`no changes` for none, `· reverted` after a revert). Where the panel is too narrow for it, it wraps onto a second line rather than cut a word.
- Pressing the line expands or collapses the steps (collapsed at first); a 16px chevron leads it (right collapsed, down expanded) while there are steps to show. Hover `--surface-hover`, `--radius-2`.
- Each step is a 24px row: a 16px state mark (the agent's 6px square while it runs, a check in `--text-2` when done, the warning icon in `--danger` when failed), 4px, the label in `--text`, truncated, and its duration at the right (`0.4s`, `12s`, `1m 12s`). A failed step adds its error under the row in `--danger`, at most two lines.
- When the run's cost and tokens are known, a last line under the open list reads `$0.12 · 18.2k tokens`.

A step's label is, for misketch's own tools, the activity words of section 7.3 (`creating 12 layers`); for another MCP server's tool, `<server> · <tool>`; for Claude Code's own tools, the tool's name and its main argument (`WebSearch "grid systems"`, `Read tokens.json`). No spinner, bar or loop.

**Composer.** One component, at the bottom of both Agent views (12px side padding, 12px below) and in the comment popover. A box (`--surface-raised`, 1px `--rule` border, `--radius-2`; while typing a 1px `--accent` border and the focus ring) holding, from the top: the reference images (8px from the box's edges), the text area, and the bottom row.

- *Text area*: `--type-body` with 8px padding, at least two lines and at most eight, then scrolling. `↩` sends, `⇧↩` breaks the line. Layer tags sit inside the text.
- *Bottom row*: 24px controls 4px apart, 4px from the box's sides and bottom. At the left: *Attach image* (icon button, image icon; opens the system file picker), *Tag layers* (icon button, target icon; shown active while pick mode is on), the model select and the thinking select. At the right: *Send*, a 24px primary icon button (arrow up, tooltip `Send` `↩`, disabled while empty). While the thread works it becomes *Stop* (the same button with a stop icon); `↩` then queues the message.

Placeholder: `Ask Claude in a new thread · @ tags a layer` in the list, `Ask Claude · @ tags a layer` in an open thread, `Ask after this run · @ tags a layer` while it works; in the comment popover `Comment for Claude · @ tags a layer` for a new comment and `Reply · @ tags a layer` after.

| Select | Tooltip | Options | Trigger reads |
|---|---|---|---|
| Model | `Model`, followed once Claude Code has reported it by the model id of the thread's last run (`Model · claude-opus-4-5`) | Fable, Opus, Sonnet, Haiku | The option (`Opus`) |
| Thinking | `Thinking` | Low, Medium, High, Extra high, Max | The option (`Extra high`) |

Where the row is too narrow, the selects' labels truncate. In an open thread they set that thread's choice, used from its next message on; a working run keeps the one it started with. In the list they set the choice for the next new thread. A new thread takes the last choice; before any choice, Opus and Medium.

**Layer tag.** A layer named inside a message as one unit of its text: a space, the layer's name (cut to 32 characters with `…`), a space, in `--type-body` `--text` on a `--surface-active` fill with `--radius-1`. One tag may stand for several layers and then reads `N layers`. A message holds any number. In a composer the caret steps over a tag, a selection takes it whole, and Backspace or Delete removes it whole. In a sent message a tag is pressable (pointing hand): pressing selects its layers that still exist, hovering outlines them on the canvas with the 1px `--accent` hover outline; a tag whose layers are all gone reads in `--text-2` and does nothing.

**Layer picker.** Typing `@` in a composer opens it on the floating level, 240px wide, 4px above the caret's line (below it where there is no room above), its left edge at the `@` and kept inside the window. Rows are 28px: the 16px type icon in `--text-2`, 8px, the layer's name in `--type-ui` `--text`, truncated, and at the right its parent's name in `--type-ui` `--text-3`, truncated to at most half the row. It lists the layers of your page, eight rows visible and then scrolling; letters after `@` filter them as the command bar filters commands, and the first match is highlighted (`--surface-hover`). Up and Down move, Enter or Tab puts the tag where the `@` was, Esc closes only the picker; with no match it closes.

**Pick mode.** *Tag layers* turns your next clicks into tags: a click on a layer on the canvas or in the layer list adds its tag at the caret instead of selecting it, and the pointer over the canvas is a crosshair. It lasts until Esc or a second press of the button.

**Selection tags.** An empty composer starts with your canvas selection offered as tags: one per layer up to three, more as one `N layers` tag. While the composer holds nothing else they follow your selection; once you type they are ordinary tags. Removed ones are offered again when your selection changes. With nothing selected there are none.

**Reference image.** A 48px square thumbnail, the image cropped to fill, 1px `--rule` border, `--radius-2`; thumbnails sit in one row 4px apart, at most 4 per message. Images enter by *Attach image*, by dropping image files (PNG, JPEG, GIF, WebP) anywhere in *Agent* or on a composer, or by pasting into a composer. While such files are dragged over, the composer box takes a 1px `--accent` border and an `--accent-wash` fill and, when empty, the placeholder `Drop to add an image`; with 4 images attached, or for files that are not images, it shows no drop state and a drop reports the problem in a toast. On hover or focus a thumbnail shows its remove control: the 16px close icon in `--text` on a 16px `--surface-raised` square with a 1px `--rule-strong` border and `--radius-1`, 2px inside the top-right corner, with a 24px hit target (tooltip `Remove image`). The tooltip of the thumbnail itself is its file name and size (`moodboard.png · 1200 × 800px`). On a sent message thumbnails have no remove control.

**Thread commands.** Every thread action is a command (section 2); the panel's controls, the comment popover and the thread menus run the same commands with the thread as a `thread` argument.

| Command | Label | Shortcut | Does |
|---|---|---|---|
| `thread.new` | New thread | `⌥⌘N` | Shows an empty open thread and focuses the composer; the thread is kept once its first message is sent |
| `thread.next` | Show next thread | `⇧⌘J` | Opens the thread after the open one in list order (from the list: the first), wrapping |
| `thread.list` | Show threads | | Shows the list |
| `thread.stop` | Stop thread | `⌘.` | Stops the open thread's run, or cancels its waiting request; with the list shown, the selected row's |
| `thread.rename` | Rename thread | | Renames the open thread (with the list shown, the selected row) in place, or at once with a `name` argument |
| `thread.delete` | Delete thread… | | Opens the delete dialog for the open thread, or with the list shown for the selected row |
| `thread.retry` | Retry | | Sends the open thread's stopped or failed request again, with the thread's current model and thinking (*Retry*) |
| `thread.dismiss` | Dismiss question | | Ends the open thread's wait for an answer without answering (*Dismiss*) |
| `thread.cancel_queued` | Cancel queued message | | Removes one of the open thread's queued messages unsent: the one whose id is the `message` argument (each queued message keeps its id while it is queued; *Cancel* passes its own), else the last queued. A message sent meanwhile is not removed |
| `thread.ask_about_selection` | Ask Claude about this | `⌘J` | Shows a new open thread with the selection offered as tags and focuses the composer |
| `thread.quick_action` | Ask Claude to rename layers · Ask Claude to tidy the layout · Ask Claude to make it responsive · Ask Claude for 3 variations | | Four entries, with `{"action": "rename_layers" \| "tidy_layout" \| "make_responsive" \| "variations"}`: sends that request (section 10) about the selection in a new thread at once and shows it |
| `agent.stop` | Stop all threads | `⎋ ⎋` | Stops every thread you started, in every window |

The commands that need a selection (`thread.ask_about_selection`, `thread.quick_action`) are disabled without one, and every thread command that starts a run is disabled while Claude Code cannot run.

**Asking about a selection.** The layer context menu (the layers panel, and right-click on a selection on the canvas) ends with a group after a hairline: *Ask Claude about this* `⌘J`, then *Ask Claude to rename layers*, *Ask Claude to tidy the layout*, *Ask Claude to make it responsive*, *Ask Claude for 3 variations*. The command bar lists the same five commands.

**Variations.** A variation is a layer beside its original named `<original> · variation A` (B, C). *Keep this variation* (`variation.keep`, in the layer menu before the asking group; disabled unless every selected layer is a variation) puts it in the original's place, order and name, and deletes the original and the other variations, as one history entry.

**Project commands.** A project folder can come from anyone, and the servers its `.mcp.json` names and the settings, hooks and skills in its `.claude` folder run commands. Claude Code gets none of them until you allow them, as they are written then; a change asks again.

- *Notice*: while something is waiting to be allowed, a line in *Agent* under the header, in both views: the 16px warning icon in `--warning`, 4px, the sentence in `--type-body` `--text`, and under it a quiet *Review…* (`mcp.review`); 12px side padding, 8px above and below, a hairline below.
- *Dialog* (also *Review project commands…* in the command bar and the Window menu): title `Allow project commands?`, the sentence of section 10, then one block per item, 8px apart: its name in `--type-ui-strong`, and under it what it runs in mono `--type-label` `--text-2`, wrapped, never cut. The blocks scroll past 240px. Actions: *Allow* (default kind), then *Keep off* (primary), so Enter never allows. With nothing waiting, the dialog says so and has *Done* only.
- Only your press of *Allow* allows. The command opens the dialog and does nothing else, and no agent or MCP client has it.

**Notifications.** While no misketch window has the keyboard, a run that finishes, stops or asks a question posts a system notification titled `misketch` whose body is the sentence section 11 reads aloud. Pressing it brings its thread forward. Settings turns them off (*Notify when Claude finishes*). Only the packaged app can post them, and the system asks to allow them the first time.

**Keyboard shortcuts** (Help). The wide dialog: a search field (by name or keys), then every command with a shortcut under headings in mono `--type-label` `--text-2`, in two columns: its label in `--type-ui` `--text`, its keys in mono `--type-label` `--text-2` at the right. With nothing found, `No shortcut matches`.

**Settings** (`⌘,`). A dialog: *Appearance*, *Nudge* and *Shift-nudge* as rows (name at the left, its control 144px at the right), the two snapping checkboxes, then under the heading *Claude* in `--type-ui-strong`: *Model* and *Thinking* for new threads, the checkbox *Notify when Claude finishes*, and the Claude Code in use in mono `--type-label` `--text-2` (`Claude Code <version> · <path>`, or what to do in `--danger`) with a quiet *Look again* under it.

**Mark.** misketch's sign: a curve between two 6px-or-larger square anchor points, the start of a path. The curve is `--text`; the lower left anchor is yours (`--presence-you`) and the upper right one Claude's (`--presence-agent`). Anchors are a quarter of the mark's side and never under 6px; the curve is 1.5px at 16px, in proportion above it. Three sizes: 16px in the top bar, 32px above an empty page or an empty Agent view, 48px on the welcome page and in About. The icon of the app is the same drawing on paper.

- *Live mark* (top bar): your anchor is filled, since you are in the file. Claude's is filled only while an agent is in it (a thread works or waits on your answer, or an MCP client works), and otherwise a 1px `--text-2` outline. It is a quiet button in a 24px target: pressing it opens the welcome page (`app.welcome`); its tooltip reads `Welcome`, followed by `· Claude is in the file` while it is.
- The name beside it is `misketch`, lowercase, in `--type-wordmark`. The line under the name is `One canvas, two hands`.

**Welcome page** (*Welcome*, `app.welcome`; also shown at launch when there is no project to reopen). A window on `--canvas` with a 1px dot grid in `--rule-strong` every 16px, opening at 1040 × 760px. A 744px column, left-aligned:

- The mark at 48px, 16px, then `misketch` in `--type-wordmark` over `One canvas, two hands` in `--type-body` `--text-2`.
- 24px under them, *New project* (primary), *Open project* (default) and *Sample project* (default), 28px tall, 8px apart. *Sample project* (`project.sample`, also in the File menu) asks where to put a new project the way *New project* does, and fills it with two screens, a few variables and a brief to try Claude on.
- *Recent* in `--type-ui-strong`, then the projects three to a row, 24px apart, scrolling. Each is drawn as an artboard: its name above like a frame title (`--type-ui` `--text-2`); a 232 × 144px picture of its first page on `--surface` with a `--rule` hairline (the well alone while it draws or when the page is empty); under it the folder it is in and `opened 14:05`, each a line of mono `--type-label` `--text-2`, a long folder cut at its start (`…/Work/Designs`).
- Hovering or focusing a project selects it as a layer is selected: the name turns `--accent`, a 1px `--accent` outline with four 8px handles goes round the picture, a badge on its lower edge reads its page count, and a quiet close icon button *Remove from recent* stands at the right of the name.
- With no recent projects: `Open a project folder, or start a new one.` in `--type-body` `--text-2` in the list's place, and the column is centered in the window.
- *Arrival*, once each time the page opens: Claude's anchor is hollow; 480ms in, Claude's cursor travels to it over 640ms, the anchor fills, and the tag reads `■ Claude · done` for 4s before cursor and tag fade out. No run happens and no command is sent: it is the page's one moment, and the only place the Actor is drawn without a run. With Reduce Motion the anchor is filled from the start and no cursor shows.

**About** (`app.about`). A dialog: the mark at 48px beside `misketch` and its line as on the welcome page, then `A local design tool where you and Claude work on the same file.` in `--type-body`, the version in mono `--type-label` `--text-2`, and *Done*.

**Usage.** What Claude Code reported its runs cost, in mono `--type-label` `--text-2`: under the thread list `All threads · $1.24 · 182.0k tokens` (12px side padding), and after an open thread's messages `This thread · …`. Nothing when nothing was reported; deleted threads no longer count.

**Design check** (*Check design…*, `design.review`). Floating where the find bar goes (it replaces it), 320px wide, 8px padding: the title `Design check`, the number of problems in mono `--type-label` `--text-2` and a close icon button; then the problems, scrolling past 240px, each at least 40px: the layer's name in `--type-ui`, what is wrong in mono `--type-label` `--text-2`, and on hover a quiet *Ask Claude*; then *Ask Claude to fix all*. Pressing a problem selects its layer and brings it to the middle of the view, at no more than 100%. With none, `Nothing to fix on this page`. The list follows the file. The problems are those of `design.check`: text contrast below 4.5:1 (3:1 for text 24px and up, or 18.66px bold), text that overflows its box or that a clipping frame cuts, buttons and hotspots under 44 × 44px, solid colors that are no color variable or style (only in files that have some), and, in containers without auto layout, edges 3px or less off a sibling's and gaps of a row or column that differ by 4px or less.

**Compare** (`run.compare`: *Compare* under a reply and on a finished history run group; holding `\` on the canvas does it for the latest run). The canvas shows the page without that run, as reverting it would leave it, as a picture over the view; nothing in the file changes. At the top center a floating 24px label in mono `--type-label`: `Without “<request, cut to 40 characters>” · esc to stop`. It ends on Esc, on releasing `\`, on pressing *Compare* again, or when the file, the page or the view changes.

**Project brief** (*Project brief…*, `project.brief`; also in a thread's More menu). A dialog: the sentence of section 10, a field holding the project's `CLAUDE.md` (12 lines of `--type-body`, then scrolling; Enter adds a line), and *Cancel* and *Save* (primary).

**Import web page** (*Import web page…*, `file.import_web`; File menu and command bar). A dialog: the sentence of section 10, a *URL* field, a *Window* row with a select (Desktop 1440px, Tablet 768px, Phone 390px), then *Cancel* and *Import* (primary). While the page is captured a toast reads `Capturing the page…`; then its frame, placed beside what is on the page, is selected and brought into view, and the toast reads `Imported the page`. A failure is an error toast. The command is `import.web`, the one Claude runs with an address.

**Tokens** (*Import tokens…* and *Export tokens…*, `file.import_tokens` and `file.export_tokens`; File menu and command bar). Each opens the system file panel. Importing (`tokens.import`) toasts `3 variables created, 2 updated, 5 unchanged`, with `1 skipped` when something was left out. Exporting (`tokens.export`) writes CSS, or design token JSON to a name ending in `.json`; an existing CSS file keeps everything but the values that changed.

**Find bar** (`⌘F`). Floating, at the top right of the canvas, 8px from its edges, 320px wide, 8px padding. A field row (the search field, the match count in mono `--type-label` `--text-3`, then previous, next, replace and close icon buttons), an optional replace row (field and a default *Replace all* button), then up to eight result rows (28px, layer icon and name, text matches with the matching line in `--text-2`). Esc closes it and returns focus to the canvas.

**Presentation window** (Present, `⌥⌘↩`). A window of its own that plays the prototype. The presentation screen is centered on the prototype's background (document color, not chrome) and scaled to fit, or shown at 100%. The only chrome is a 40px bottom bar in `--surface` with a top hairline: the current screen's name in `--type-ui` `--text-2` at the left; at the right a quiet *Restart* icon button, a quiet *Flows* menu button and a Fit / 100% select. Over a hotspot the pointer is a pointing hand. A click that hits nothing interactive flashes a 1px `--accent` outline around every hotspot once, fading out over `--duration-2`. Esc or closing the window stops the player. Transitions inside the prototype are the document's own motion: they run at their specified duration and easing, and with Reduce Motion they cut to the destination.

**Toolbar.** Tools in one row with hairline dividers between groups: move, frame, shape, pen, text, comment, hand. No labels; tooltips only.

**Dialog.** Modal level, 400px wide, 16px padding, title in `--type-title`, actions right-aligned with the primary action last. The wide variant, for tables such as local variables, is 800 × 520px with a close button in the title row instead of actions.

**Comment popover.** A comment is a thread with Claude pinned to a point or a layer, and the popover is that thread at its pin. Floating, 264px wide, 12px padding, its parts 12px apart, beside its pin and always inside the visible canvas (not under a panel that overlays it): 8px right of the pin, or 8px left of it when the right side has no room; level with the pin's top, or, for a pin in the lower half of the canvas, level with its bottom and growing upward. It holds the thread's messages in the open thread's styles, with their steps lines and *Dismiss* (at most 320px tall, then they scroll, kept at the newest), then the composer, then a row with quiet *Open thread* at the left and *Resolve* or *Reopen* at the right. A new comment shows only the composer: sending it places the pin and starts the thread, and Claude's final message is the reply. A comment that has no thread (made through an MCP client, or kept from before threads) shows its messages, and the first reply starts its thread.

The pin is its author's avatar with the pin point at the bottom-left corner. A resolved comment's pin is at 60% opacity and shows only while resolved comments are on.

**Tooltip.** `--text` fill with `--surface` text (inverted), `--type-ui`, `--radius-2`, shows after 500ms.

**Canvas overlays.** Dimension badge: mono `--type-tag`, `--accent` fill, `--on-accent` text, square corners. Smart guides and distance lines: 1px `--danger`. Frame titles: `--type-ui` in `--text-2` above the frame, cut off at the frame's width; a frame narrower than 64px on screen shows none, so a zoomed-out page is not covered in names. Overlays keep a constant screen size at every zoom level. Selection outlines and hover: 1px `--accent`. Resize handles: 8px squares, `--surface-raised` fill, 1px `--accent` border. Vector anchors: 6px squares in the same treatment, filled `--accent` when selected. Bezier handle ends and shape knobs (corner radius, arc start, end and ratio, point count, star ratio): 4px dots, same treatment; knobs show only on a single selected shape at least 64px wide and tall on screen, corner-radius knobs sit at least 12px inside their corner and the point-count knob 12px inside the top point. Rulers: 24px thick on `--surface`, ticks 8px in `--rule-strong`, labels mono `--type-tag` in `--text-2`, your selection's extent shaded `--accent-wash`. Eyedropper loupe: 9 × 9 magnified screen pixels of 12px each, hanging 16px below and right of the pointer (flipped to stay on the canvas), a 1px `--rule-strong` border, the picked pixel ringed by 1px `--text` outside and 1px `--surface-raised` inside, and its hex in a dimension badge underneath. Prototype mode (shift-E, or the inspector's Design / Prototype switch): connection noodles are 2px curves leaving the side of the source facing the destination and entering the near side of the destination frame, with an 8px arrowhead; `--accent` for connections of your selection and the one being dragged, `--text-3` for the rest, and the selected connection 4px wide; a press within 8px of a noodle selects it. The connection handle is a 12px `--accent` circle with a 2px `--surface-raised` ring, 12px right of the middle of your selected layer's right edge. Flow starting points are tags above the frame's title: `--accent` fill, a 12px play icon and the flow's name in mono `--type-tag` `--on-accent`, tag height and padding as the dimension badge. Grid auto layout: a selected grid shows its track edges as 1px `--rule-strong` lines; dragging into or within a grid shows them too and fills the target cell with `--accent-wash` inside a 1px `--accent` outline. Dev Mode marks are canvas chrome, never exported or presented: a frame's status follows its title, 8px after it, as a badge the dimension badge's height and padding with a 12px check icon and the label in mono `--type-tag`, a `--surface-raised` fill and a 1px outline, in `--success` for Ready for dev and `--text-2` for Completed. An annotated layer has a pin at its top-right corner, 4px out: an 18px `--surface-raised` square with a 1px `--rule-strong` outline (`--accent` while open) and a 12px text icon in `--text-2`, further pins of the same layer 4px apart to its right. Hovering or clicking a pin shows its note 4px below it on the floating level, 240px wide with 8px padding: the note in `--type-ui` `--text`, then each pointed-out property in mono `--type-tag`, its name in `--text-2` and value in `--text`. Vector edit mode has three tools, chosen with V, P and B (no toolbar slot): move, pen and paint bucket (both crosshair). A selected segment is drawn 2px in `--accent`; the paint bucket's hovered region is filled `--accent-wash` inside a 1px `--accent` outline; several points at one spot (a vector network's junction) show as one anchor. A selected layer with a progressive blur shows the ramp as a 1px `--accent` line between 6px anchor squares, the full-strength end filled. *Jump to Claude*: while a working agent's cursor is outside your view, a quiet control sits 8px inside the canvas edge nearest to it, clear of the toolbar and of a panel over the canvas: a 24px box on the floating level (`--radius-2`, 8px side padding) with the agent's 6px square, `Claude` in mono `--type-label` `--text` and a 16px arrow pointing toward the cursor, 4px apart. Pressing it centers your view on the cursor (`view.set`); its tooltip reads `Jump to Claude: <thread title>` (`Jump to Claude` for an MCP client's agent). One shows at a time, for the agent that moved last.

**Asset tile** (Assets panel). Two columns with an 8px gap inside the panel padding. A 64px tall thumbnail well in `--canvas` with `--radius-2`, the component drawn centered and scaled to fit with 8px inset, then the name in `--type-ui` `--text-2` (one line, truncated). Hover: the well gets a 1px `--rule-strong` outline; pressed or dragging: `--accent`. Groups (page, then each `/` folder in names) are headed by a 28px row in `--type-label` `--text-2`.

**Libraries.** Other projects linked as libraries appear in the Assets panel after the file's own components, one group per library headed by its name, with the same asset tiles. When a library has changed components, styles or variables this file uses, a 6px `--accent` square follows the *Assets* name in the panel's title row and a row at the top of the Assets panel reads `N library updates` in `--text-2` with a quiet *Review* button. The *Libraries* dialog (Assets panel, File menu, command bar) lists each linked library as name in `--type-ui`, folder and counts in mono `--type-label` `--text-2`, and a missing folder in `--danger`; per library a default *N updates* button opens the list of updates (a checkbox and name per update) with *Update selected* and *Update all*, and a quiet destructive *Unlink*. *Link a library…* opens the system folder picker.

**Empty states.** One line of `--type-body` in `--text-2` and at most one quiet button (none where a field next to it is the action, as the Agent composer). No illustration; the two places where work starts, an empty page and an empty Agent view, put the mark at 32px above their line.

**Icons.** One set: 16px grid, 1.5px stroke, square caps, no fill, `currentColor`. No emoji and no two-tone icons.

## 9. Motion

Motion explains what changed and who changed it. It never decorates.

| Token | Value | Use |
|---|---|---|
| `--duration-1` | 80ms | Hover, press, focus |
| `--duration-2` | 160ms | Popovers, menus, panel collapse, selection outline appearing |
| `--duration-3` | 240ms | Viewport moves (zoom to fit, follow, jump to layer) |
| `--build-step` | 80ms | The pause between layers while Claude builds |
| `--build-limit` | 4s | The most one build's pauses add up to |
| `--ease` | `cubic-bezier(0.2, 0, 0, 1)` | Everything |

- **Remote cursors** are interpolated between updates so they glide; never teleport one except across pages.
- **Agent cursors travel.** Before an agent changes an object, its cursor moves to it (120–240ms depending on distance), so the eye arrives before the change does. Batch edits of more than 20 objects skip per-object travel: the cursor goes to the group's bounds and the tag counts up.
- **Agent actors come and go.** An agent's cursor and tag fade in over `--duration-2` at its first target when its run starts. When the run ends, the tag shows `done · N changes` or `stopped` for 4s, then cursor and tag fade out over `--duration-2` and the actor leaves the file. A question keeps the cursor until it is answered or dismissed; an answer that starts a run keeps the same cursor and it travels on.
- **Claude builds in view.** A new tree of layers appears one layer at a time: the frame first, then its children depth-first, the cursor travelling to each, `--build-step` apart (closer for large trees, so one build's pauses stay within `--build-limit`). While Claude is still writing the tree, its tag and steps line count the layers drafted, and each of the frame's children is built as soon as it is complete.
- **Canvas edits are not animated**, with one exception: a layer an agent just created fades in over `--duration-2`, so the eye finds it. Everything else changes at once, whoever changed it; only the presence outline fades in.
- **The arrival** on the welcome page (section 8) is the one motion that explains nothing but who is here. It runs once, never again while the page stays open.
- **No loops.** No shimmer, pulse, spinner or typing dots. Work in progress is shown by the mono status and steps lines and their changing counts and seconds.
- **Reduced motion:** all durations become 0 and new layers appear at once; remote cursors still update position; viewport moves cut; agent cursors appear and disappear at once, after the same 4s. The build keeps its pace, which is information rather than movement.

## 10. Voice and copy

- Plain, short, declarative. Name the thing and the action: "Rename layer", "Detach style", "Revert run".
- Sentence case, no exclamation marks, no trailing periods on labels and buttons.
- The agent is called by its name, **Claude**, and described with plain verbs: "Claude renamed 14 layers". Never "AI-generated", "magic" or "smart".
- Agent messages are held to the same standard as the interface: what it did, what it could not do, what it needs. No greetings, no apologies, no enthusiasm.
- Errors say what happened and what to do next: "Font Söhne is missing. Replace it or install it." Never a bare code.
- Numbers always carry units in mono: `24px`, `120%`, `8 layers`.
- Agent status words are lowercase mono and the same everywhere (tag, thread row, steps line): the activity words of section 7.3, `drafting N layers`, `working`, `waiting`, `needs an answer`, `done · N changes`, `stopped`, `queued`, `N steps`, `N changes`, `no changes`, `reverted`. Counts are singular for one: `1 change`, `1 layer`, `1 step`.
- Threads are named by what was asked: a new thread's title is the first line of its first request, cut at a word to 60 characters at most (a layer tag reads as its name). You rename them; Claude does not.
- Models are called by their names, Fable, Opus, Sonnet and Haiku, and thinking by its level. The model id the CLI reports is a machine name and shows in mono.

Thread copy:

| Where | Copy |
|---|---|
| Empty thread list, empty thread | Ask Claude to change this file. You see its cursor and every change as it works. |
| Quick action requests, sent as the person's message | Rename these layers by what they show. · Tidy the layout of these layers: align them and even out the spacing. · Make this responsive with auto layout and constraints. · Make 3 variations of this, each taking a different direction. Duplicate it beside the original with a gap, name the copies “<its name> · variation A”, “… variation B” and “… variation C”, change only the copies, and tell me how they differ. I keep one with Keep this variation. |
| Waiting, under the request in the open thread | 100 threads are working. This one starts when one finishes. |
| Model not on the person's plan | Fable is not available on your plan. Choose another model below and retry. |
| Resumed conversation gone | Claude Code no longer has this conversation, so Claude started a new one. The messages above stay here, but Claude does not see them. |
| Stopped run whose process did not stop within 5s | Claude Code did not stop when asked, so misketch ended it. Retry to start it again. |
| A reference image that could not be saved (a notice before the message) | Could not save <name> (<reason>), so the message was sent without it. |
| Too many images (toast) | A message takes up to 4 images. Remove one to add another. |
| Not an image (toast) | Only PNG, JPEG, GIF and WebP images can go with a message. |
| Delete dialog | Title `Delete thread`; text "Delete “<title>”? Its messages are removed. The changes Claude made stay in the file and in history."; actions *Cancel*, *Delete* (default kind, `--danger` text) |
| Delete dialog of a pinned thread | As above, with the text "Delete “<title>”? Its messages and its pin are removed. The changes Claude made stay in the file and in history." |
| *Show changes* when none of the run's layers are left (toast) | The layers this run changed are no longer in the file. |
| Project brief dialog | Claude follows this in every thread of this project: what the product is, its tone and its rules. It is saved as CLAUDE.md in the project folder. |
| Project brief placeholder | A coffee subscription app. Warm, plain words. Corners 12px, spacing in steps of 8. |
| Example requests | Design a mobile sign-in screen · Design a three-plan pricing section · Check this page and fix problems |
| Import web page dialog | misketch renders the page in a headless browser, without your logins, and adds it as editable layers. Use an https address, or an http one on this computer. |
| Import web page field, empty | http://localhost:3000 |
| Project commands notice | Claude is not using this project’s servers and settings until you allow them. |
| Project commands dialog | These come from files in this project folder. Once allowed, they run on this computer, as you, when you message Claude. Allow them only for a project you trust. |
| Project commands dialog, nothing waiting | Nothing in this project is waiting to be allowed. |

## 11. Accessibility

- `--text` and `--text-2` meet 4.5:1 on every surface token in both themes. `--text-3` does not, and is limited to placeholders and disabled states.
- Focus is always visible: 1px `--accent` border plus 2px `--accent-wash` ring; never removed.
- Every command is reachable by keyboard through the command bar, and every panel by `F6` cycling.
- Actors are never identified by color alone: the name tag, the agent's square marker and the avatar shape carry the same information. A working thread row says so in its status words, not only with the marker; a pinned thread row says `pinned` to assistive technology; a drop target says `Drop to add an image`, not only with its accent border; a layer tag and an image thumbnail are named in text (the layer name or count, the file name in the tooltip and the accessible name).
- Hit targets are at least 24 × 24px, including the remove control of a thumbnail, whose drawn square is smaller.
- The thread list is one tab stop: Up and Down move the highlight, Enter opens, F2 renames, Delete or Backspace opens the delete dialog, the context-menu key opens the row's menu; Tab moves on to the composer. In an open thread, Tab goes back button, More, the messages' controls (steps lines included), thumbnails (Delete or Backspace removes the focused one), composer text, attach, tag, model, thinking, send. Each row reads as "title, status, time".
- Every control has a role and a name for assistive technology: its label, or for an icon button its tooltip's name. A list row reads what it shows, in order.
- Presence changes are announced to assistive technology as text: "Claude is editing Frame 3". Thread changes are announced with the thread's title: "Claude started in Tidy header", "Claude needs an answer in Tidy header", "Claude finished in Tidy header: 4 changes", "Claude stopped in Tidy header", "Message queued in Tidy header".

## 12. Do and don't

**Do**
- Draw the agent with the Actor component and nothing more.
- Give every new control a command first, then a place in the interface.
- Keep chrome neutral; let the file and its two participants, you and Claude, carry all color.
- Set every value and machine name in mono.
- Separate with hairlines and space.
- Show what goes with a message to Claude (layer tags, images) before it is sent.
- Let an agent leave the file when its run ends.

**Don't**
- Add an "AI" button, badge, color or icon to a feature.
- Let the agent change something without its cursor and selection showing where.
- Leave an agent's cursor on the canvas after its run ends, unless it waits for your answer.
- Give agent actors names other than Claude, or tell them apart by color.
- Put Claude's replies in a bubble, or head a message with an avatar and a name.
- Add a role, a share control or another person.
- Add a shadow or a card inside a docked panel; the only filled blocks there are fields, the composer and your messages.
- Introduce a third font weight, a second accent or a size above 16px (the wordmark is the one).
- Use the mark as a bullet, a watermark or a loading sign, or recolor its anchors.
