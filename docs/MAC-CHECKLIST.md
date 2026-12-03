# Checks to make on a Mac

misketch is built and released for macOS on Apple silicon, but it was developed on Linux machines without a display. CI compiles and lints it on a Mac, the release dry run packages it, and the **Mac run** workflow has run the packaged app on a macOS runner (see below). Nobody has yet used it on a Mac with a Retina display and a trackpad. Walk through this list on a real Mac before the first public release. Get a build from the latest **Release** workflow run's artifact (Actions › Release), or with `scripts/package.sh`.

## What the Mac run has shown

`.github/workflows/mac-run.yml` (Actions › Mac run, or a push whose message contains `[mac-run]`) starts the packaged app on a macOS 15 Apple silicon runner, drives it with real pointer, wheel and key events, and uploads screenshots and the frame-cost log as the artifact `mac-run`. It adds a virtual display with twice the pixels (1440×900 points, 2880×1800 pixels), so the app runs as on a Retina screen. The runs of 1 and 2 December 2026, on Apple M2 Pro (5 cores) and Apple M1 (3 cores) virtual machines, showed:

- The ad hoc signed bundle starts, with the native menu bar, the window controls in the top bar and the Dock icon. At 2x the interface and the canvas are sharp.
- A project folder is created at the path given, and reopens with its content after a restart.
- The agent's tools work over the app's own MCP endpoint: 300 cards (2,400 layers), a connection and a flow were created through them.
- With Claude Code installed but not signed in, a message in the thread starts it and the thread reports "Claude Code is not signed in… run `claude`, sign in with /login, then send the message again". Without it installed, the thread says how to install it.
- ⇧1, ⌘-wheel zoom, wheel pan, a continuous two-finger-style scroll, dragging one layer, a marquee and a drag of dozens of layers, ⌘Z, the text tool with typing and ⌥⌘↩ (the presentation window) all do what they should.
- ⌘N opens the system save panel ("Untitled" in Documents); typing a name and Return creates that folder in Documents and opens the project in a second window.
- Tabs inside the window: a second project opens as a tab of the same window, pressing a tab shows its project, the close button on a hovered tab closes it, and ⌃⇥ moves between tabs. (An earlier design used the system's window tabs and was dropped after presses on its strip seemed lost. That was the run's own fault: its synthetic clicks kept the Control key of the ⌃⇥ before them, and macOS treats Control-click as a right click. The system's tabs were not tried again.)
- The window moves when its empty top bar is dragged, and Share and the page menu in the top bar take their clicks.
- Frame cost on the UI thread at 2x with that file, on the smaller machine (M1, 3 cores), from the two runs of 3 December on the last build, against 8.3 ms for a frame at 120 Hz. On average: pan 0.35–0.45 ms, zoom 0.8–1.8 ms, dragging one card 0.5–0.6 ms paint and 0.2–0.4 ms input, dragging 96 cards 1.0–1.1 ms paint and 0.4–1.1 ms input. Worst frames are mostly 1–5 ms. Over 8.3 ms: none in one run and two in the other (11.6 and 12.1 ms, handing new tiles to the GPU right after zoom to fit and at the far zoom); the costliest update of the 96-card drag took 8.6 and 9.0 ms; one update waited 11 ms while using 0.3 ms of processor time. Earlier builds on the same machine had frames of 17–40 ms while zooming and 14–20 ms at the start of that drag. A virtual machine counts the time its host pauses it as work, so single slow frames there cannot always be told from real work. The first pointer move over a page the agent has just filled, 10–18 ms in the earliest runs, now costs under 1.5 ms.
- Zooming far in on a card with a soft shadow (150 ⌘-wheel steps, well past 10,000%): the shadow stays drawn and the app's memory goes from about 500 MB to 630–700 MB and stays there (three runs). Before the renderer drew far-reaching effects at reduced resolution, about 3,500% was enough to exhaust memory.
- On a real Mac (M5, 10 cores, built-in 2x display, 3 December): a drop shadow, an inner shadow, a layer blur, a background blur and glass, each looked at from 100% to 25,600% in fourteen steps, were drawn, smooth and free of seams at every step, as were a blur and a glass panel inside a frame at 90% opacity and over another blurred panel. Memory over the whole run stayed between 1.2 and 1.8 GB, having started at 1.5 GB (the tile, layer and image caches were already full from earlier runs; a fresh start on that page is about 250 MB). One 256-pixel tile over a background blur of radius 20 at 400%–1,400% takes 2–4 ms (20–66 ms before effects past 256 pixels of reach were drawn reduced) and over glass 5–15 ms (52–166 ms before).
- Until 2 December the run's many-card drag did not move anything: its press landed in the gap between two cards, which dropped the selection and started a marquee. That was a fault of the app (a drag from between selected layers now moves them) and means the earlier figures for dragging dozens of cards measured a marquee.
- The app updated itself from a local release server: it fetched the release list, the checksums and the package, replaced its bundle (0.1.0 to 9.9.9), showed "Version 9.9.9 is ready. Restart to update", and the replaced bundle started.
- A quarantined copy, as a browser download is, is refused by macOS: see the next paragraph.

Still only checkable by a person: a real trackpad (inertia, pinch to zoom), a physical Retina display, and an agent run with Claude Code signed in. Frame cost on real hardware is also unmeasured: the runner is a small virtual machine whose results differ from run to run, so start the app with `MISKETCH_CANVAS_STATS=1` from a terminal once and read what it prints while you pan, zoom and drag. The items below that the Mac run covered are still worth a look by eye.

The first launch of a downloaded, unsigned build: macOS refuses it with "misketch Not Opened: Apple could not verify…" (seen on macOS 15 in the Mac run). Choose Done, then open System Settings › Privacy & Security and click Open Anyway next to the note about misketch; that is needed once. On macOS 15 a right-click › Open no longer gets past it. From a terminal, `xattr -dr com.apple.quarantine /Applications/misketch.app` does the same. Signing and notarization, which remove the step, are described in [RELEASING.md](RELEASING.md).

## Window and menus

- [ ] The menu bar shows misketch, File, Edit, View, Object, Text, Arrange, Window and Help, and items disable when nothing is selected.
- [ ] The traffic lights sit inside the 40px top bar, centered vertically, and the project name starts after them.
- [ ] ⌘Q quits, ⌘W closes the window, ⌘, opens Preferences, ⌘H and ⌥⌘H hide, ⌘M minimizes, ⌃⌘F enters and leaves full screen.
- [ ] The window's size and position come back after a relaunch, and the last project reopens.
- [ ] View › Show rulers reads Hide rulers after ⇧R.
- [ ] File shows Save version… and Version history… between Export and the page commands.

## Tabs

- [ ] With a project open, File › New project and Open project add the project as a tab of the same window; a strip under the top bar shows one tab per project (the shown one raised). Opening a project that is already open shows its tab.
- [ ] Clicking a tab shows that project; ⌃⇥ and ⌃⇧⇥ (Window › Show next tab, Show previous tab) move between tabs; each tab keeps its own project, panels, selection and thread. The window title follows the shown tab.
- [ ] Hovering a tab shows a close button at its left that closes that tab; middle-click closes too; ⌘W closes the shown tab, and the window with the last one. Unsaved changes are kept.
- [ ] Window › Move tab to new window gives the shown project a window of its own; Merge all windows gathers every project window's tabs into the current one.
- [ ] Asking Claude in one tab and switching to another: the first tab shows the orange agent marker while Claude works, the change is there when you switch back, and nothing stutters in the shown tab.
- [ ] The window drags by empty top bar space and zooms on a double-click there; the start screen and presentation windows are never tabs.

## Keyboard

- [ ] Shortcuts show as glyphs and work: ⌘K, ⌘F, ⇧⌘E, ⌘R, ⇧⌘H, ⇧⌘L, ⌥⌘] and ⌥⌘[, ⌃⌘M (mask), ⌃⌥H and ⌃⌥V (distribute), ⌃G (layout grids), ⇧⌘. and ⇧⌘, (font size), ⌥1 and ⌥2 (layers and assets).
- [ ] ⌥1 and ⌥2 do not block typing ¡ or ™ in a text field.
- [ ] Cut, Copy, Paste and Select All from the Edit menu work in text fields and on layers.
- [ ] Typing with an input method (for example Japanese or accents with dead keys) works in fields, in the thread and in text on the canvas.

## Pointer, trackpad and clipboard

- [ ] Pinch zooms around the pointer at a comfortable rate; two-finger scroll pans; ⌘-scroll zooms.
- [ ] Cursors change as expected: resize arrows on handles (turned with the layer), crosshair for drawing, I-beam in text, open and closed hand.
- [ ] In vector edit mode (double-click a rectangle), P draws from an existing point and connects to another, B fills and empties regions with the hovered one highlighted, and V, P, B switch tools without leaving the mode.
- [ ] Delete with a segment selected in vector edit mode removes only that segment; ⌘Z steps back through each point, connection and fill to the original rectangle.
- [ ] Dragging and resizing feel instant on a Retina display, including in a file with thousands of layers.
- [ ] With several layers selected, a drag that starts on the empty canvas between them moves them all; a click there lets go of the selection.
- [ ] PNG, JPEG and SVG files dragged from Finder land at the pointer; an unsupported file shows a message.
- [ ] A component dragged from the Assets panel lands inside the frame under the pointer.
- [ ] Copy as PNG (⇧⌘C) pastes as an image in Preview or Keynote; Copy as SVG pastes as SVG text.

## Panels and dialogs

- [ ] File › Import…, Place image…, Export… › Choose…, Open project and "Choose image" for a fill all open the system panel, and the chosen path is used.
- [ ] New project opens the save panel starting in Documents with the name "Untitled": type a name, pick a place, and the project folder is created there and opens. Cancelling does nothing.
- [ ] Export writes the `@2x` suffix, numbers repeated names, and names the folder in its message.
- [ ] The font picker shows each family in its own typeface.
- [ ] From the comments list, a comment on another page opens its thread at the pin after the jump.

## Look

- [ ] Zooming far in (2,000% and more, up to 25,600%) on layers with shadows or layer blurs stays responsive, memory stays flat, and the shadows stay smooth with no squares showing. The same holds for a panel with a background blur or glass over other layers, also inside a frame with opacity below 100% and over another blurred panel: the effect stays drawn at every zoom, with no change of look between zoom steps and no halo along the panel's edge.
- [ ] While zooming in or out (pinch, ⌘-scroll, a wheel), the picture on screen only scales: no squares of the page color appear, and nothing gets sharper tile by tile. It becomes sharp in one step, shortly after the zoom stops (and now and then during a long pinch). Zooming out, the newly shown border may be soft for a moment, never blank, unless the zoom jumps far out in one step (zoom to fit from far in).
- [ ] At 2x, hairlines are one crisp pixel, asset thumbnails are sharp, and Geist and Geist Mono are the fonts in the interface.
- [ ] Appearance › System follows the macOS setting while the app runs.
- [ ] With Reduce Motion on (System Settings › Accessibility), nothing animates.

## Prototypes and presenting

- [ ] ⇧E switches the canvas and the inspector to Prototype mode together; dragging a frame's blue handle onto another frame makes a connection, and clicking a connection selects its source layer.
- [ ] ⌥⌘↩ (and View › Present, and a flow's ▷ in the inspector or on its canvas badge) opens the presentation window as a separate, focused window; presenting again restarts it there.
- [ ] Transitions (push, slide, dissolve, smart animate) play smoothly at 2x on a Retina display, at the durations set in the inspector.
- [ ] Two-finger scrolling in a scrolling frame scrolls its content the natural way, with fixed layers staying put.
- [ ] The pointer is a pointing hand over hotspots; clicking elsewhere flashes the hotspots once.
- [ ] Back steps back (closing an overlay first); Restart starts over and shows edits made in the main window since.
- [ ] An "open link" interaction opens the address in the default browser.
- [ ] Esc or closing the window ends the presentation; with Reduce Motion on, transitions jump to their end.

## Libraries

- [ ] File › Libraries… › Link a library… opens the native folder picker (folders only); choosing another misketch project lists it with its components, styles and variables.
- [ ] The Assets tab shows the library's components under its name with thumbnails; search finds them; clicking one places an instance in view, and dragging one drops it where released.
- [ ] Editing that component in the library project's own window, then switching back to this window, shows the accent mark on Assets and "1 library update · Review" within a second, without a beachball.
- [ ] Review lists the change; Update selected and Update all apply it in one undoable step.
- [ ] Moving or deleting the library folder shows "Folder not found" in the dialog; Unlink removes it.

## Claude

- [ ] With Claude Code installed and signed in, launched from Finder or the Dock (not a terminal): asking from ⌘K or the thread starts a run; Claude's cursor, name tag and selection show on the canvas; History groups the run with Follow, Stop and Revert run; Esc twice stops it.
- [ ] A comment containing @Claude starts a run, and Claude's reply appears in the comment's thread.
- [ ] Without Claude Code, the thread says what to install; signed out, it says to run `claude` and sign in.
- [ ] An MCP server added under Window › MCP servers… shows as connected in a new conversation.
- [ ] `misketch mcp <project>` from a terminal edits the open window live.
- [ ] Quitting during a run leaves no `claude` process behind.

## Updates (release builds only)

- [ ] With `MISKETCH_GITHUB_TOKEN` set while the repository is private, or once it is public: when a newer release exists, "Version X is ready. Restart to update." appears, and restarting swaps the app.
- [ ] misketch › Check for updates shows progress and then a result.
