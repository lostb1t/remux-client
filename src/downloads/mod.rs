//! Films and episodes downloaded to the device, to watch without the server (issue #6): the file
//! as it is (the version the player would play), its text subtitles as WebVTT files, a picture,
//! and the item as the server described it, so that it shows and plays with no connection.
//!
//! On Android the file comes through Android's DownloadManager (`Downloads.java`, the native
//! component `remux.downloads`), which goes on while the app is closed and waits for Wi-Fi; the
//! rest the app fetches itself. A desktop (Mac, Windows, Linux) has no such service: there the app
//! fetches the file too (`desktop`), for as long as it is open, and takes up what was not whole
//! when it starts again ([`resume`]). What is downloaded is kept in NSH's storage (`remux_downloads`).
//! A download plays from the device also while online. Where it was left, when the server could
//! not be told (offline), is kept and told once it can be ([`sync`]).
//!
//! Not on the web, which has the server's own Download instead (the item menu), nor on iOS (yet).

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod desktop;

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use anyhow::{anyhow, Result};
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::media::{ImageType, Media, MediaType};
use crate::player::engine::StreamKind;
use crate::player::stream::ResolvedStream;
use crate::sdks::{self, PlayMethod};
use crate::server::JellyfinServer;
use crate::session::store;

const KEY: &str = "remux_downloads";

/// How far a download is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum State {
    /// Asked for; the DownloadManager has not started it yet.
    Queued,
    /// Waiting: for Wi-Fi, for a connection (why).
    Waiting(String),
    Running,
    Done,
    Failed(String),
}

/// One downloaded film or episode.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Download {
    /// The item's.
    pub id: Uuid,
    /// The account it was downloaded with: where it was left is told to that one.
    pub user_id: Uuid,
    /// The item as the server described it (`BaseItemDto`), which [`Download::media`] reads.
    pub item: serde_json::Value,
    /// What the player plays: the file and the subtitles on the device.
    pub stream: ResolvedStream,
    /// The folder of its files.
    pub folder: String,
    /// The picture of it on the device (a poster, an episode's still), if one came.
    pub picture: Option<String>,
    /// The DownloadManager's id of the file; -1 until it has one.
    pub job: i64,
    pub state: State,
    pub bytes: u64,
    pub total: u64,
    pub added_ms: f64,
    /// Where it was left (ms) while the server could not be told.
    pub unsent: Option<f64>,
    /// How many of its subtitles the server did not give: said in the list, as they are missed
    /// only once there is no connection to get them with.
    #[serde(default)]
    pub missing_subtitles: u32,
}

static IN_FLIGHT: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Default::default);

impl Download {
    /// The item, as the app has it.
    pub fn media(&self) -> Option<Media> {
        let item: sdks::BaseItemDto = serde_json::from_value(self.item.clone()).ok()?;
        Media::try_from(item).ok()
    }

    /// The video file.
    fn file(&self) -> String {
        format!("{}/video", self.folder)
    }

    /// How far it is, in words: "1.2 GB", "42% of 1.2 GB", "Waiting for Wi-Fi".
    pub fn status(&self) -> String {
        match &self.state {
            State::Queued => "Waiting to start".into(),
            State::Waiting(why) => why.clone(),
            State::Running if self.total > 0 => {
                format!("{}% of {}", self.bytes * 100 / self.total, size(self.total))
            }
            State::Running => format!("{} so far", size(self.bytes)),
            State::Done => size(self.total.max(self.bytes)),
            State::Failed(why) => format!("Failed: {why}"),
        }
    }

    /// What the list says under its name: how far it is, and the subtitles it lacks.
    pub fn detail(&self) -> String {
        match self.missing_subtitles {
            0 => self.status(),
            1 => format!("{} · 1 subtitle missing", self.status()),
            n => format!("{} · {n} subtitles missing", self.status()),
        }
    }

    /// 0 to 1 while it is coming.
    pub fn fraction(&self) -> Option<f32> {
        matches!(self.state, State::Running | State::Waiting(_)).then(|| if self.total > 0 { self.bytes as f32 / self.total as f32 } else { 0.0 })
    }
}

/// "1.2 GB", "340 MB".
pub fn size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1.0 { format!("{gb:.1} GB") } else { format!("{:.0} MB", bytes as f64 / 1e6) }
}

