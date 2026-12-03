# Releasing

misketch is released for **macOS on Apple silicon** only. This is how a release is cut, what it contains, and how installed apps update themselves from it. Linux builds exist only for development: they compile, but there are no Linux releases and the updater there reports that no build is available.

## Cut a release

1. Set the new version in the root `Cargo.toml`, under `[workspace.package]` (`version = "0.3.0"`). Every crate inherits it. Use a pre-release suffix (`0.3.0-beta.1`) for a pre-release.
2. Run `cargo check --workspace` so `Cargo.lock` picks up the new version, and commit both files.
3. Tag the commit and push the tag:
   ```sh
   git tag v0.3.0
   git push origin v0.3.0
   ```
4. The **Release** workflow (`.github/workflows/release.yml`) runs. It fails early if the tag is not `v` followed by the workspace version. Otherwise it builds and packages on a macOS (Apple silicon) runner and publishes a GitHub release titled `misketch 0.3.0`, with notes generated from the merged pull requests. A version with a `-` suffix is published as a pre-release.
5. Edit the release notes on GitHub if needed. The app shows them as written (Markdown).

**Dry run.** In GitHub, open Actions › Release › Run workflow, or push a commit to any branch whose message contains `[package]`. Either way it builds and packages, and uploads the packages as a workflow artifact you can download from the run's page. It does not publish anything.

**Locally.** On a Mac, `scripts/package.sh` builds and packages into `dist/`. The workflow runs the same script, so a local package is identical to the released one apart from signing.

## What a release contains

| Asset | Used for |
|---|---|
| `misketch-<version>-macos-arm64.dmg` | First install: open it and drag `misketch.app` to Applications |
| `misketch-<version>-macos-arm64.tar.gz` | Updates: holds `misketch.app` |
| `SHA256SUMS` | Checksums of both |

`<version>` is the version without the `v` (`0.3.0`, `0.3.0-beta.1`). The app bundle has the bundle identifier `io.github.chris-kode.misketch`, the version in `CFBundleShortVersionString` and `CFBundleVersion` (numeric part only), high-resolution support, the icon, and accepts folders (a project is a folder) dropped on its icon. The template is `packaging/macos/Info.plist`. The minimum macOS version is 11.

### Naming convention (the contract with `misketch-update`)

The updater finds its package purely by name, so these rules must hold for every release:

- The tag is `v<version>`, where `<version>` is a semantic version.
- The update package is named `misketch-<version>-macos-arm64.tar.gz`.
- It holds exactly one top-level folder, `misketch-<version>-macos-arm64/`, and in it `misketch.app`.
- The release has an asset named `SHA256SUMS` in `sha256sum` format (`<hex>  <file name>`, one per line) that lists the update package.

A release missing the update package or `SHA256SUMS` is invisible to the updater, so a failed build never offers a broken update. `scripts/package.sh` produces these names; `crates/update/src/platform.rs` reads them. Change both together.

### Icon

`packaging/icons/misketch.svg` is the source: one ink path between two anchor points, on paper. `scripts/icons.sh` renders it into `packaging/icons/misketch.icns` (needs `rsvg-convert` from librsvg, and Python 3). The `.icns` is committed so release builds need no image tools; regenerate and commit it after changing the SVG.

## How updating works

`misketch-update` is a blocking library for a background thread:

```ignore
let updater = Updater::new(env!("CARGO_PKG_VERSION"));
if let Some(release) = updater.check()? {
    updater.install(&release, |progress| …)?;
    updater.restart()?;
}
```

**Check.** One request to `GET /repos/Chris-Kode/misketch/releases` (the repository comes from the workspace `repository` key). Drafts are ignored; pre-releases are ignored unless the running version is itself a pre-release or the app opts in with `with_prereleases()`. The newest release whose version is greater than the running one and that has the update package and `SHA256SUMS` is returned with its version, notes, publication date, download size and page address. When GitHub cannot be asked (repository private or missing, no network, rate limit, a rejected token) or the machine is not an Apple silicon Mac, `check` returns a `CheckError` for the log; the person never needs to act on it.

**Install.**

1. Find the `.app` bundle the running executable belongs to (`misketch.app/Contents/MacOS/misketch`), and refuse early, with a message that says what to do, when it cannot be replaced: not running from a bundle (a development build), App Translocation (macOS runs an app opened straight from Downloads or a disk image from a temporary read-only copy), or a folder the account cannot write.
2. Create a hidden staging folder (`.misketch-update-…`) next to the bundle, usually in `/Applications`, so every later rename stays on one file system.
3. Read the expected SHA-256 from `SHA256SUMS`, download the package with progress while hashing it, and refuse to continue on a missing checksum, a mismatch or a short download.
4. Unpack defensively: no absolute paths, no `..`, no hard links or devices, symbolic links only when they stay inside the package, at most 2 GiB unpacked.
5. Replace the bundle with two renames: the installed bundle moves into the staging folder, the new one moves to where it was. If the second rename fails, the first is undone. Until then the installed app is untouched, so a failure at any step leaves the current version working. In the unlikely case that putting it back also fails, the staging folder is kept and the error says where the previous version is.
6. The staging folder, with the previous bundle, is deleted. One left by a crash or a forced quit is removed by `Updater::new` once it is an hour old (younger ones may belong to another instance that is updating right now).

The running process keeps working from its already-loaded code until it restarts. Downloads made by the updater are not quarantined, so the updated app opens without a Gatekeeper prompt.

**Restart.** `restart()` starts the installed executable with the same arguments and exits the process. The app saves first.

**What the app does.** It decides when to check, remembers when it last checked and which version the person chose to skip, shows "Version 0.3.0 is ready. Restart to update", and does not offer updates in development builds.

### Private repository

