//! In-app update check: compare the running version against the
//! latest GitHub release of `VertexShihab/VertexTV-Desktop`.
//!
//! Pattern adapted from AniFam's `anifam-core/src/update.rs`
//! (check-only + link): no auth, no secrets — the public releases
//! API — and no download/install in this round; the frontend opens
//! the release page via `open_external` (github.com only). A bad
//! tag or a network failure never counts as an update: the check
//! fails closed with a friendly error and the user is not nagged.
//!
//! The request goes through the shared `ApiClient` (`client()`, so
//! the user's proxy settings apply) with a per-request 10 s timeout
//! and a VertexTV User-Agent (GitHub rejects UA-less requests).

use serde::Serialize;
use std::cmp::Ordering;
use std::time::Duration;
use tauri::State;

/// The public releases API for this repo. `/releases/latest` returns
/// the newest non-prerelease, non-draft release.
pub const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/VertexShihab/VertexTV-Desktop/releases/latest";

/// Fallback destination when a release payload carries no usable
/// `html_url` — still a github.com URL, so `open_external` allows it.
pub const RELEASES_PAGE_URL: &str =
    "https://github.com/VertexShihab/VertexTV-Desktop/releases/latest";

/// The check must never stall the app: 10 s, then it fails quietly.
pub const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// Result of `check_update`, camelCase on the JS side:
/// `{ current, latest, available, url }`. `latest` is the newest
/// release version without its leading `v` (e.g. `"0.5.0"`); `url`
/// is the GitHub release page. Both are `null` only when the
/// payload had no parseable tag — transport/HTTP failures are
/// `Err(String)` instead, so the manual check can report them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: Option<String>,
    pub available: bool,
    pub url: Option<String>,
}

/// A `MAJOR.MINOR.PATCH` version, optionally with a pre-release
/// suffix. Parsed from tags like `v0.5.0` or plain `0.5.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// `Some("beta.1")` for `0.5.0-beta.1`; `None` for a plain
    /// release. A release outranks its own pre-release.
    pub pre: Option<String>,
}

impl SemVer {
    /// Parse a version string. A leading `v`/`V` is stripped, build
    /// metadata (`+...`) is ignored, missing minor/patch parts
    /// default to `0`, and anything non-numeric fails.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let s = s
            .strip_prefix('v')
            .or_else(|| s.strip_prefix('V'))
            .unwrap_or(s);
        let s = s.split('+').next().unwrap_or(s);
        let (core, pre) = match s.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, Some(pre.to_string())),
            _ => (s, None),
        };
        let mut parts = core.split('.');
        let num = |p: Option<&str>| -> Option<u64> {
            match p {
                None => Some(0),
                Some("") => None,
                Some(x) => x.parse::<u64>().ok(),
            }
        };
        let major = num(parts.next())?;
        let minor = num(parts.next())?;
        let patch = num(parts.next())?;
        // A fourth numeric part is not a version we ship.
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    /// Semver ordering: numbers first, then a release outranks its
    /// pre-release, then pre-release identifiers compare segment by
    /// segment (numeric segments numerically, the rest lexically).
    pub fn cmp_semver(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then(self.minor.cmp(&other.minor))
            .then(self.patch.cmp(&other.patch))
            .then(match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => cmp_prerelease(a, b),
            })
    }
}

fn cmp_prerelease(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(nx), Ok(ny)) => nx.cmp(&ny),
                    _ => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Whether `latest` is a newer version than `current`. Unparseable
/// tags never count as an update.
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (SemVer::parse(current), SemVer::parse(latest)) {
        (Some(c), Some(l)) => l.cmp_semver(&c) == Ordering::Greater,
        _ => false,
    }
}

/// Build the `UpdateInfo` for one GitHub release payload. Returns
/// `None` when the payload has no usable `tag_name`. A missing or
/// non-github `html_url` falls back to the releases page, so the
/// frontend's "View release" button always has somewhere to go.
pub fn update_info_from_release(current: &str, json: &serde_json::Value) -> Option<UpdateInfo> {
    let tag = json.get("tag_name")?.as_str()?;
    let latest = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(tag)
        .trim()
        .to_string();
    SemVer::parse(&latest)?;
    let url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|u| u.starts_with("https://github.com/"))
        .map(String::from)
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_string());
    Some(UpdateInfo {
        current: current.to_string(),
        available: is_newer(current, &latest),
        latest: Some(latest),
        url: Some(url),
    })
}

