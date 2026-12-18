//! Update discovery against GitHub Releases.
//!
//! Reads the releases Atom feed, not api.github.com. The API allows 60
//! unauthenticated requests an hour per IP, and that budget is per *address*,
//! not per user — one office or VPN exit burns it between everyone's app
//! launches, and the check then fails for all of them at once. The feed comes
//! from the web host, which has no such cap.
//!
//! The trade is that the feed describes releases, not their assets: no per-asset
//! download URL, size, or prerelease flag. The flag is recovered from the tag,
//! which this project always spells as semver. The asset list is not missed —
//! installing goes through the updater plugin's own `latest.json`, served from
//! the release CDN and likewise uncapped.
//!
//! This is deliberately *discovery only*: it reports that a new version exists.

use std::cmp::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

const REPO: &str = "code4mk/figylo";
const CACHE_TTL: Duration = Duration::from_secs(60 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Prerelease,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateStatus {
    UpToDate,
    UpdateAvailable,
    /// The installed version is *newer* than anything released. This is the normal
    /// state for a local dev build, and is not an error.
    DevBuild,
}

/// Whether this particular install can be replaced in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallMethod {
    /// Tauri's updater can swap the running bundle: a macOS `.app`, or a Linux
    /// AppImage (the only Linux format the plugin supports).
    SelfUpdating,
    /// Something else owns this install — a distro package manager, or a binary
    /// unpacked by hand. Writing to it would be wrong even where it's possible,
    /// so the UI offers a download and stops there.
    Managed,
}

