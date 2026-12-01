# Releasing

How a misketch release is cut, what it contains, and how installed clients update themselves from it.

## Cut a release

1. Set the new version in the root `Cargo.toml`, under `[workspace.package]` (`version = "0.3.0"`). Every crate inherits it. Use a pre-release suffix (`0.3.0-beta.1`) for a pre-release.
2. Run `cargo check --workspace` so `Cargo.lock` picks up the new version, and commit both files.
3. Tag the commit and push the tag:
   ```sh
   git tag v0.3.0
   git push origin v0.3.0
   ```
4. The **Release** workflow (`.github/workflows/release.yml`) runs. It fails early if the tag is not `v` followed by the workspace version. Otherwise it builds the four platforms, writes `SHA256SUMS` and publishes a GitHub release titled `misketch 0.3.0`, with notes generated from the merged pull requests. A version with a `-` suffix is published as a pre-release.
5. Edit the release notes on GitHub if needed. The client shows them as written (Markdown).

**Dry run.** In GitHub, open Actions › Release › Run workflow. It builds and packages every platform and uploads the packages as workflow artifacts. It does not publish anything.

**Locally.** `scripts/package.sh` builds and packages for this machine (or pass a target, see the script header) into `dist/`. The workflow runs the same script, so a local package is identical to the released one apart from signing.

## What a release contains

| Asset | Platform | Used for |
|---|---|---|
| `misketch-<version>-macos-arm64.dmg` | macOS, Apple silicon | First install: drag `misketch.app` to Applications |
| `misketch-<version>-macos-x64.dmg` | macOS, Intel | First install |
| `misketch-<version>-macos-arm64.tar.gz` | macOS, Apple silicon | Updates (holds `misketch.app`) |
| `misketch-<version>-macos-x64.tar.gz` | macOS, Intel | Updates |
| `misketch-<version>-linux-x64.tar.gz` | Linux x86-64 (glibc 2.35 or newer) | First install and updates |
| `misketch-<version>-windows-x64.zip` | Windows x64 | First install and updates |
| `SHA256SUMS` | all | Checksums of every asset above |

`<version>` is the version without the `v` (`0.3.0`, `0.3.0-beta.1`).

### Naming convention (the contract with `misketch-update`)

The updater finds its package purely by name, so these rules must hold for every release:

- The tag is `v<version>`, where `<version>` is a semantic version.
- The update package is named `misketch-<version>-<platform>.<extension>`, with `<platform>` one of `macos-arm64`, `macos-x64`, `linux-x64`, `windows-x64`, and `<extension>` `tar.gz` (macOS, Linux) or `zip` (Windows).
- The package holds exactly one top-level folder named like the package without its extension (`misketch-0.3.0-linux-x64/`). Inside it is the payload: `misketch.app` on macOS, the `misketch` executable on Linux, `misketch.exe` on Windows. Other files next to the payload are ignored by the updater.
- The release has an asset named `SHA256SUMS` in `sha256sum` format (`<hex>  <file name>`, one per line) that lists the update package.

A release missing either the platform's package or `SHA256SUMS` is invisible to that platform's updater, so a failed platform build never offers a broken update. `scripts/package.sh` produces these names; `crates/update/src/platform.rs` reads them. Change both together.

### Linux contents

The tarball holds `misketch`, `misketch.desktop`, `icons/hicolor/…` and `install.sh`. Running `./install.sh` installs for the current user into `~/.local` (binary in `~/.local/bin`, menu entry, icons); set `PREFIX` for another location. A location the user can write is what lets misketch update itself. To uninstall, delete `~/.local/bin/misketch`, `~/.local/share/applications/misketch.desktop` and `~/.local/share/icons/hicolor/*/apps/misketch.*`.

The Linux build runs on Ubuntu 22.04 so the binary works on distributions with glibc 2.35 or newer. When GitHub retires that image, move to the oldest image still offered and update the glibc note above.

### Icon