#[derive(Clone, Default, PartialEq)]
struct List(Vec<Download>);

thread_local! {
    static LOADED: Cell<bool> = const { Cell::new(false) };
}

static SYNCING: AtomicBool = AtomicBool::new(false);

struct SyncGuard;

impl Drop for SyncGuard {
    fn drop(&mut self) {
        SYNCING.store(false, Ordering::Release);
    }
}

/// The folder downloads go to: the one Android names (`Downloads.dir`), a folder in the app's own
/// data on a desktop; unset elsewhere.
static DIR: OnceLock<String> = OnceLock::new();

/// Set as the host starts.
#[cfg_attr(any(target_os = "ios", target_arch = "wasm32"), allow(dead_code))]
pub fn set_dir(dir: String) {
    if !dir.is_empty() {
        let _ = DIR.set(dir);
    }
}

/// Whether this device downloads: Android's (a phone, a tablet, a TV) and a desktop.
pub fn available() -> bool {
    cfg!(any(target_os = "android", target_os = "macos", target_os = "linux", target_os = "windows"))
}

/// The list, read from storage the first time.
fn list() -> Signal<List> {
    let list = global::<List>();
    if !LOADED.with(|loaded| loaded.replace(true)) {
        #[cfg_attr(not(any(target_os = "macos", target_os = "linux", target_os = "windows")), allow(unused_mut))]
        let mut kept: Vec<Download> = store::get(KEY).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        kept.iter_mut().for_each(left_by_last_run);
        list.set(List(kept));
    }
    list
}

/// A desktop's download as the app starts again: its job ended with the app, and one that was not
/// whole waits for [`resume`].
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn left_by_last_run(download: &mut Download) {
    download.job = -1;
    if !matches!(download.state, State::Done | State::Failed(_)) {
        download.state = State::Waiting("Waiting for the server".into());
        download.bytes = desktop::came(std::path::Path::new(&download.file()));
    }
}

/// Takes up the downloads of `server`'s user that were not whole when the app was closed. Those
/// of another account wait until that one is used: its address and token are needed.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub fn resume(server: &JellyfinServer) {
    let open: Vec<Download> =
        list().with_untracked(|list| list.0.iter().filter(|download| download.job < 0 && matches!(download.state, State::Waiting(_))).cloned().collect());
    for download in open {
        if download.user_id == server.user_id() {
            // Someone may have cleaned it up: then the film comes from its start.
            let _ = std::fs::create_dir_all(&download.folder);
            let url = server.direct_stream_url(download.id, download.stream.source_id).to_string();
            command("enqueue", serde_json::json!({ "item": download.id.to_string(), "url": url, "path": download.file() }));
        } else {
            change(|downloads| {
                if let Some(other) = downloads.iter_mut().find(|other| other.id == download.id) {
                    other.state = State::Waiting("Waiting for the account it was downloaded with".into());
                }
            });
        }
    }
}

/// The address of a file of a download.
fn file_url(path: &str) -> String {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    return desktop::file_url(path);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    return format!("file://{path}");
}

fn save(downloads: &[Download]) {
    match serde_json::to_string(downloads) {
        Ok(text) => store::set(KEY, &text),
        Err(error) => log::error!("could not keep the downloads: {error}"),
    }
}

/// Changes the list, and keeps it.
fn change(f: impl FnOnce(&mut Vec<Download>)) {
    let list = list();
    let mut downloads = list.with_untracked(|list| list.0.clone());
    f(&mut downloads);
    save(&downloads);
    list.set(List(downloads));
}

/// Every download, the newest first (tracked).
pub fn all() -> Vec<Download> {
    let mut downloads = list().with(|list| list.0.clone());
    downloads.sort_by(|a, b| b.added_ms.total_cmp(&a.added_ms));
    downloads
}

/// Whether anything is downloaded (or coming), untracked: for the offline start.
pub fn any() -> bool {
    list().with_untracked(|list| !list.0.is_empty())
}

/// The download of `id`, if there is one (tracked).
pub fn of(id: Uuid) -> Option<Download> {
    list().with(|list| list.0.iter().find(|download| download.id == id).cloned())
}