/// How the running build was installed.
///
/// macOS only ever ships a `.app` bundle, so it is always self-updating. Linux
/// is split: an AppImage sets `APPIMAGE` to its own path and can be replaced,
/// while a `.deb`/`.rpm` install lives in `/usr/bin` under the package
/// database's ownership and must be left to `apt`/`dnf`.
fn install_method() -> InstallMethod {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("APPIMAGE").is_some() {
            InstallMethod::SelfUpdating
        } else {
            InstallMethod::Managed
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        InstallMethod::SelfUpdating
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub status: UpdateStatus,
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub is_prerelease: bool,
    pub release_url: String,
    pub published_at: Option<String>,
    /// Whether the UI may offer a one-click install, or only a link to the
    /// release page.
    pub install_method: InstallMethod,
    /// Epoch millis, so the UI can render "last checked" without a second call.
    pub checked_at: u64,
}

/// One cached check per channel, so toggling channels in Settings doesn't serve
/// a stale answer from the other one.
#[derive(Default)]
pub struct UpdaterState {
    stable: Mutex<Option<CacheEntry>>,
    prerelease: Mutex<Option<CacheEntry>>,
}

struct CacheEntry {
    fetched_at: Instant,
    info: UpdateInfo,
}

impl UpdaterState {
    fn slot(&self, channel: Channel) -> &Mutex<Option<CacheEntry>> {
        match channel {
            Channel::Stable => &self.stable,
            Channel::Prerelease => &self.prerelease,
        }
    }

    fn cached(&self, channel: Channel) -> Option<UpdateInfo> {
        let guard = self.slot(channel).lock().ok()?;
        let entry = guard.as_ref()?;
        (entry.fetched_at.elapsed() < CACHE_TTL).then(|| entry.info.clone())
    }

    fn store(&self, channel: Channel, info: UpdateInfo) {
        if let Ok(mut guard) = self.slot(channel).lock() {
            *guard = Some(CacheEntry {
                fetched_at: Instant::now(),
                info,
            });
        }
    }
}

/// The releases Atom feed: the most recent releases, newest first. Drafts are
/// never listed, so everything here is public.
#[derive(Deserialize)]
struct Feed {
    #[serde(default, rename = "entry")]
    entries: Vec<FeedEntry>,
}

#[derive(Deserialize)]
struct FeedEntry {
    link: FeedLink,
    updated: Option<String>,
}

#[derive(Deserialize)]
struct FeedLink {
    #[serde(rename = "@href")]
    href: String,
}

/// One release, as much of it as the feed describes.
struct Release {
    url: String,
    published_at: Option<String>,
}

/// The tag out of a release URL, which is the only place the feed spells it
/// unambiguously — `<title>` carries the release *name*, which is free text.
fn tag_from_url(url: &str) -> Option<&str> {
    url.rsplit_once("/releases/tag/")
        .map(|(_, tag)| tag)
        .filter(|tag| !tag.is_empty() && !tag.contains('/'))
}

/// The newest release the channel accepts, with its version.
///
/// The feed has no prerelease flag, so the tag decides: releases are tagged
/// `vMAJOR.MINOR.PATCH` with an optional prerelease suffix, and a suffix is
/// exactly what makes GitHub mark the release as a prerelease. An entry whose
/// tag isn't semver is skipped rather than failing the check — it can only be a
/// tag that predates the convention, and the next entry down is still a valid
/// answer.
fn select_release(feed: Feed, channel: Channel) -> Option<(Release, Version)> {
    feed.entries.into_iter().find_map(|entry| {
        let tag = tag_from_url(&entry.link.href)?;
        let version = Version::parse(tag.trim_start_matches('v')).ok()?;

        if matches!(channel, Channel::Stable) && !version.pre.is_empty() {
            return None;
        }

        Some((
            Release {
                url: entry.link.href.clone(),
                published_at: entry.updated,
            },
            version,
        ))
    })
}

fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

async fn fetch_release(
    current_version: &str,
    channel: Channel,
) -> Result<(Release, Version), String> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(format!("Figylo/{current_version}"))
        .build()
        .map_err(|e| format!("Could not create HTTP client: {e}"))?;

    // One feed answers both channels: it lists prereleases alongside stable
    // ones, newest first, and the channel decides which entries to pass over.
    let response = client
        .get(format!("https://github.com/{REPO}/releases.atom"))
        .header("Accept", "application/atom+xml")
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "Timed out reaching GitHub. Check your connection and try again.".to_string()
            } else if e.is_connect() {
                "Could not reach GitHub. Check your connection and try again.".to_string()
            } else {
                format!("Network error: {e}")
            }
        })?;

    let status = response.status();
    if status.as_u16() == 404 {
        return Err("No published releases were found for Figylo.".to_string());
    }
    if !status.is_success() {
        return Err(format!("GitHub returned an unexpected response ({status})."));
    }

    let body = response
        .text()
        .await
        .map_err(|e| format!("Could not read GitHub's response: {e}"))?;

    let feed: Feed = quick_xml::de::from_str(&body)
        .map_err(|e| format!("Could not read GitHub's release feed: {e}"))?;

    select_release(feed, channel)
        .ok_or_else(|| "No published releases were found for Figylo.".to_string())
}

fn build_info(current_raw: &str, release: Release, latest: Version) -> Result<UpdateInfo, String> {
    let current = Version::parse(current_raw).map_err(|_| {
        format!("Could not read the installed version number ('{current_raw}').")
    })?;

    let status = match latest.cmp(&current) {
        Ordering::Greater => UpdateStatus::UpdateAvailable,
        Ordering::Equal => UpdateStatus::UpToDate,
        Ordering::Less => UpdateStatus::DevBuild,
    };

    Ok(UpdateInfo {
        status,
        current_version: current.to_string(),
        latest_version: latest.to_string(),
        update_available: matches!(status, UpdateStatus::UpdateAvailable),
        is_prerelease: !latest.pre.is_empty(),
        release_url: release.url,
        published_at: release.published_at,
        install_method: install_method(),
        checked_at: epoch_millis(),
    })
}

#[tauri::command]
pub fn get_current_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Relaunch into the version that was just installed. Diverges — it never
/// returns to the caller.
#[tauri::command]
pub fn restart_app(app: AppHandle) {
    app.restart();
}