`packaging/icons/misketch.svg` is the source. `scripts/icons.sh` renders it into `packaging/icons/png/`, `misketch.icns` and `misketch.ico` (needs `rsvg-convert` and Python 3). The generated files are committed so release builds need no image tools; regenerate and commit them after changing the SVG.

## How updating works

`misketch-update` is a blocking library for a background thread:

```ignore
let updater = Updater::new(env!("CARGO_PKG_VERSION"));
if let Some(release) = updater.check()? {
    updater.install(&release, |progress| …)?;
    updater.restart()?;
}
```

**Check.** One request to `GET /repos/Chris-Kode/misketch/releases` (the repository comes from the workspace `repository` key). Drafts are ignored; pre-releases are ignored unless the running version is itself a pre-release or the client opts in with `with_prereleases()`. The newest release whose version is greater than the running one and that has this platform's package and `SHA256SUMS` is returned with its version, notes, publication date, download size and page address. When GitHub cannot be asked (repository private or missing, no network, rate limit, a rejected token) `check` returns a `CheckError` for the log; the person never needs to act on it.

**Install.**

1. Find the installation from the running executable and refuse early, with a message that says what to do, when it cannot be replaced: not an installed release, macOS App Translocation (opened from Downloads or a disk image), a package-manager location on Linux (`/usr`, Nix, Snap, Flatpak), or a folder the account cannot write.
2. Create a hidden staging folder (`.misketch-update-…`) next to the installation, so every later rename stays on one file system.
3. Read the expected SHA-256 from `SHA256SUMS`, download the package with progress while hashing it, and refuse to continue on a missing checksum, a mismatch or a short download.
4. Unpack defensively: no absolute paths, no `..`, no hard links or devices, symbolic links only when they stay inside the package, at most 2 GiB unpacked.
5. Replace the installation:
   - **macOS**: the whole `.app` bundle the binary runs from. The installed bundle is renamed to `<name>.app.old`, the new bundle renamed into place, the old one deleted. If the second rename fails, the old bundle is renamed back.
   - **Linux**: the new executable is renamed over the old one. The rename is atomic and the running process keeps its own copy.
   - **Windows**: a running `.exe` cannot be overwritten but can be renamed. `misketch.exe` is renamed to `misketch.exe.old`, the new one takes its name, and the old one is renamed back if that fails. The `.old` file is removed at a later start, once nothing runs from it.

   Until the final rename, the installed version is untouched; if anything fails, it keeps working.
6. The staging folder is removed. `Updater::new` removes what an interrupted or earlier update left behind: `<name>.old`, and staging folders older than an hour.

**Restart.** `restart()` starts the installed executable with the same arguments and exits the process. The client saves first.

**What the client does.** It decides when to check, remembers when it last checked and which version the person chose to skip, shows "Version 0.3.0 is ready. Restart to update", and does not offer updates in development builds.

### Private repository