/// What to play for `id` when it is downloaded and its file is there: the item and the stream
/// from the device.
pub fn playable(id: Uuid) -> Option<(Media, ResolvedStream)> {
    let download = list().with_untracked(|list| list.0.iter().find(|download| download.id == id && download.state == State::Done).cloned())?;
    if !std::path::Path::new(&download.file()).exists() {
        log::warn!("download {id}: its file is gone");
        return None;
    }
    Some((download.media()?, download.stream))
}

/// The element the Android commands go to (the shell's `remux.downloads`).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[derive(Clone, Copy, Default)]
struct Host(Option<ElementRef>);

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn attach(host: ElementRef) {
    global::<Host>().set(Host(Some(host)));
}

/// Asks who fetches the files: `enqueue`, `remove`. Android's answers later (`enqueued`).
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn command(name: &str, args: serde_json::Value) {
    let text = |key: &str| args.get(key).and_then(serde_json::Value::as_str).unwrap_or_default();
    match name {
        "enqueue" => {
            let job = desktop::enqueue(text("url"), std::path::Path::new(text("path")));
            if let Ok(item) = text("item").parse() {
                on_enqueued(item, job);
            }
        }
        "remove" => desktop::remove(args.get("job").and_then(serde_json::Value::as_i64).unwrap_or(-1)),
        _ => {}
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn command(name: &str, args: serde_json::Value) {
    match global::<Host>().get_untracked() {
        Host(Some(host)) => host.command(name, args),
        Host(None) => log::warn!("downloads: no host for {name}"),
    }
}

/// The element of the Android component, which the commands go to and how far the downloads
/// are comes from: once in the shell (and in the offline screen).
pub fn host() -> AnyElement {
    #[cfg(target_os = "android")]
    {
        if !available() {
            return view().into_element();
        }
        let host = element_ref();
        attach(host);
        native(android::NAME)
            .element_ref(&host)
            .absolute()
            .size(px(1.0))
            .on_native_event(|event: &NativeEvent| match &*event.name {
                "state" => on_state(&event.data),
                "enqueued" => {
                    let item = event.data.get("item").and_then(serde_json::Value::as_str).and_then(|id| id.parse().ok());
                    let job = event.data.get("job").and_then(serde_json::Value::as_i64).unwrap_or(-1);
                    if let Some(item) = item {
                        on_enqueued(item, job);
                    }
                }
                _ => {}
            })
            .into_element()
    }
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    {
        if let Some(dir) = data_dir() {
            set_dir(dir.join("downloads").to_string_lossy().into_owned());
        }
        let seen = Cell::new(0);
        set_interval(std::time::Duration::from_secs(1), move || {
            let version = desktop::version();
            if seen.replace(version) != version {
                on_state(&desktop::snapshot());
            }
        });
        view().into_element()
    }
    #[cfg(not(any(target_os = "android", target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        view().into_element()
    }
}

#[cfg(test)]
pub(crate) static SYNC_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) fn set_for_test(downloads: Vec<Download>) {
    list().set(List(downloads));
}


/// Guard keeping an item marked as in-flight while `start()` is running.
struct InFlightGuard(Uuid);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        IN_FLIGHT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.0);
    }
}

fn try_begin_download(id: Uuid) -> Option<InFlightGuard> {
    let mut in_flight = IN_FLIGHT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if in_flight.insert(id) { Some(InFlightGuard(id)) } else { None }
}

/// How long to wait before a subtitle is asked for again: the server may have to get it out of the
/// film first.
const SUBTITLE_WAITS: [std::time::Duration; 3] = [std::time::Duration::from_secs(1), std::time::Duration::from_secs(2), std::time::Duration::from_secs(4)];

/// Does `attempt` until it works, once more after each of `waits`; the last error when none did.
async fn tried<T, F: Future<Output = Result<T, String>>>(waits: &[std::time::Duration], mut attempt: impl FnMut() -> F) -> Result<T, String> {
    for wait in waits {
        match attempt().await {
            Ok(done) => return Ok(done),
            Err(error) => log::info!("download: {error}; again in {wait:?}"),
        }
        if !wait.is_zero() {
            timer(*wait).await;
        }
    }
    attempt().await
}

