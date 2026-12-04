# Architecture

misketch is a local design tool (in the spirit of Figma) where a person and an agent (Claude, through the installed Claude Code CLI) work on the same file with the same abilities. This document is the map: which crate owns which knowledge, and the few interfaces between them. [AGENTS.md](../AGENTS.md) governs how code is written, [DESIGN.md](../DESIGN.md) governs the interface, and [FEATURES.md](FEATURES.md) tracks what is built.

## Crates

```
crates/core     misketch-core     document model, edits, geometry, text layout, auto layout, project files
crates/render   misketch-render   document → pixels, tiles for the canvas, export (PNG, JPG, WebP, SVG, PDF)
crates/import   misketch-import   files and web pages from elsewhere → layers
crates/editor   misketch-editor   actors, selection, the command set, per-actor history
crates/agent    misketch-agent    Claude Code process driver, MCP server exposing the command set
crates/update   misketch-update   self-update from GitHub releases
crates/app      misketch (bin)    the GPUI client: canvas, panels, tools, command bar, thread
```

Dependencies point one way: `core ← render, import ← editor ← agent ← app`, and `update ← app` (`agent` and `app` also use `import` directly, to capture a web page off the editor's thread). Only `app` depends on GPUI. Everything below `app` is headless, so the whole product can run without a window (`misketch mcp`, exports, the agent editing a project that is not open).

Each crate hides one body of knowledge behind a small interface:

| Crate | Hides | Interface in one line |
|---|---|---|
| `core` | How the tree stays consistent, how undo data is captured, fonts and shaping, flex layout, the on-disk format | `Document`, `document.edit()` → `Change`, `text::layout`, `Project::open/save` |
| `render` | Rasterization, caching, tiling, encoders | `Renderer::render(&Document, node, scale) -> Image`, a canvas tile source, `export(...)` |
| `import` | Foreign file formats, driving a headless browser | `import_svg(&mut edit, &assets, svg, parent) -> NodeId`, `capture_page(url, width)`, `import_page(&mut edit, &assets, capture, parent)` |
| `editor` | Actor state, command dispatch, history bookkeeping | `Editor::run(actor, command)`, `Editor::commands()`, read accessors |
| `agent` | The Claude Code stream-json protocol, MCP wire protocol, process lifecycle | `Agent::send(prompt)`, an event stream, `serve_mcp(editor)` |
| `update` | GitHub API, asset selection, verification, swapping the binary | `Updater::check()`, `Updater::install(release)` |

## The document (`core`)

- A `Document` is a tree of `Node`s under one root; the root's children are pages. All nodes carry the same property set (`crates/core/src/node.rs`, the `node_fields!` list); `kind` decides which properties matter. **Adding a property is one line in that list**: serialization, patching, diffing and undo follow automatically.
- All writes go through `document.edit()`. An `Edit` offers `insert`, `append`, `copy_from`, `update`, `patch`, `remove`, `move_to`, then `finish()` returns a `Change`. Callers never write inverse logic: `document.revert(&change)` undoes it and returns the change that redoes it.
- Edits are lenient by design. An operation whose target is gone is skipped. That is what makes per-actor undo safe: reverting your change after the agent has deleted the layer simply does less.
- Undo granularity is the property. If you move a layer and the agent recolors it, your undo restores the position and leaves the color.
- `Document::clone()` is cheap (structural sharing). Take a clone when another thread needs a consistent snapshot (rasterization, saving, export).
- Derived layout (auto layout, group bounds, text auto-resize, constraints) is settled inside `Edit::finish()`, so a `Change` always includes the consequences of an edit and the document is never observed half laid out.
- Coordinates: pixels, y down, each node relative to its parent. `Node::transform` maps local to parent space; the node's box is `(0,0)–size` locally. Rotation in degrees, positive counterclockwise on screen (as in Figma).
- Geometry is derived, never stored: `core::shape::outline` (also `flatten`, `outline_stroke`), `Document::render_bounds`, `bounds_of`, `hit_test` and `nodes_in_rect`. Results are cached inside the document, keyed by node identity, with a per-page spatial index rebuilt incrementally after edits, so callers query freely and never invalidate anything. Page-space manipulation (`Edit::move_by`, `resize`, `rotate_around`, `flip_horizontal`/`flip_vertical`, `reparent`) composes with whatever transforms the ancestors have.
- Text: `core::text::layout(&TextData, box_size)` returns line boxes and glyph outlines. Fonts are a process-wide service inside `core::text` (system fonts, project fonts, and bundled Inter as the guaranteed fallback), so no caller passes a font database around.

### Project folder

A project is a folder the person chooses. Everything about the project lives in it; nothing is stored elsewhere.

```
<project>/
  misketch.json        manifest: format version, project name, page order
  pages/<id>.json      one file per page: that page's nodes (pretty JSON, stable order, diff-friendly)
  assets/<hash>.<ext>  images, content-addressed
  fonts/               fonts that travel with the project
  exports/             default export destination
  .mcp.json            MCP servers for this project (Claude Code's own project format)
  .misketch/           local state, not for version control: history (history.jsonl), agent threads (agent/threads/<id>.json), saved versions
```

Saving is automatic and atomic (write to a temp file, then rename). `core::Project` owns this format; no other crate reads or writes these files.

### Libraries across files

A project can link other project folders as libraries (`Edit::link_library`; the path is stored on the document root, in `misketch.json`, relative to the project when possible). Using a library asset copies it into the document (`Edit::import_from_library`): components and component sets go to a hidden page (`library_page`, left out of `Document::canvas_pages` and page lists, saved like any page), styles and variables become local ones. Each copy carries a `library_key` (library id + original id) and the version it was copied at: copied component roots in `library_version`, styles, variables and collections in the root's `library_imports`. Instances point at the local copies, so a missing or unlinked library never breaks a file.

`LibrarySnapshot::open(folder)` reads a library without a window, cached per folder and re-read only when its files change; it lists published assets with a content hash per asset (including the hashes of what the asset uses). `Document::library_updates` compares copies against a snapshot and `Edit::update_from_library` brings them up to date in place, keeping local ids, so instances follow through ordinary component sync and keep their overrides.

## Actors, commands and history (`editor`)

The parity rules in DESIGN.md §2 are implemented here, not in the UI.

- An `Editor` owns the `Document`, the set of **actors** (the person and each agent run), and the history. Each actor has its own page, selection, cursor position, viewport and status line.
- **One command set.** Every action is a command type with a stable id (`frame.create`, `layer.rename`, `fill.set`), a label, a description, a JSON schema for its arguments and an optional default shortcut. `Editor::run(actor, command)` is the only way anything changes. The toolbar, menus, shortcuts, command bar, inspector fields and the agent's MCP tools all go through it. A control without a command is not allowed to exist.
- Commands are registered in a registry so the command bar, the keymap and the agent's tool list are generated from the same data. Commands can be invoked typed (`editor.run(actor, FillSet { .. })`) or by id with JSON arguments (`editor.run_json(actor, "fill.set", json)`).
- Queries are commands too (`node.get`, `node.find`, `canvas.screenshot`): they return data and record nothing.
- **History** outlives the session: the editor writes it (`Editor::stored_history`) and `core::Project` keeps it in `.misketch/history.jsonl`, tied to a fingerprint of the document's files. On open it is restored only if those files are unchanged; otherwise it is dropped, but its ids are still never given out again.
- **History** is one list; every entry names its actor and command. Undo is per actor. Consecutive entries of one agent request form a **run** that anyone can revert as one step; a run that changed nothing leaves no group behind.
- Direct manipulation (dragging, scrubbing a field) previews through the same command with a gesture id, and the gesture is coalesced into one history entry when it ends.
- Things only the host application can do (open a file dialog, toggle a panel, quit) are still commands; the editor queues a `HostAction` that the app drains.

## Design and code

- **Web import** is two steps, because one waits and one edits. `import::capture_page` starts the installed Chromium-based browser headless with a throwaway profile, talks to it over the DevTools protocol, and runs `snapshot.js`, which returns measured boxes with colors and shadows already parsed, so no CSS is read in Rust. `import.web` takes that capture; the tool server and the app capture on their own threads first. Only `https`, and `http` on this machine, are opened.
- **Code export** (`editor`, `web.rs`) builds one element tree from the same declarations `layer.css` shows, and writes it as HTML or as React with Tailwind classes. Shapes CSS cannot draw become SVG images.
- **Tokens** (`editor`, `tokens.rs`) owns CSS and design token JSON in both directions. A token and a variable are the same when their names make the same custom property.

## Rendering (`render`)

- A CPU rasterizer (tiny-skia) draws documents. It is the single source of pixels for the canvas, exports, thumbnails and the agent's screenshots, so what the agent sees is exactly what the person sees and what gets exported.
- For the interactive canvas, `render` produces cached raster tiles on background threads for the current viewport; the app paints those tiles and draws overlays (selection, handles, guides, cursors, name tags) with GPUI primitives on top. Panning reuses tiles; zooming shows scaled tiles immediately and sharpens when new tiles arrive. The UI thread never waits for rasterization.
- What is on screen stays until all of what replaces it is ready. While the zoom changes, each part of the view keeps the zoom level the app showed there in the frame before, scaled; a zoom level takes over the view only once the app has every tile of it that the view needs, and then in one frame, never a tile here and a tile there. Each part of the view (a tile area at the exact zoom) is painted from one level only, its tiles cropped to that part (`Tile::parts`), so nothing is painted twice: on a page without a canvas color tiles are see-through, and two levels on top of each other would show shadows, blurs and glass twice as dense. New tiles cost the app an upload each, so a frame brings in a few: first what fills parts that show nothing, then the tiles of the level being drawn for the view, which wait unseen (one pixel of each is painted, enough to have it uploaded) until the level is whole. While the zoom is moving that level is a fixed one nearby (the next half power of two), not the exact zoom, whose tiles the next frame could not use; the exact zoom is drawn when the zoom stops. A part of the view is blank only when no cached tile at any level covers it: for zooming out, where the view grows into areas never shown, a level one step coarser is kept drawn over twice the view (as many tiles as the view itself; drawn last when idle, and right after the blank parts for half a second after the zoom went down), and blank parts are drawn before parts that only get sharper.
- `render` invalidates from `Change::touched()`; callers never manage caches.
- A layer with effects is drawn on a temporary image that extends past the tile by the effects' reach on screen. Up to 256 device pixels of reach that image is drawn whole. Past it (zoomed in, a soft shadow reaches thousands of pixels) the layer is drawn twice: sharp, only where the tile shows it, and reduced by a power of two over everything the effects reach; shadows are blurred on the reduced copy, scaled up and cut along the sharp content's edge, and a blurred layer is the reduced copy scaled up. The reduced pixels sit on a grid fixed to the page, so neighbouring tiles agree. Memory and time per tile stay flat up to the largest zoom. Background blurs and glass read what is beneath them, by the same rule: up to 256 device pixels of reach the surface being drawn is made that much larger and the effect reads it at full resolution; past it, what is beneath the layer is drawn again, reduced by a power of two, over the tile and the reach around it, the effect works on that, and the result is scaled up and cut along the layer's own sharp outline. What is beneath the layer is whatever the layer is composited onto: the page, the content of the nearest ancestor that has a layer of its own (opacity, effects, a blend mode), or nothing at all for a layer rendered by itself (an export). A backdrop effect beneath another one is drawn the same way inside the reduced drawing. Two limits: glass with next to no frost shows what is behind it softened by the reduction (about a 256th of its reach), and a layer under a mask reads only the masked group up to 256 pixels of reach but everything beneath it past that.

### Measured frame cost

The canvas draws on tile threads; the UI thread only places finished tiles and overlays. Each new tile costs it an upload to the GPU, so a frame brings in only as many new tiles as fit in 2 ms at the pace measured on that machine (1 to 8; 4 until measured). A tile in or next to the view comes with a spare copy of its pixels, made on a tile thread, which the UI thread hands to the GPU without copying; tile memory let go in bulk (after a zoom, say) is freed on a tile thread too. With `MISKETCH_CANVAS_STATS=1` the client prints the UI-thread cost of each canvas frame and of the tool's input work, each worst time with the processor time that frame used: a frame that took long on the clock but used little processor time was waiting for its turn on a busy machine, not working. On a release build, on a four-core Linux machine under a virtual display at 1440×900, with a page of 5,000 layers:

| Action | Average per frame | Worst frame |
|---|---|---|
| Pan | 0.3–0.5 ms | 2.8 ms |
| Zoom (30 wheel steps in and out) | 0.7–0.8 ms | 2.3 ms |
| Drag one layer | 0.2–0.6 ms paint, under 0.1 ms input | 1.3 ms |
| Drag several hundred layers | 0.9 ms paint, 0.5 ms input | 4.8 ms paint, 2.2 ms input |

A second file, 300 cards with shadows, gradients, text and auto layout (2,400 layers), over three runs on 2 December 2026 at 2x on a 2880×1800 virtual display (four cores, GPU work done in software):

| Action | Average per frame | Worst frame |
|---|---|---|
| Pan | 0.5–1.2 ms | 1–2.5 ms; 6–8 ms in the first second after opening, handing tiles to the software GPU |
| Zoom | 0.8–1.4 ms | 5.6 ms |
| Drag one card | 0.8–1.1 ms paint, 0.2 ms input | 2.5 ms paint, 0.4 ms input |
| Drag about 80 cards (some 650 layers) | 0.8–1.0 ms paint, 0.9–1.3 ms input | 2.9 ms paint, 5.9 ms input |

The input work of a large drag (moving the layers, recording the step, updating the scene the tiles are drawn from) is the costliest thing left on the UI thread. The scene is updated without holding the lock the tile threads hand their tiles in under.

A frame at 120 Hz has 8.3 ms. The same card file on macOS runners at 2x (Apple M1 with 3 cores) costs on average: pan 0.35–0.45 ms, zoom 0.8–1.8 ms, dragging 96 cards 1.0–1.1 ms paint and 0.4–1.1 ms input. Worst frames there are mostly 1–5 ms; in two runs of the last build two frames went over 8.3 ms (about 12 ms, handing new tiles to the GPU after a jump in zoom) and the costliest update of the 96-card drag took 9 ms.

## The agent (`agent`)

- The agent is the Claude Code CLI installed on the machine, run as a subprocess in the project folder with streaming JSON I/O. It uses the person's own Claude Code login and configuration.
- misketch serves its command set as an MCP server (`misketch`), which the subprocess is pointed at. Tool calls arrive on a background thread and are marshalled to the thread that owns the `Editor`; each one runs as the agent actor through `Editor::run`, so it shows up on the canvas, in history and in the thread like anyone's work. `layer.create` is the exception in pace, not in result: the tool server places the tree one layer at a time inside one gesture (one history entry), and starts from the streamed arguments before the call arrives, cancelling the gesture if it never does.
- Work with Claude is organized in threads. A thread is one Claude Code conversation (resumed with `--resume`) with its own model and thinking level, passed as `--model` (the CLI aliases `fable`, `opus`, `sonnet`, `haiku`) and `--effort` (`low`, `medium`, `high`, `xhigh`, `max`). A new thread takes the choice made last (Opus and medium by default). Each thread's record (messages, model, session id, where it started) is one file under `.misketch/agent/threads/`.
- Every working thread has its own Claude Code process, its own MCP tool server and its own agent actor, so several threads work side by side, each with its own cursor, selection and history runs. At most 100 threads of a project work at once; further ones wait until one finishes. A process stays a while after its run and is resumed for the next message.
- A comment is a thread pinned to a point or a layer. The thread's record keeps what is said; `comments.json` keeps the pin's anchor, thread id and whether it is resolved, and the editor holds a copy of the messages for the canvas and `comment.list`. A `comment.reply` from an MCP client joins the thread. The app's `Agent` entity owns the threads and answers questions about them (a comment's thread, what an agent actor is doing, which actors are working), so the panels and the canvas read the same state.
- Extra MCP servers (local stdio or remote HTTP) are configured in the project's `.mcp.json` or in the app's settings and passed through to Claude Code.
- **A project's commands are not trusted by default.** `--print` skips Claude Code's folder trust prompt, so `agent::ProjectTrust` decides: a project's `.mcp.json` servers are left out, and sessions run with `--setting-sources user` (none of its `.claude/` settings, hooks, skills or commands), until the person allows them as written (SHA-256, kept in the app's config folder). That flag also stops Claude Code reading the project's `CLAUDE.md`, so the session appends it to the system prompt (`agent::ProjectBrief`).
- `misketch mcp [project]` serves the same MCP server over stdio so that an external client (Claude Code in a terminal, or any MCP client) can drive a running window or a project headlessly.