While the repository is private, GitHub answers 404 to anyone without access, and clients quietly report `CheckError::NotVisible`. To check and install from a private repository (for example, on the owner's machine), set `MISKETCH_GITHUB_TOKEN` to a fine-grained token with read access to the repository's contents. The token is sent only to `api.github.com`; downloads are redirected to GitHub's storage host without it.

**When the repository becomes public, nothing changes in code.** Checks and downloads start working for everyone, unauthenticated, within GitHub's limit of 60 API requests per hour per IP address (a check is one request; a download is two).

## Verification and its limits

Every download is verified against the SHA-256 in the release's `SHA256SUMS`, over HTTPS only.

What this protects against:

- Corrupted or truncated downloads.
- A tampered file on a mirror, cache or proxy between GitHub and the client, as long as `SHA256SUMS` itself comes from GitHub over HTTPS.
- Installing a package that does not belong to the release.

What it does not protect against:

- **Anyone who can publish a release.** The checksum file sits next to the package in the same release. Whoever can change one can change the other: a leaked token with `contents: write`, a compromised GitHub account of a maintainer, or a compromised workflow. In those cases the client installs whatever was published.
- A compromise of GitHub itself or of the TLS chain to it.

### Recommended next step: signed releases

Sign the checksums with a key that never lives on GitHub, and compile the public key into the client:

1. The owner creates an Ed25519 key pair with [minisign](https://jedisct1.github.io/minisign/) (`minisign -G`), keeps the secret key offline or in a hardware token, and commits only the public key.
2. For each release, after the workflow publishes, the owner downloads `SHA256SUMS`, signs it (`minisign -Sm SHA256SUMS`) and uploads `SHA256SUMS.minisig` to the release. (Signing inside the workflow is possible with the secret key as a repository secret, but then a compromised workflow can sign too; offline signing is what makes the signature meaningful.)
3. `misketch-update` downloads `SHA256SUMS.minisig`, verifies it with the built-in public key (a small pure-Rust crate such as `minisign-verify`), and refuses releases without a valid signature.

The owner needs to provide: the key pair (public key committed, secret key kept safe), and a decision on whether signing is manual (more secure) or done in the workflow (more convenient). Platform code signing (below) is separate: it is what Gatekeeper and SmartScreen check on first launch, and it does not replace this check for updates.

## Code signing and notarization

Releases are currently unsigned. macOS builds are signed ad hoc, which Apple silicon requires to run at all.

What people see without signing:

- **macOS**: Gatekeeper blocks the first launch of an app downloaded in a browser. Open System Settings › Privacy & Security and choose "Open Anyway" (once). Updates installed by misketch itself are not quarantined and open normally.
- **Windows**: SmartScreen may warn on the first launch of a downloaded `.exe`. Choose "More info" › "Run anyway".

### macOS (Developer ID and notarization)

The workflow signs and notarizes when these repository secrets exist (Settings › Secrets and variables › Actions), and skips those steps otherwise:

| Secret | Value |
|---|---|
| `MACOS_CERTIFICATE` | The "Developer ID Application" certificate with its private key, exported as `.p12` and base64-encoded (`base64 -i cert.p12`) |
| `MACOS_CERTIFICATE_PASSWORD` | The password chosen when exporting the `.p12` |
| `MACOS_SIGNING_IDENTITY` | The certificate's name, e.g. `Developer ID Application: Jane Doe (TEAMID1234)` |
| `MACOS_NOTARY_APPLE_ID` | The Apple ID used for notarization |
| `MACOS_NOTARY_TEAM_ID` | The 10-character team ID |
| `MACOS_NOTARY_PASSWORD` | An app-specific password for that Apple ID (appleid.apple.com › Sign-In and Security) |

With them, `scripts/package.sh` signs the bundle with the hardened runtime, notarizes and staples it before packing the update `.tar.gz`, then signs, notarizes and staples the `.dmg`. The owner needs a paid Apple Developer Program membership to get the certificate. The same variables (with the certificate in the login keychain) make a local `scripts/package.sh` sign too.

The bundle identifier is `io.github.chris-kode.misketch` (`packaging/macos/Info.plist`). Choose the final one before the first public release: macOS ties permissions and settings to it, so it should not change afterwards.

### Windows

Signing needs a code-signing certificate (OV or EV) or Azure Trusted Signing. Neither is set up. The natural place is a step in the `windows-x64` build job, after `scripts/package.sh` builds `misketch.exe` and before it is zipped, using `signtool sign /fd sha256 /tr <timestamp-url> /td sha256`. Signing also builds SmartScreen reputation faster.

## Continuous integration

`.github/workflows/ci.yml` runs on every push and pull request: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo check --workspace` on Linux, and `cargo check --workspace` on macOS and Windows. There is no test step: the project has no tests (AGENTS.md).

## For maintainers: exercising the updater locally

`MISKETCH_UPDATE_API` replaces `https://api.github.com` as the base address, and allows plain `http` for that address only. It exists so the updater can be run against a local server that imitates `GET /repos/<owner>/<name>/releases` and serves assets at the `url` fields it returns (with `Accept: application/octet-stream`). It is not a setting for people and is never shown in the interface.