/// Downloads `version` of `media` (a film or an episode; else the server's first version): its
/// file, subtitles and picture. Errs when it
/// can't be started (the server, the storage); how the file comes shows on [`of`].
pub async fn start(server: Arc<JellyfinServer>, media: Media, version: Option<Uuid>) -> Result<()> {
    if untracked(|| of(media.id)).is_some_and(|download| !matches!(download.state, State::Failed(_))) {
        return Ok(());
    }
    let Some(_in_flight) = try_begin_download(media.id) else {
        return Ok(());
    };
    let dir = DIR.get().ok_or_else(|| anyhow!("this device has no storage for downloads"))?;
    let item = server.item_dto(media.id).await?.ok_or_else(|| anyhow!("the server does not know it"))?;
    let full = Media::try_from(item.clone())?;
    // The version chosen, else the server's first.
    let source = version
        .and_then(|version| full.media_sources.iter().find(|source| source.id == version))
        .or_else(|| full.media_sources.first())
        .cloned()
        .ok_or_else(|| anyhow!("it has no file"))?;
    // How it plays here: its tracks, the subtitles the server makes as WebVTT, the segments.
    let capabilities = crate::capabilities::Capabilities::detect();
    let resolved = crate::player::stream::resolve(&server, &full, Some(&source), &capabilities, None, None, false).await?;

    let folder = format!("{dir}/{}", media.id.simple());
    // What a failed one left: drop any old DownloadManager job before deleting its folder.
    if let Some(old_job) = untracked(|| of(media.id))
        .filter(|download| matches!(download.state, State::Failed(_)) && download.job >= 0)
        .map(|download| download.job)
    {
        command("remove", serde_json::json!({ "job": old_job }));
    }
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder)?;

    // The subtitles the server makes, as files; one that does not come is left out, and counted. A picture
    // one the server would draw into the video can't be had of the file.
    let mut subtitle_tracks = Vec::new();
    let mut missing_subtitles = 0;
    for mut track in resolved.subtitle_tracks.clone() {
        if track.burned {
            continue;
        }
        if !track.url.is_empty() {
            let path = format!("{folder}/subtitle-{}.vtt", track.index);
            let saved = tried(&SUBTITLE_WAITS, || async {
                let response = fetch(track.url.as_str()).await.map_err(|error| error.to_string())?;
                if !response.ok() {
                    return Err(format!("HTTP {}", response.status()));
                }
                std::fs::write(&path, &response.body).map_err(|error| error.to_string())
            })
            .await;
            if let Err(error) = saved {
                log::warn!("download {}: subtitle {}: {error}", media.id, track.index);
                missing_subtitles += 1;
                continue;
            }
            track.url = file_url(&path);
        }
        subtitle_tracks.push(track);
    }

    // A picture for the list: an episode's still, else the poster.
    let picture_url = if full.media_type == MediaType::Episode { server.still_url(&full, 480) } else { server.image_url_at(&full, ImageType::Poster, 300) };
    let mut picture = None;
    if let Some(url) = picture_url {
        let path = format!("{folder}/picture.jpg");
        if let Ok(response) = fetch(url.as_str()).await {
            if response.ok() && std::fs::write(&path, &response.body).is_ok() {
                picture = Some(file_url(&path));
            }
        }
    }

    let file = format!("{folder}/video");
    let dolby_vision = source.media_streams.iter().any(|stream| stream.type_ == crate::media::MediaStreamType::Video && stream.dv_profile.is_some());
    let audio = resolved.audio_tracks.first().map(|track| track.index);
    let stream = ResolvedStream {
        url: file_url(&file),
        kind: StreamKind::Direct,
        method: PlayMethod::DirectPlay,
        play_session_id: None,
        subtitle: resolved.subtitle.filter(|index| subtitle_tracks.iter().any(|track| track.index == *index)),
        subtitle_tracks,
        // The file starts with its own default track.
        audio: if resolved.method == PlayMethod::DirectPlay { resolved.audio } else { audio },
        dolby_vision,
        source_id: source.id,
        ..resolved
    };
    let download = Download {
        id: media.id,
        user_id: server.user_id(),
        item: serde_json::to_value(&item)?,
        stream,
        folder,
        picture,
        job: -1,
        state: State::Queued,
        bytes: 0,
        total: 0,
        added_ms: nsh_core::time::unix_ms() as f64,
        unsent: None,
        missing_subtitles,
    };
    change(|downloads| {
        downloads.retain(|other| other.id != media.id);
        downloads.push(download);
    });
    let description = match (&full.series_name, full.season_number, full.index_number) {
        (Some(show), Some(season), Some(episode)) => format!("{show} · S{season}E{episode}"),
        _ => "Remux".into(),
    };
    command(
        "enqueue",
        serde_json::json!({
            "item": media.id.to_string(),
            "url": server.direct_stream_url(media.id, source.id).to_string(),
            "path": file,
            "title": full.title,
            "description": description,
            "wifiOnly": !crate::settings::settings().downloads_on_mobile_data,
        }),
    );
    Ok(())
}

