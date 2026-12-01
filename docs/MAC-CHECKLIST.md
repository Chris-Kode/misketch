# Checks to make on a Mac

misketch is built and released for macOS on Apple silicon, but it was developed on Linux machines without a display. CI compiles and lints it on a Mac, and the release dry run packages it, yet nobody has used it on one. Walk through this list on a real Mac before the first public release. Get a build from the latest **Release** workflow run's artifact (Actions › Release), or with `scripts/package.sh`.

The first launch of an unsigned build: right-click the app and choose Open, or allow it under System Settings › Privacy & Security. Signing and notarization are described in [RELEASING.md](RELEASING.md).

## Window and menus

- [ ] The menu bar shows misketch, File, Edit, View, Object, Text, Arrange, Window and Help, and items disable when nothing is selected.
- [ ] The traffic lights sit inside the 40px top bar, centered vertically, and the project name starts after them.
- [ ] ⌘Q quits, ⌘W closes the window, ⌘, opens Preferences, ⌘H and ⌥⌘H hide, ⌘M minimizes, ⌃⌘F enters and leaves full screen.
- [ ] The window's size and position come back after a relaunch, and the last project reopens.
- [ ] View › Show rulers reads Hide rulers after ⇧R.
- [ ] File shows Save version… and Version history… between Export and the page commands.

## Keyboard

- [ ] Shortcuts show as glyphs and work: ⌘K, ⌘F, ⇧⌘E, ⌘R, ⇧⌘H, ⇧⌘L, ⌥⌘] and ⌥⌘[, ⌃⌘M (mask), ⌃⌥H and ⌃⌥V (distribute), ⌃G (layout grids), ⇧⌘. and ⇧⌘, (font size), ⌥1 and ⌥2 (layers and assets).
- [ ] ⌥1 and ⌥2 do not block typing ¡ or ™ in a text field.
- [ ] Cut, Copy, Paste and Select All from the Edit menu work in text fields and on layers.
- [ ] Typing with an input method (for example Japanese or accents with dead keys) works in fields, in the thread and in text on the canvas.

## Pointer, trackpad and clipboard

- [ ] Pinch zooms around the pointer at a comfortable rate; two-finger scroll pans; ⌘-scroll zooms.
- [ ] Cursors change as expected: resize arrows on handles (turned with the layer), crosshair for drawing, I-beam in text, open and closed hand.
- [ ] Dragging and resizing feel instant on a Retina display, including in a file with thousands of layers.
- [ ] PNG, JPEG and SVG files dragged from Finder land at the pointer; an unsupported file shows a message.
- [ ] A component dragged from the Assets panel lands inside the frame under the pointer.
- [ ] Copy as PNG (⇧⌘C) pastes as an image in Preview or Keynote; Copy as SVG pastes as SVG text.

## Panels and dialogs

- [ ] File › Import…, Place image…, Export… › Choose…, New project, Open project and "Choose image" for a fill all open the system panel, and the chosen path is used.
- [ ] Export writes the `@2x` suffix, numbers repeated names, and names the folder in its message.
- [ ] The font picker shows each family in its own typeface.
- [ ] From the comments list, a comment on another page opens its thread at the pin after the jump.

## Look

- [ ] At 2x, hairlines are one crisp pixel, asset thumbnails are sharp, and Geist and Geist Mono are the fonts in the interface.
- [ ] Appearance › System follows the macOS setting while the app runs.
- [ ] With Reduce Motion on (System Settings › Accessibility), nothing animates.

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
