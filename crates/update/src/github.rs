//! The GitHub releases API: listing releases and downloading their assets.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::http::{Response, StatusCode};

use crate::platform::Platform;
use crate::{CheckError, InstallError, Progress, Release};

/// The repository's web address, from the workspace `repository` key.
const REPOSITORY_URL: &str = env!("CARGO_PKG_REPOSITORY");
const API: &str = "https://api.github.com";
/// Replaces [`API`]. Internal: it exists so the updater can be exercised
/// against a local server, which may use plain `http` on a loopback address.
const API_OVERRIDE_VARIABLE: &str = "MISKETCH_UPDATE_API";
const TOKEN_VARIABLE: &str = "MISKETCH_GITHUB_TOKEN";
const CHECKSUMS_ASSET: &str = "SHA256SUMS";
/// Enough to find the newest release for every platform even when several
/// pre-releases or a platform-less release were published in between.
const RELEASES_PER_PAGE: u32 = 30;

/// A client for one repository's releases.
pub(crate) struct GitHub {
    agent: ureq::Agent,
    api: String,
    /// `owner/name`.
    repository: String,
    token: Option<String>,
}

/// A release as GitHub lists it.
#[derive(Deserialize)]
pub(crate) struct ListedRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    pub draft: bool,
    pub prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

/// A file attached to a release.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Asset {
    pub name: String,
    size: u64,
    /// The API address of the asset. Unlike `browser_download_url` it also
    /// works for private repositories when a token is sent.
    url: String,
}

impl ListedRelease {
    /// This release as an installable [`Release`] for `platform`, or `None`
    /// if its tag is not a version or it lacks the platform's package or the
    /// checksums file.
    pub fn for_platform(self, platform: Platform) -> Option<Release> {
        let version = semver::Version::parse(self.tag_name.trim_start_matches('v')).ok()?;
        let wanted = platform.asset_name(&version);
        let asset = self
            .assets
            .iter()
            .find(|asset| asset.name == wanted)?
            .clone();
        let checksums = self
            .assets
            .iter()
            .find(|asset| asset.name == CHECKSUMS_ASSET)?
            .clone();
        let published_at = self
            .published_at
            .as_deref()
            .and_then(|date| humantime::parse_rfc3339(date).ok())
            .unwrap_or(UNIX_EPOCH);
        Some(Release {
            version,
            notes: self.body.unwrap_or_default(),
            published_at,
            download_size: asset.size,
            page_url: self.html_url,
            asset,
            checksums,
        })
    }
}