/// Downloads every episode of `season` that is not downloaded yet: how many it started. Errs when
/// there were some and none could be started.
pub async fn start_season(server: Arc<JellyfinServer>, season: Uuid) -> Result<usize> {
    let query = crate::server::MediaQuery::builder().parent(season).types(vec![MediaType::Episode]).limit(500).build();
    let episodes = server.media(&query).await?;
    start_season_episodes(episodes, |episode| {
        let server = server.clone();
        async move { start(server, episode, None).await }
    })
    .await
}

async fn start_season_episodes<F, Fut>(episodes: Vec<Media>, mut starter: F) -> Result<usize>
where
    F: FnMut(Media) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let mut started = 0;
    let mut failure = None;
    for episode in episodes {
        if untracked(|| of(episode.id)).is_none_or(|download| matches!(download.state, State::Failed(_))) {
            let id = episode.id;
            match starter(episode).await {
                Ok(()) => started += 1,
                Err(error) => {
                    log::warn!("download season: episode {id} failed: {error}");
                    failure = Some(error);
                }
            }
        }
    }
    match failure {
        Some(error) if started == 0 => Err(error),
        _ => Ok(started),
    }
}

/// The file of `item` was taken as `job` (-1: Android's DownloadManager refused).
#[cfg_attr(any(target_os = "ios", target_arch = "wasm32"), allow(dead_code))]
pub fn on_enqueued(item: Uuid, job: i64) {
    change(|downloads| {
        if let Some(download) = downloads.iter_mut().find(|download| download.id == item) {
            download.job = job;
            if job < 0 {
                download.state = State::Failed("Android did not take the download".into());
            }
        }
    });
}

/// How far the downloads are (`Downloads.snapshot`, `desktop::snapshot`).
#[cfg_attr(any(target_os = "ios", target_arch = "wasm32"), allow(dead_code))]
pub fn on_state(data: &serde_json::Value) {
    let Some(jobs) = data.as_array() else { return };
    let list = list();
    let downloads = list.with_untracked(|list| list.0.clone());
    let mut changed = false;
    let mut state_changed = false;
    let mut next = downloads.clone();
    for download in next.iter_mut().filter(|download| download.job >= 0) {
        let job = jobs.iter().find(|job| job.get("id").and_then(serde_json::Value::as_i64) == Some(download.job));
        let (state, bytes, total) = match job {
            Some(job) => {
                let text = |key: &str| job.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
                let number = |key: &str| job.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0).max(0) as u64;
                let state = match text("state").as_str() {
                    "queued" => State::Queued,
                    "waiting" => State::Waiting(text("reason")),
                    "running" => State::Running,
                    "done" => State::Done,
                    _ => State::Failed(text("reason")),
                };
                (state, number("bytes"), number("total"))
            }
            // Gone from Android's list (cancelled from its notification) before it finished.
            None if download.state != State::Done => (State::Failed("It was stopped".into()), download.bytes, download.total),
            None => continue,
        };
        if state != download.state {
            state_changed = true;
        }
        if state != download.state || bytes != download.bytes || total != download.total {
            changed = true;
            download.state = state;
            download.bytes = bytes;
            download.total = total;
        }
    }
    if changed {
        // Kept when a state changes, not for every byte.
        if state_changed {
            save(&next);
        }
        list.set(List(next));
    }
}