/// Names of commands currently running in any terminal pane.
///
/// Installing an update relaunches the app, which kills every pane. Ending
/// someone's in-flight `terraform apply` to install a point release is not a
/// decision to make on their behalf, so the UI asks first when this is
/// non-empty.
#[tauri::command]
pub fn running_foreground_commands(state: State<'_, crate::state::app_state::AppState>) -> Vec<String> {
    let Ok(manager) = state.terminal_manager.lock() else {
        return Vec::new();
    };
    let Some(mgr) = manager.as_ref() else {
        return Vec::new();
    };

    let pids = mgr.foreground_pids();
    if pids.is_empty() {
        return Vec::new();
    }

    let mut system = sysinfo::System::new();
    let to_refresh: Vec<sysinfo::Pid> = pids.iter().map(|p| sysinfo::Pid::from_u32(*p)).collect();
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&to_refresh), true);

    let mut names: Vec<String> = to_refresh
        .iter()
        .filter_map(|pid| system.process(*pid))
        .map(|proc| proc.name().to_string_lossy().to_string())
        .collect();

    names.sort();
    names.dedup();
    names
}

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    state: State<'_, UpdaterState>,
    channel: Option<Channel>,
    force: Option<bool>,
) -> Result<UpdateInfo, String> {
    let channel = channel.unwrap_or_default();

    // A manual "Check Now" should never be answered from cache — but the
    // automatic startup check should, so a run of quick relaunches doesn't mean
    // a request each time.
    if !force.unwrap_or(false) {
        if let Some(hit) = state.cached(channel) {
            return Ok(hit);
        }
    }

    let current = app.package_info().version.to_string();
    let (release, latest) = fetch_release(&current, channel).await?;
    let info = build_info(&current, release, latest)?;
    state.store(channel, info.clone());
    Ok(info)
}


#[cfg(test)]
mod tests {
    use super::*;

    /// A feed in the shape GitHub actually serves: namespaced extras, an author
    /// block, and a `<title>` that is the release *name* rather than the tag.
    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/" xml:lang="en-US">
  <id>tag:github.com,2008:https://github.com/code4mk/figylo/releases</id>
  <link type="text/html" rel="alternate" href="https://github.com/code4mk/figylo/releases"/>
  <link type="application/atom+xml" rel="self" href="https://github.com/code4mk/figylo/releases.atom"/>
  <title>Release notes from figylo</title>
  <updated>2026-12-17T19:37:42Z</updated>
  <entry>
    <id>tag:github.com,2008:Repository/1328332477/v0.0.37-beta.1</id>
    <updated>2026-12-18T09:14:03Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/code4mk/figylo/releases/tag/v0.0.37-beta.1"/>
    <title>Figylo v0.0.37 (beta)</title>
    <content type="html">&lt;h2&gt;Figylo v0.0.37-beta.1&lt;/h2&gt;</content>
    <author><name>code4mk</name></author>
    <media:thumbnail height="30" width="30" url="https://avatars.githubusercontent.com/u/1?s=60&amp;v=4"/>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/1328332477/v0.0.36</id>
    <updated>2026-12-17T19:56:14Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/code4mk/figylo/releases/tag/v0.0.36"/>
    <title>Figylo v0.0.36</title>
    <content type="html">&lt;h2&gt;Figylo v0.0.36&lt;/h2&gt;</content>
    <author><name>code4mk</name></author>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/1328332477/nightly</id>
    <updated>2026-12-16T10:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/code4mk/figylo/releases/tag/nightly"/>
    <title>Nightly</title>
    <content type="html">&lt;p&gt;Rolling build&lt;/p&gt;</content>
  </entry>
</feed>
"#;

    fn feed() -> Feed {
        quick_xml::de::from_str(FEED).expect("the feed should parse")
    }

    fn picked(channel: Channel) -> (Release, Version) {
        select_release(feed(), channel).expect("an entry should match")
    }

    #[test]
    fn parses_a_real_release_feed() {
        assert_eq!(feed().entries.len(), 3);
    }

    #[test]
    fn the_stable_channel_passes_over_a_prerelease() {
        let (release, version) = picked(Channel::Stable);
        assert_eq!(version.to_string(), "0.0.36");
        assert_eq!(
            release.url,
            "https://github.com/code4mk/figylo/releases/tag/v0.0.36"
        );
        assert_eq!(release.published_at.as_deref(), Some("2026-12-17T19:56:14Z"));
    }