impl GitHub {
    pub fn new() -> Self {
        let api_override = std::env::var(API_OVERRIDE_VARIABLE)
            .ok()
            .filter(|api| !api.is_empty());
        let config = ureq::Agent::config_builder()
            .https_only(api_override.is_none())
            .http_status_as_error(false)
            .user_agent(concat!("misketch-updater/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .build();
        Self {
            agent: config.into(),
            api: api_override.unwrap_or_else(|| API.to_owned()),
            repository: REPOSITORY_URL
                .trim_start_matches("https://github.com/")
                .trim_end_matches('/')
                .to_owned(),
            token: std::env::var(TOKEN_VARIABLE)
                .ok()
                .filter(|token| !token.trim().is_empty()),
        }
    }

    /// The most recent releases, newest first, as GitHub lists them.
    pub fn releases(&self) -> Result<Vec<ListedRelease>, CheckError> {
        let url = format!(
            "{}/repos/{}/releases?per_page={RELEASES_PER_PAGE}",
            self.api, self.repository
        );
        let mut response = self
            .get(&url, "application/vnd.github+json")
            .map_err(|error| CheckError::Unreachable(error.to_string()))?;
        match response.status() {
            StatusCode::OK => response.body_mut().read_json().map_err(|error| {
                CheckError::UnexpectedResponse(format!("the release list is malformed: {error}"))
            }),
            StatusCode::NOT_FOUND => Err(CheckError::NotVisible {
                repository: self.repository.clone(),
            }),
            StatusCode::UNAUTHORIZED => Err(CheckError::TokenRejected),
            _ if rate_limited(&response) => Err(CheckError::RateLimited {
                resets_at: rate_limit_reset(&response),
            }),
            status if status.is_server_error() => {
                Err(CheckError::Unreachable(format!("GitHub answered {status}")))
            }
            status => Err(CheckError::UnexpectedResponse(format!(
                "GitHub answered {status}"
            ))),
        }
    }

    /// The SHA-256 of `release`'s package, as published in its checksums file.
    pub fn checksum_of(&self, release: &Release) -> Result<[u8; 32], InstallError> {
        let mut response = self.fetch_asset(&release.checksums, release)?;
        let listing = response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_string()
            .map_err(|error| download_error(release, error))?;
        listing
            .lines()
            .find_map(|line| {
                let (hash, name) = line.split_once(char::is_whitespace)?;
                // `sha256sum` marks binary mode with a leading `*`.
                let name = name.trim_start().trim_start_matches('*').trim_end();
                (name == release.asset.name)
                    .then(|| decode_hex(hash))
                    .flatten()
            })
            .ok_or_else(|| InstallError::ChecksumMissing {
                version: release.version.clone(),
            })
    }

    /// Downloads `release`'s package to `destination` and returns its
    /// SHA-256.
    pub fn download(
        &self,
        release: &Release,
        destination: &Path,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<[u8; 32], InstallError> {
        let response = self.fetch_asset(&release.asset, release)?;
        let total = release.download_size;
        let mut body = response.into_body().into_reader();
        let mut file = File::create(destination).map_err(InstallError::Replace)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        let mut downloaded = 0;
        on_progress(Progress { downloaded, total });
        loop {
            let read = body
                .read(&mut buffer)
                .map_err(|error| download_error(release, error))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read])
                .map_err(InstallError::Replace)?;
            downloaded += read as u64;
            on_progress(Progress { downloaded, total });
        }
        file.sync_all().map_err(InstallError::Replace)?;
        if downloaded != total {
            return Err(download_error(
                release,
                format!("received {downloaded} of {total} bytes"),
            ));
        }
        Ok(hasher.finalize().into())
    }

    fn fetch_asset(
        &self,
        asset: &Asset,
        release: &Release,
    ) -> Result<Response<ureq::Body>, InstallError> {
        // Without the override, the agent refuses anything but https. With
        // it, assets must still come from the overriding server or https.
        if !(asset.url.starts_with("https://") || asset.url.starts_with(&self.api)) {
            return Err(download_error(
                release,
                format!("refused insecure address {}", asset.url),
            ));
        }
        let response = self
            .get(&asset.url, "application/octet-stream")
            .map_err(|error| download_error(release, error))?;
        match response.status() {
            StatusCode::OK => Ok(response),
            status => Err(download_error(
                release,
                format!("GitHub answered {status} for {}", asset.name),
            )),
        }
    }

    fn get(&self, url: &str, accept: &str) -> Result<Response<ureq::Body>, ureq::Error> {
        let mut request = self
            .agent
            .get(url)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &self.token {
            // ureq drops this header when GitHub redirects the download to
            // its storage host, so the token never leaves api.github.com.
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        request.call()
    }
}

fn download_error(release: &Release, reason: impl ToString) -> InstallError {
    InstallError::Download {
        version: release.version.clone(),
        reason: reason.to_string(),
    }
}

fn rate_limited(response: &Response<ureq::Body>) -> bool {
    let status = response.status();
    let exhausted = response
        .headers()
        .get("x-ratelimit-remaining")
        .is_some_and(|remaining| remaining == "0");
    status == StatusCode::TOO_MANY_REQUESTS || (status == StatusCode::FORBIDDEN && exhausted)
}

fn rate_limit_reset(response: &Response<ureq::Body>) -> Option<SystemTime> {
    let seconds: u64 = response
        .headers()
        .get("x-ratelimit-reset")?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    Some(UNIX_EPOCH + Duration::from_secs(seconds))
}

fn decode_hex(text: &str) -> Option<[u8; 32]> {
    let text = text.as_bytes();
    if text.len() != 64 {
        return None;
    }
    let mut bytes = [0; 32];
    for (byte, pair) in bytes.iter_mut().zip(text.chunks_exact(2)) {
        let pair = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(bytes)
}