/// Takes the download of `id` away: the file stops coming, and its files go.
pub fn remove(id: Uuid) {
    let Some(download) = untracked(|| of(id)) else { return };
    if download.job >= 0 {
        command("remove", serde_json::json!({ "job": download.job }));
    }
    if let Err(error) = std::fs::remove_dir_all(&download.folder) {
        log::warn!("download {id}: could not delete its files: {error}");
    }
    change(|downloads| downloads.retain(|other| other.id != id));
}

/// Whether any download has offline progress waiting to be told to the server.
pub fn has_unsent() -> bool {
    list().with_untracked(|list| list.0.iter().any(|download| download.unsent.is_some()))
}

/// Records final stop progress unconditionally, ignoring the sub-second throttle.
pub fn unsent_final(id: Uuid, position_ms: f64) {
    record_unsent(id, position_ms, true);
}

/// The server could not be told where `id` was left (offline): kept, for [`sync`]. Nothing for
/// what is not downloaded.
pub fn unsent(id: Uuid, position_ms: f64) {
    record_unsent(id, position_ms, false);
}

fn record_unsent(id: Uuid, position_ms: f64, force: bool) {
    let should_save = list().with_untracked(|list| {
        list.0.iter().find(|download| download.id == id).is_some_and(|download| {
            force || !download.unsent.is_some_and(|prev| (prev - position_ms).abs() < 1000.0)
        })
    });
    if should_save {
        change(|downloads| {
            if let Some(download) = downloads.iter_mut().find(|download| download.id == id) {
                download.unsent = Some(position_ms);
            }
        });
    }
}

/// The server was told where `id` was left: nothing is kept for it any more.
pub fn sent(id: Uuid) {
    if list().with_untracked(|list| list.0.iter().any(|download| download.id == id && download.unsent.is_some())) {
        change(|downloads| {
            if let Some(download) = downloads.iter_mut().find(|download| download.id == id) {
                download.unsent = None;
            }
        });
    }
}

/// Clears `unsent` for `id` only if it still matches `position_ms`, so a newer offline position
/// recorded while [`sync`] was in flight is not erased.
fn sent_if(id: Uuid, position_ms: f64) {
    let matches = |download: &Download| {
        download.id == id && download.unsent.is_some_and(|at| at.to_bits() == position_ms.to_bits())
    };
    if list().with_untracked(|list| list.0.iter().any(matches)) {
        change(|downloads| {
            if let Some(download) = downloads.iter_mut().find(|download| matches(download)) {
                download.unsent = None;
            }
        });
    }
}