    #[test]
    fn the_prerelease_channel_takes_the_newest_entry() {
        let (_, version) = picked(Channel::Prerelease);
        assert_eq!(version.to_string(), "0.0.37-beta.1");
    }

    /// The feed carries no prerelease flag. A suffixed tag is what makes GitHub
    /// mark a release as one, so the tag is the only thing that may decide it.
    #[test]
    fn the_tag_suffix_is_what_marks_a_prerelease() {
        let (release, version) = picked(Channel::Prerelease);
        let info = build_info("0.0.36", release, version).unwrap();
        assert!(info.is_prerelease);
        assert!(info.update_available);

        let (release, version) = picked(Channel::Stable);
        assert!(!build_info("0.0.35", release, version).unwrap().is_prerelease);
    }

    /// A tag that isn't semver can't be compared against the installed version,
    /// so it's passed over — the entry below it is still a usable answer.
    #[test]
    fn an_unversioned_tag_is_skipped_rather_than_fatal() {
        let only_nightly = Feed {
            entries: vec![FeedEntry {
                link: FeedLink {
                    href: "https://github.com/code4mk/figylo/releases/tag/nightly".to_string(),
                },
                updated: None,
            }],
        };
        assert!(select_release(only_nightly, Channel::Stable).is_none());
        assert!(select_release(feed(), Channel::Stable).is_some());
    }

    #[test]
    fn a_url_that_is_not_a_tag_page_yields_no_tag() {
        assert_eq!(
            tag_from_url("https://github.com/code4mk/figylo/releases/tag/v0.0.36"),
            Some("v0.0.36")
        );
        assert_eq!(tag_from_url("https://github.com/code4mk/figylo/releases"), None);
        assert_eq!(
            tag_from_url("https://github.com/code4mk/figylo/releases/tag/"),
            None
        );
    }

    #[test]
    fn an_empty_feed_is_not_an_answer() {
        let empty = Feed { entries: vec![] };
        assert!(select_release(empty, Channel::Stable).is_none());
    }

    fn version(raw: &str) -> Version {
        Version::parse(raw).unwrap()
    }

    fn release(tag: &str) -> Release {
        Release {
            url: format!("https://github.com/code4mk/figylo/releases/tag/{tag}"),
            published_at: None,
        }
    }

    #[test]
    fn newer_release_is_an_update() {
        let info = build_info("0.0.6", release("v0.0.7"), version("0.0.7")).unwrap();
        assert!(info.update_available);
        assert!(matches!(info.status, UpdateStatus::UpdateAvailable));
        assert_eq!(info.latest_version, "0.0.7");
    }

    #[test]
    fn equal_release_is_up_to_date() {
        let info = build_info("0.0.6", release("v0.0.6"), version("0.0.6")).unwrap();
        assert!(!info.update_available);
        assert!(matches!(info.status, UpdateStatus::UpToDate));
    }

    #[test]
    fn local_version_ahead_is_a_dev_build_not_an_error() {
        let info = build_info("0.1.0", release("v0.0.6"), version("0.0.6")).unwrap();
        assert!(!info.update_available);
        assert!(matches!(info.status, UpdateStatus::DevBuild));
    }

    #[test]
    fn an_unreadable_installed_version_surfaces_as_an_error() {
        assert!(build_info("not-a-version", release("v0.0.7"), version("0.0.7")).is_err());
    }

    #[test]
    fn a_package_managed_install_never_claims_to_self_update() {
        // On macOS every install is a .app bundle the updater can replace. On
        // Linux only an AppImage can be, and `APPIMAGE` is how one identifies
        // itself — the test asserts the invariant the UI depends on rather than
        // mutating process-global env.
        let method = install_method();
        if cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none() {
            assert_eq!(method, InstallMethod::Managed);
        } else {
            assert_eq!(method, InstallMethod::SelfUpdating);
        }
    }
}