While the repository is private, GitHub answers 404 to anyone without access, and apps quietly report `CheckError::NotVisible`. To check and install from a private repository (for example, on the owner's machine), set `MISKETCH_GITHUB_TOKEN` to a fine-grained token with read access to the repository's contents. Apps launched from the Finder do not see shell variables; use `launchctl setenv MISKETCH_GITHUB_TOKEN …` or start the app from a terminal. The token is sent only to `api.github.com`; downloads are redirected to GitHub's storage host without it.

**When the repository becomes public, nothing changes in code.** Checks and downloads start working for everyone, unauthenticated, within GitHub's limit of 60 API requests per hour per IP address (a check is one request; an install is two more).

## Verification and its limits

Every download is verified against the SHA-256 in the release's `SHA256SUMS`, over HTTPS only.

What this protects against:

- Corrupted or truncated downloads.
- A tampered file on a mirror, cache or proxy between GitHub and the app, as long as `SHA256SUMS` itself comes from GitHub over HTTPS.
- Installing a package that does not belong to the release.

What it does not protect against:

- **Anyone who can publish a release.** The checksum file sits next to the package in the same release. Whoever can change one can change the other: a leaked token with `contents: write`, a compromised GitHub account of a maintainer, or a compromised workflow. In those cases the app installs whatever was published.
- A compromise of GitHub itself or of the TLS chain to it.

Developer ID signing (below) does not close this gap on its own: the updater does not check the new bundle's code signature, and Gatekeeper does not check downloads that are not quarantined.

### Recommended next step: signed releases

Sign the checksums with a key that never lives on GitHub, and compile the public key into the app:

1. The owner creates an Ed25519 key pair with [minisign](https://jedisct1.github.io/minisign/) (`minisign -G`), keeps the secret key offline or in a hardware token, and commits only the public key.
2. For each release, after the workflow publishes, the owner downloads `SHA256SUMS`, signs it (`minisign -Sm SHA256SUMS`) and uploads `SHA256SUMS.minisig` to the release. (Signing inside the workflow is possible with the secret key as a repository secret, but then a compromised workflow can sign too; offline signing is what makes the signature meaningful.)
3. `misketch-update` downloads `SHA256SUMS.minisig`, verifies it with the built-in public key (a small pure-Rust crate such as `minisign-verify`), and refuses releases without a valid signature.

The owner needs to provide the key pair (public key committed, secret key kept safe) and decide whether signing is manual (more secure) or done in the workflow (more convenient).

Once releases are Developer ID signed, a second, complementary check is cheap: before swapping, verify that the new bundle is signed by the same team as the running one (`SecStaticCodeCheckValidity` with a requirement on the team identifier).

## Code signing and notarization

Releases are currently unsigned. The app is signed ad hoc, which Apple silicon requires to run at all.

Without Developer ID signing, Gatekeeper blocks the first launch of an app downloaded in a browser. Open System Settings › Privacy & Security and choose "Open Anyway" (once). Updates installed by misketch itself are not quarantined and open normally.

The workflow signs and notarizes when these repository secrets exist (Settings › Secrets and variables › Actions), and skips those steps otherwise:

| Secret | Value |
|---|---|
| `MACOS_CERTIFICATE` | The "Developer ID Application" certificate with its private key, exported as `.p12` and base64-encoded (`base64 -i cert.p12`) |
| `MACOS_CERTIFICATE_PASSWORD` | The password chosen when exporting the `.p12` |
| `MACOS_SIGNING_IDENTITY` | The certificate's name, e.g. `Developer ID Application: Jane Doe (TEAMID1234)` |
| `MACOS_NOTARY_APPLE_ID` | The Apple ID used for notarization |
| `MACOS_NOTARY_TEAM_ID` | The 10-character team ID |
| `MACOS_NOTARY_PASSWORD` | An app-specific password for that Apple ID (account.apple.com › Sign-In and Security) |

With them, `scripts/package.sh` signs the bundle with the hardened runtime, notarizes and staples it before packing the update `.tar.gz`, then signs, notarizes and staples the `.dmg`. Without the notary secrets it signs but does not notarize. The owner needs a paid Apple Developer Program membership to get the certificate. The same variables, with the certificate in the login keychain, make a local `scripts/package.sh` sign too.

The bundle identifier is `io.github.chris-kode.misketch` (in `packaging/macos/Info.plist`), confirmed by the owner. macOS ties permissions and settings to it, so it should not change after the first public release.

The owner's decisions so far: releases stay unsigned until a Developer ID is added through the secrets above, and the repository has no license yet; one has to be chosen before it goes public.

## Continuous integration

`.github/workflows/ci.yml` runs on every push and pull request:

- **macOS (Apple silicon)**: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace`.
- **Linux**: `cargo clippy` and `cargo check` the same way, so the workspace keeps building where development sessions run.

There is no test step: the project has no tests (AGENTS.md).

`.github/workflows/mac-run.yml` is not part of CI. macOS runners bill at ten times the Linux rate; a Mac run takes about five minutes, so the account's Actions spending limit is worth watching (it stopped runs for some hours on 2 December 2026). Run by hand or with `[mac-run]` in a commit message, it starts the package of the latest Release dry run on a macOS runner, drives it and uploads screenshots and frame costs for a person to read. It asserts nothing. It covers launch, the agent's tools, pointer, wheel and key input at 2x, the top bar and window tabs, the save panel, a self-update from a local release server and the first open of a quarantined copy.

## For maintainers: exercising the updater locally

`MISKETCH_UPDATE_API` replaces `https://api.github.com` as the base address, and allows plain `http` for that address only. It exists so the updater can be run against a local server that imitates `GET /repos/<owner>/<name>/releases` and serves assets at the `url` fields it returns (with `Accept: application/octet-stream`). It is not a setting for people and is never shown in the interface.