/// Ask the public GitHub releases API for the latest release and
/// compare it with the running version. A transport failure, a
/// non-2xx status, or an unexpected payload is a friendly
/// `Err(String)`, never a panic and never an update.
#[tauri::command]
pub async fn check_update(state: State<'_, crate::AppState>) -> Result<UpdateInfo, String> {
    let current = env!("CARGO_PKG_VERSION");
    let resp = state
        .api
        .client()
        .get(RELEASES_LATEST_URL)
        .header(
            reqwest::header::USER_AGENT,
            concat!("VertexTV/", env!("CARGO_PKG_VERSION")),
        )
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(UPDATE_CHECK_TIMEOUT)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "Update check timed out — check your connection and try again.".to_string()
            } else if e.is_connect() {
                "Could not reach GitHub — check your connection and try again.".to_string()
            } else {
                "Could not check for updates — are you online?".to_string()
            }
        })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            403 | 429 => "GitHub rate limit reached — try again in a little while.".to_string(),
            404 => "No VertexTV releases found on GitHub yet.".to_string(),
            code => format!("Update check failed (GitHub returned HTTP {code})."),
        });
    }
    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| "Update check failed: unexpected reply from GitHub.".to_string())?;
    update_info_from_release(current, &json)
        .ok_or_else(|| "Update check failed: unexpected reply from GitHub.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_versions() {
        assert_eq!(
            SemVer::parse("v0.4.2"),
            Some(SemVer {
                major: 0,
                minor: 4,
                patch: 2,
                pre: None
            })
        );
        assert_eq!(SemVer::parse("0.4.2"), SemVer::parse("v0.4.2"));
        assert_eq!(SemVer::parse("V0.4.2"), SemVer::parse("v0.4.2"));
        assert_eq!(
            SemVer::parse("v0.5"),
            Some(SemVer {
                major: 0,
                minor: 5,
                patch: 0,
                pre: None
            })
        );
        assert_eq!(
            SemVer::parse("v0.5.0-beta.1").unwrap().pre,
            Some("beta.1".to_string())
        );
        // Build metadata does not affect the version.
        assert_eq!(SemVer::parse("v0.5.0+build7"), SemVer::parse("0.5.0"));
        assert_eq!(SemVer::parse("garbage"), None);
        assert_eq!(SemVer::parse("v0.4.x"), None);
        assert_eq!(SemVer::parse("v0.4.2.1"), None);
        assert_eq!(SemVer::parse(""), None);
        assert_eq!(SemVer::parse("v"), None);
    }

    #[test]
    fn version_ordering() {
        let cmp = |a: &str, b: &str| {
            SemVer::parse(a)
                .unwrap()
                .cmp_semver(&SemVer::parse(b).unwrap())
        };
        assert_eq!(cmp("v0.4.3", "0.4.2"), Ordering::Greater);
        assert_eq!(cmp("v0.5.0", "0.4.2"), Ordering::Greater);
        assert_eq!(cmp("v1.0.0", "0.9.9"), Ordering::Greater);
        // 10 > 9 numerically, not lexically.
        assert_eq!(cmp("v0.4.10", "0.4.9"), Ordering::Greater);
        assert_eq!(cmp("v0.4.2", "0.4.2"), Ordering::Equal);
        assert_eq!(cmp("0.4.2", "v0.4.2"), Ordering::Equal);
        assert_eq!(cmp("v0.4.2", "0.4.3"), Ordering::Less);
        // A release outranks its own pre-release.
        assert_eq!(cmp("v0.5.0", "v0.5.0-beta.1"), Ordering::Greater);
        assert_eq!(cmp("v0.5.0-beta.2", "v0.5.0-beta.1"), Ordering::Greater);
        assert_eq!(cmp("v0.5.0-beta.10", "v0.5.0-beta.9"), Ordering::Greater);
    }

    #[test]
    fn newer_detection() {
        assert!(is_newer("0.4.2", "v0.4.3"));
        assert!(is_newer("0.4.2", "v0.5.0"));
        assert!(is_newer("0.4.9", "v0.4.10"));
        assert!(!is_newer("0.4.2", "v0.4.2"));
        assert!(!is_newer("0.4.2", "0.4.2"));
        assert!(!is_newer("0.4.2", "v0.4.1"));
        assert!(!is_newer("0.4.2", "not-a-version"));
        // A pre-release of a newer version still counts as an update;
        // the same version's pre-release does not.
        assert!(is_newer("0.4.2", "v0.5.0-beta.1"));
        assert!(!is_newer("0.5.0", "v0.5.0-beta.1"));
    }

    fn fake_release_json() -> serde_json::Value {
        serde_json::json!({
            "tag_name": "v0.5.0",
            "html_url": "https://github.com/VertexShihab/VertexTV-Desktop/releases/tag/v0.5.0",
            "assets": [
                { "name": "VertexTV_0.5.0_x64-setup.exe", "browser_download_url": "https://github.com/VertexShihab/VertexTV-Desktop/releases/download/v0.5.0/VertexTV_0.5.0_x64-setup.exe" }
            ]
        })
    }

    #[test]
    fn release_parsing_reports_available_update() {
        let info = update_info_from_release("0.4.2", &fake_release_json()).expect("parse");
        assert_eq!(info.current, "0.4.2");
        assert_eq!(info.latest.as_deref(), Some("0.5.0"));
        assert!(info.available);
        assert_eq!(
            info.url.as_deref(),
            Some("https://github.com/VertexShihab/VertexTV-Desktop/releases/tag/v0.5.0")
        );
    }

    #[test]
    fn release_parsing_reports_up_to_date() {
        let info = update_info_from_release("0.5.0", &fake_release_json()).expect("parse");
        assert_eq!(info.latest.as_deref(), Some("0.5.0"));
        assert!(!info.available);
        // A newer local build than the latest release is not an update.
        let info = update_info_from_release("0.6.0", &fake_release_json()).expect("parse");
        assert!(!info.available);
    }

    #[test]
    fn release_with_bad_or_missing_tag_is_rejected() {
        let mut json = fake_release_json();
        json["tag_name"] = serde_json::json!("not-a-version");
        assert_eq!(update_info_from_release("0.4.2", &json), None);
        let json = serde_json::json!({ "html_url": "https://github.com/x" });
        assert_eq!(update_info_from_release("0.4.2", &json), None);
    }

    #[test]
    fn release_without_github_url_falls_back_to_releases_page() {
        let mut json = fake_release_json();
        json["html_url"] = serde_json::json!("https://example.invalid/release");
        let info = update_info_from_release("0.4.2", &json).expect("parse");
        assert_eq!(info.url.as_deref(), Some(RELEASES_PAGE_URL));

        let mut json = fake_release_json();
        json.as_object_mut().unwrap().remove("html_url");
        let info = update_info_from_release("0.4.2", &json).expect("parse");
        assert_eq!(info.url.as_deref(), Some(RELEASES_PAGE_URL));
    }
}