/// Tells `server` where the downloads of its user were left while it could not be told: as a
/// playback that started and stopped there, which sets the position and whether it is watched.
pub async fn sync(server: Arc<JellyfinServer>) {
    if SYNCING.swap(true, Ordering::AcqRel) {
        return;
    }
    let _sync_guard = SyncGuard;
    let unsent: Vec<(Uuid, Uuid, f64)> = list().with_untracked(|list| {
        list.0
            .iter()
            .filter(|download| download.user_id == server.user_id())
            .filter_map(|download| download.unsent.map(|at| (download.id, download.stream.source_id, at)))
            .collect()
    });
    for (id, source, at) in unsent {
        if crate::player::reporter::has_active_playback() {
            break;
        }
        let info = sdks::PlaybackInfo {
            item_id: id,
            media_source_id: Some(source.simple().to_string()),
            position_ticks: Some((at * 10_000.0) as i64),
            can_seek: true,
            play_method: Some(PlayMethod::DirectPlay),
            ..Default::default()
        };
        let api = server.api();
        let told = match api.execute(sdks::ReportPlaybackStart(info.clone())).await {
            Ok(_) => {
                if crate::player::reporter::has_active_playback() {
                    break;
                }
                api.execute(sdks::ReportPlaybackStopped(info)).await.is_ok()
            }
            Err(_) => false,
        };
        if told {
            log::info!("download {id}: told the server where it was left offline");
            sent_if(id, at);
            crate::user_data::changed([Some(id)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_reads_in_gigabytes_from_one_on() {
        assert_eq!(size(1_234_000_000), "1.2 GB");
        assert_eq!(size(340_000_000), "340 MB");
    }

    /// The app was closed with one half there, one whole and one failed.
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    #[test]
    fn what_was_not_whole_waits_after_a_restart() {
        let after = |state: State| {
            let mut download = dummy_download(Uuid::new_v4(), state);
            download.job = 3;
            left_by_last_run(&mut download);
            (download.job, download.state)
        };
        assert_eq!(after(State::Running), (-1, State::Waiting("Waiting for the server".into())));
        assert_eq!(after(State::Queued), (-1, State::Waiting("Waiting for the server".into())));
        // No job of this run is taken for theirs.
        assert_eq!(after(State::Done), (-1, State::Done));
        assert_eq!(after(State::Failed("x".into())), (-1, State::Failed("x".into())));
    }

    #[test]
    fn a_subtitle_is_asked_for_again_then_given_up() {
        let waits = [std::time::Duration::ZERO; 3];
        let times = |good: u32| {
            let asked = Cell::new(0);
            let outcome = futures::executor::block_on(tried(&waits, || {
                asked.set(asked.get() + 1);
                let now = asked.get();
                async move { if now == good { Ok(now) } else { Err("HTTP 500".to_owned()) } }
            }));
            (outcome.ok(), asked.get())
        };
        assert_eq!(times(1), (Some(1), 1));
        assert_eq!(times(3), (Some(3), 3));
        assert_eq!(times(9), (None, 4));
    }

    #[test]
    fn missing_subtitles_are_said() {
        let mut download = dummy_download(Uuid::new_v4(), State::Done);
        download.total = 865_000_000;
        assert_eq!(download.detail(), "865 MB");
        download.missing_subtitles = 1;
        assert_eq!(download.detail(), "865 MB · 1 subtitle missing");
        download.missing_subtitles = 2;
        assert_eq!(download.detail(), "865 MB · 2 subtitles missing");
    }

    /// Kept by a version from before subtitles were counted: nobody loses their list.
    #[test]
    fn a_download_kept_by_an_older_version_is_read() {
        let mut kept = serde_json::to_value(dummy_download(Uuid::new_v4(), State::Done)).unwrap();
        kept.as_object_mut().unwrap().remove("missing_subtitles").unwrap();
        assert_eq!(serde_json::from_value::<Download>(kept).unwrap().missing_subtitles, 0);
    }

    fn dummy_download(id: Uuid, state: State) -> Download {
        Download {
            id,
            user_id: Uuid::new_v4(),
            item: serde_json::json!({}),
            stream: ResolvedStream {
                item_id: id,
                source_id: Uuid::new_v4(),
                url: "file:///tmp/video".into(),
                kind: StreamKind::Direct,
                method: PlayMethod::DirectPlay,
                play_session_id: None,
                duration_ms: 0.0,
                audio: None,
                subtitle: None,
                audio_tracks: vec![],
                subtitle_tracks: vec![],
                segments: vec![],
                dolby_vision: false,
                container: None,
            },
            folder: "/tmp/nonexistent-dl-test".into(),
            picture: None,
            job: 5,
            state,
            bytes: 0,
            total: 0,
            added_ms: 1.0,
            unsent: None,
            missing_subtitles: 0,
        }
    }

    #[test]
    fn in_flight_guard_prevents_concurrent_double_tap() {
        let id = Uuid::new_v4();
        let first = try_begin_download(id);
        assert!(first.is_some(), "first acquisition should succeed");
        let second = try_begin_download(id);
        assert!(second.is_none(), "concurrent second acquisition should be rejected");
        drop(first);
        let third = try_begin_download(id);
        assert!(third.is_some(), "acquisition after drop should succeed");
    }

    #[test]
    fn start_season_continues_on_single_episode_error_and_retries_failed() {
        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::{IntoElement, component, text};
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, windowed_root};

        fn ep(id: Uuid, name: &str) -> Media {
            let dto: sdks::BaseItemDto = serde_json::from_value(serde_json::json!({
                "Id": id,
                "Name": name,
                "Type": "Episode",
                "ParentIndexNumber": 1,
                "IndexNumber": 1
            }))
            .unwrap();
            Media::try_from(dto).unwrap()
        }

        #[component]
        fn Dummy() -> impl IntoElement {
            let ep1 = Uuid::new_v4();
            let ep2 = Uuid::new_v4();
            let ep3 = Uuid::new_v4();
            super::list().set(List(vec![dummy_download(ep3, State::Failed("network".into()))]));
            let episodes = vec![ep(ep1, "Ep 1"), ep(ep2, "Ep 2"), ep(ep3, "Ep 3")];
            let result = futures::executor::block_on(start_season_episodes(episodes, move |episode| async move {
                if episode.id == ep1 {
                    Err(anyhow!("transient failure"))
                } else {
                    Ok(())
                }
            }));
            let none = futures::executor::block_on(start_season_episodes(vec![ep(ep1, "Ep 1")], |_| async { Err(anyhow!("offline")) }));
            text(if matches!(result, Ok(2)) && none.is_err() { "season-ok" } else { "season-fail" })
        }

        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(cfg).unwrap();
        assert!(app.wait_for("season-ok").is_ok());
    }

    #[test]
    fn unsent_throttles_sub_second_updates() {
        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::{IntoElement, component, text};
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, windowed_root};

        #[component]
        fn Dummy() -> impl IntoElement {
            let id = Uuid::new_v4();
            let mut dl = dummy_download(id, State::Done);
            dl.unsent = Some(10_000.0);
            super::list().set(List(vec![dl]));
            unsent(id, 10_500.0);
            let after_small = of(id).unwrap().unsent;
            unsent(id, 11_200.0);
            let after_large = of(id).unwrap().unsent;
            unsent_final(id, 11_450.0);
            let after_final = of(id).unwrap().unsent;
            let ok = after_small == Some(10_000.0) && after_large == Some(11_200.0) && after_final == Some(11_450.0);
            text(if ok { "throttled-ok" } else { "throttled-fail" })
        }

        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(cfg).unwrap();
        assert!(app.wait_for("throttled-ok").is_ok());
    }

    #[test]
    fn sync_preserves_newer_unsent_position_recorded_in_flight() {
        use std::sync::Mutex;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::{IntoElement, SharedString, component, signal, spawn, text};
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, StubReply, StubResponse, StubRoute, windowed_root};

        let _lock = SYNC_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let held_stop: Arc<Mutex<Option<StubReply>>> = Arc::new(Mutex::new(None));
        let held_for_handler = held_stop.clone();

        let (stop_seen_tx, stop_seen_rx) = std::sync::mpsc::channel::<()>();
        let stop_seen_tx = Mutex::new(Some(stop_seen_tx));

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            StubRoute::Handler(Arc::new(move |req, reply| {
                if req.url.ends_with("/sessions/playing/stopped") {
                    *held_for_handler.lock().unwrap() = Some(reply);
                    if let Some(tx) = stop_seen_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                } else {
                    let mut ok = StubResponse::default();
                    ok.status = 204;
                    reply.send(ok);
                }
            })),
        )]));

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let id = Uuid::new_v4();
            let mut dl = dummy_download(id, State::Done);
            dl.user_id = user_id;
            dl.unsent = Some(10_000.0);
            super::list().set(List(vec![dl]));

            let server = Arc::new(
                JellyfinServer::from_stored(crate::session::Stored {
                    server_id: "srv".into(),
                    name: "Test".into(),
                    address: "http://remux.test".into(),
                    token: "tok".into(),
                    user_id,
                    username: "tester".into(),
                })
                .unwrap(),
            );

            let status = signal(SharedString::from("syncing"));
            spawn(async move {
                sync(server).await;
                let kept = of(id).and_then(|d| d.unsent);
                status.set(SharedString::from(format!("done={kept:?}")));
            });

            view()
                .child(text(move || status.get()))
                .child(
                    view()
                        .on_press(move || {
                            unsent_final(id, 50_000.0);
                        })
                        .child(text("Update")),
                )
        }

        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network);

        let mut app = Headless::start(cfg).unwrap();
        stop_seen_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("sync should send Stopped");
        // While sync's Stopped request is still in flight, record a newer offline position.
        app.press("Update").unwrap();
        // Now complete the in-flight sync Stopped request with 204.
        let mut ok = StubResponse::default();
        ok.status = 204;
        held_stop.lock().unwrap().take().expect("held reply").send(ok);

        app.wait_for("done=Some(50000.0)")
            .expect("sync completion must not erase a newer offline position recorded while in flight");
    }
}
