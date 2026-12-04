<img src="packaging/icons/misketch.svg" alt="" width="112" align="right">

# misketch

One canvas, two hands.

misketch is a local design tool with an infinite canvas, where a person and Claude work on the same file with the same abilities. Claude is another participant in the file: it has a cursor, a name tag, a selection and entries in the history, like anyone else. Every change is a named command, and menus, shortcuts, the command bar and the agent all call the same commands, so you can watch the agent work and undo or revert what it did. A project is a plain folder on your disk.

![misketch](docs/screenshot.png)

## Build and run (macOS)

misketch is built for macOS 11 or later on Apple silicon. You need:

- [rustup](https://rustup.rs). The repository pins its toolchain in `rust-toolchain.toml`, and rustup installs it on first build.
- Xcode, for the Metal shader compiler that GPUI uses.

```sh
git clone https://github.com/Chris-Kode/misketch
cd misketch
cargo run --release -p misketch              # welcome page, or the last project
cargo run --release -p misketch -- ~/Designs/Site   # open or create a project
```

`scripts/package.sh` builds `misketch.app` and a disk image into `dist/`.

Releases are not signed with a Developer ID yet, so macOS refuses the first launch of a downloaded copy ("misketch Not Opened"). Open System Settings › Privacy & Security and click Open Anyway, once; see [docs/RELEASING.md](docs/RELEASING.md).

Linux builds compile and run for development only (`scripts/setup-linux.sh` installs the libraries). There are no Linux releases.

## Prototypes

Connect frames with interactions in the inspector, then press `⌥⌘↩` (View › Present) to play the prototype in a window of its own: transitions run at the durations and easings you set, scrolling frames scroll, overlays open over the screen. Esc closes it. Claude plays prototypes through the same commands, in its own player, so it can click through a flow and check where it ends up.

## Design and code

- *Import web page…* (File menu) turns a page into editable layers: your running app (`http://localhost:3000`) or any `https` address. It is rendered without your logins by Google Chrome, Chromium, Microsoft Edge or Brave, one of which must be installed. Boxes, text, images, SVG, shadows and gradients come across, with auto layout where things are evenly stacked.
- The inspector's *Handoff › Code* writes a frame as HTML or as a React component with Tailwind classes (also CSS, SwiftUI and Compose). *Save to exports* writes the file and its images. Treat the result as a faithful starting point: it does not use your codebase's components.
- *Import tokens…* and *Export tokens…* sync variables with CSS custom properties (including Tailwind's `@theme`) or design token JSON. Exporting over an existing CSS file changes only the values that differ.
- Claude has all of these (`import.web`, `layer.html`, `layer.react`, `tokens.import`, `tokens.export`), and so does Claude Code in your repository through `misketch mcp`.

New to misketch? *Sample project* on the welcome page makes a small file to try things on.

## The agent

misketch uses the Claude Code you have installed, with your own login and settings. You talk to Claude in threads: start one in the right panel's Agent tab, from the command bar (`⌘K`, or `⌘↩` to continue the open thread), from a layer's context menu (*Ask Claude about this*, or a quick action such as renaming layers), or by pinning a comment on the canvas, which is a thread with Claude about that spot. Each thread has its own conversation and its own model and thinking level, and several threads can work at once, up to 100; the others wait their turn. Say which layers you mean with tags in the message: your selection is offered as tags, `@` finds a layer by name, and *Tag layers* turns clicks on the canvas into tags. Reference images go with a message too.

misketch runs Claude Code in the project folder and gives it misketch's commands as an MCP server. Each tool call runs as Claude, on the canvas, so its cursor, selection and changes appear as it works (one Claude cursor per working thread), and its run lands in the history as one group you can revert. You watch it build: a new tree of layers appears one layer at a time, its cursor travelling to each, starting while Claude is still writing it. Under each reply, a steps line names what it is doing and opens to every tool call it made. When Claude asks a question, the thread says `needs an answer` until you reply or dismiss it, in the Agent tab or at its pin.

- *Compare* under a reply (or holding `\` on the canvas) shows the page without that run before you decide to revert it.
- *Ask Claude for 3 variations* puts alternatives beside a layer; *Keep this variation* swaps one in.
- *Check design…* lists low-contrast and clipped text, buttons under 44 × 44px, colors outside the file's tokens, and near-miss alignment and spacing, and asks Claude to fix them. Claude has the same check (`design.check`) and runs it on its own work before finishing.
- *Project brief…* edits the project's `CLAUDE.md`, which Claude follows in every thread.
- While misketch is in the background, a system notification says when a run ends or asks something.
- Install Claude Code and sign in once in a terminal (`claude`). If misketch cannot find it, the thread says what to do.
- Extra MCP servers go in the project's `.mcp.json` (Claude Code's own format), or under Window › MCP servers….
- When one of them (or a web page) answers with a link to an image or SVG, Claude passes the link on and misketch downloads the file into the project: https links, or http ones from this machine, up to 20 MB.

### Projects from other people

A project folder can name programs to run: its `.mcp.json` servers, and the hooks, helpers, skills and commands in its `.claude/` folder. misketch leaves all of them out until you allow them in the Agent tab (or *Review project commands…*), which shows each one in full; a change asks again. Its `CLAUDE.md` is always read. What you allowed is kept on your machine, never in the project. Claude itself cannot allow anything.
- `misketch mcp [project]` serves the same commands over stdio, so Claude Code in a terminal, or any MCP client, can work on a project or an open window.

## Projects on disk

A project is a folder you choose. Nothing about it is stored anywhere else.

```
<project>/
  misketch.json        name and page order
  pages/<id>.json      one file per page, diff-friendly JSON
  assets/              images, named by content hash
  fonts/               fonts that travel with the project
  exports/             default export destination
  .mcp.json            MCP servers for this project
  .misketch/           local state: history, Claude's threads (agent/threads/), saved versions (not for version control)
```

Settings, what you allowed projects to run, recent projects, the projects open when you quit (reopened as tabs at the next launch, unless you pass a folder) and window placement, including how wide you left the right panel, live in `~/Library/Application Support/misketch`.

## Updates and releases

Release builds check GitHub releases at launch and download a new version in the background. The top bar then says "Version X is ready. Restart to update". misketch › Check for updates checks on demand. Development builds never update themselves. [docs/RELEASING.md](docs/RELEASING.md) explains how a release is cut and packaged.

## Repository

```
crates/core     document model, edits, geometry, text, auto layout, project files
crates/render   document to pixels, canvas tiles, export
crates/import   SVG and web page import
crates/editor   actors, selection, the command set, per-actor history
crates/agent    Claude Code driver and MCP server
crates/update   self-update from GitHub releases
crates/app      the macOS client (GPUI)
```

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) is the map of the crates and their interfaces.
- [docs/FEATURES.md](docs/FEATURES.md) tracks what is built.
- [DESIGN.md](DESIGN.md) is the design system for the interface.
- [AGENTS.md](AGENTS.md) explains how code is written here.