## The client (`app`)

- GPUI, following DESIGN.md exactly, designed for macOS (native menu bar, traffic lights in the top bar, `cmd` shortcuts, trackpad gestures). Theme tokens live in one module; no literal color, size or duration appears outside it.
- The `Editor` lives in a GPUI entity on the main thread. Views read from it and call `run`. Agent tool calls are pumped into the same entity.
- The canvas is one custom element: tiles from `render`, then overlays. Tools (move, frame, shape, pen, text, comment, hand) are state machines that translate pointer and key events into commands.

## Updates and releases

**macOS is the only release target.** Linux builds are kept working because development and headless verification happen there, but nothing is packaged or published for Linux or Windows.

- `.github/workflows/release.yml` is the only workflow. A person starts it from `main`, choosing patch, minor or major; it raises the version, commits and tags it on `main`, builds the macOS app (Apple silicon) and publishes a GitHub release with a `.dmg`, an archive of the `.app` for the updater, and checksums.
- `misketch-update` asks the GitHub releases API for a newer version, downloads the macOS archive, verifies its checksum, replaces the installed `.app` and offers a restart.

## Working rules for contributors (people and agents)

- No tests of any kind (AGENTS.md). Verify by `cargo check`, `cargo clippy` and by running the program. On Linux without a display: `scripts/screenshot.sh out.png` runs the app under Xvfb and captures the window.
- Stay inside your crate's knowledge. If you need something from another crate, extend its interface there rather than reaching around it.
- Public items are documented; implementation comments explain why.
- Crate-specific dependencies go in that crate's `Cargo.toml`. Shared pins (GPUI, serde, kurbo) live in the workspace `Cargo.toml`.
