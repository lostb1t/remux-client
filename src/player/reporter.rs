use std::cell::Cell;
use std::sync::Arc;

use log::debug;
use uuid::Uuid;

use super::api::Stage;
use crate::sdks::{
    PlayMethod, PlaybackInfo, ReportPlaybackProgress, ReportPlaybackStart, ReportPlaybackStopped,
};
use crate::server::JellyfinServer;

// Active (not-yet-stopped) `Reporter` instances on this engine thread, so a `Stopped` report
// from an outgoing track or episode does not trigger `downloads::sync` while a replacement
// playback is already active.
thread_local! {
    static ACTIVE_PLAYBACKS: Cell<usize> = const { Cell::new(0) };
}

/// Tells the server how one playback is going.
pub struct Reporter {
    server: Arc<JellyfinServer>,
    item_id: Uuid,
    source_id: Uuid,
    play_session_id: Option<String>,
    method: PlayMethod,
    stopped: Cell<bool>,
    sent: Cell<u64>,
    answered: Cell<u64>,
    /// The season and the show the item is in: what shows them is told when it stops.
    parents: Vec<Uuid>,
}

/// Whether any `Reporter` on this engine thread is still active (not yet stopped).
pub(crate) fn has_active_playback() -> bool {
    ACTIVE_PLAYBACKS.with(Cell::get) > 0
}

impl Reporter {
    pub fn new(
        server: Arc<JellyfinServer>,
        item_id: Uuid,
        source_id: Uuid,
        play_session_id: Option<String>,
        method: PlayMethod,
    ) -> Self {
        ACTIVE_PLAYBACKS.with(|active| active.set(active.get() + 1));
        Self {
            server,
            item_id,
            source_id,
            play_session_id,
            method,
            stopped: Cell::new(false),
            sent: Cell::new(0),
            answered: Cell::new(0),
            parents: Vec::new(),
        }
    }

    /// The season and the show the item is in, told along when it stops.
    pub fn with_parents(mut self, parents: impl IntoIterator<Item = Option<Uuid>>) -> Self {
        self.parents = parents.into_iter().flatten().collect();
        self
    }

    fn info(&self, position_ms: f64, paused: bool, audio: Option<i64>, subtitle: Option<i64>) -> PlaybackInfo {
        PlaybackInfo {
            item_id: self.item_id,
            // As text, without dashes, which is how Jellyfin has the id of a version.
            media_source_id: Some(self.source_id.simple().to_string()),
            play_session_id: self.play_session_id.clone(),
            position_ticks: Some((position_ms * 10_000.0) as i64),
            is_paused: paused,
            can_seek: true,
            play_method: Some(self.method.clone()),
            audio_stream_index: audio.map(|a| a as i32),
            subtitle_stream_index: subtitle.map(|s| s as i32),
            ..Default::default()
        }
    }

    pub async fn report(
        &self,
        stage: Stage,
        position_ms: f64,
        paused: bool,
        audio: Option<i64>,
        subtitle: Option<i64>,
    ) {
        if self.stopped.get() {
            return;
        }
        let seq = self.sent.get() + 1;
        self.sent.set(seq);
        if matches!(stage, Stage::Stopped) {
            self.stopped.set(true);
            ACTIVE_PLAYBACKS.with(|active| active.set(active.get().saturating_sub(1)));
        }
        let info = self.info(position_ms, paused, audio, subtitle);
        let api = self.server.api();
        let result = match stage {
            Stage::Start => api.execute(ReportPlaybackStart(info)).await,
            Stage::Progress => api.execute(ReportPlaybackProgress(info)).await,
            Stage::Stopped => api.execute(ReportPlaybackStopped(info)).await,
        };
        if !matches!(stage, Stage::Stopped) && (self.stopped.get() || self.answered.get() > seq) {
            return;
        }
        if seq > self.answered.get() {
            self.answered.set(seq);
        }
        match result {
            // Offline: a download keeps where it was, to tell the server later (`downloads::sync`).
            Err(err) => {
                debug!("could not report playback ({stage:?}): {err}");
                if !matches!(stage, Stage::Start) && should_record_unsent(&err) {
                    if matches!(stage, Stage::Stopped) {
                        crate::downloads::unsent_final(self.item_id, position_ms);
                    } else {
                        crate::downloads::unsent(self.item_id, position_ms);
                    }
                }
            }
            Ok(_) => {
                crate::downloads::sent(self.item_id);
                if matches!(stage, Stage::Stopped)
                    && !has_active_playback()
                    && crate::downloads::has_unsent()
                {
                    let server = self.server.clone();
                    nsh_core::prelude::spawn(async move {
                        crate::downloads::sync(server).await;
                    });
                }
            }
        }
        // Where it was left, and whether it is watched now, show on what was open before it
        // (the page of the item, the rows of the home screen) without opening it again. Only
        // now: the server has it.
        if matches!(stage, Stage::Stopped) {
            let parents = self.parents.iter().copied().map(Some);
            crate::user_data::changed(std::iter::once(Some(self.item_id)).chain(parents));
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.get()
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        if !self.stopped.get() {
            ACTIVE_PLAYBACKS.with(|active| active.set(active.get().saturating_sub(1)));
        }
    }
}

fn should_record_unsent(err: &crate::sdks::ApiError) -> bool {
    matches!(
        err,
        crate::sdks::ApiError::Unreachable(_)
            | crate::sdks::ApiError::Unauthorized
            | crate::sdks::ApiError::Http { status: 500..=599, .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::{Download, State};
    use crate::player::engine::StreamKind;
    use crate::player::stream::ResolvedStream;
    use crate::sdks::ApiError;
    use crate::session::Stored;

    fn test_download(id: Uuid, user_id: Uuid, unsent: Option<f64>) -> Download {
        Download {
            id,
            user_id,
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
            folder: "/tmp/nonexistent-reporter-test".into(),
            picture: None,
            job: 1,
            state: State::Done,
            bytes: 0,
            total: 0,
            added_ms: 1.0,
            unsent,
            missing_subtitles: 0,
        }
    }

    fn test_server(user_id: Uuid) -> Arc<JellyfinServer> {
        Arc::new(
            JellyfinServer::from_stored(Stored {
                server_id: "test-server".into(),
                name: "Test".into(),
                address: "http://remux.test".into(),
                token: "test-token".into(),
                user_id,
                username: "tester".into(),
            })
            .unwrap(),
        )
    }

    fn stub_status(status: u16) -> nsh_testing::StubResponse {
        let mut resp = nsh_testing::StubResponse::default();
        resp.status = status;
        resp
    }

    #[test]
    fn retryable_errors_record_unsent_progress() {
        assert!(should_record_unsent(&ApiError::Unreachable("offline".into())));
        assert!(should_record_unsent(&ApiError::Unauthorized));
        assert!(should_record_unsent(&ApiError::Http { status: 500, path: "/Sessions/Playing/Progress".into() }));
        assert!(should_record_unsent(&ApiError::Http { status: 502, path: "/Sessions/Playing/Stopped".into() }));
        assert!(should_record_unsent(&ApiError::Http { status: 503, path: "/Sessions/Playing/Progress".into() }));
        assert!(!should_record_unsent(&ApiError::Http { status: 404, path: "/Sessions/Playing/Progress".into() }));
    }

    #[test]
    fn report_only_syncs_other_downloads_after_stopped() {
        use std::rc::Rc;
        use std::time::Duration;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::*;
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, windowed_root};

        let _lock = crate::downloads::SYNC_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let playing_id = Uuid::new_v4();
            let other_id = Uuid::new_v4();
            crate::downloads::set_for_test(vec![test_download(other_id, user_id, Some(42_000.0))]);

            let server = test_server(user_id);
            let reporter = Rc::new(Reporter::new(
                server,
                playing_id,
                Uuid::new_v4(),
                Some("sess-1".into()),
                PlayMethod::DirectPlay,
            ));

            let phase = signal(SharedString::from("starting"));
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Start, 0.0, false, None, None).await;
                    reporter.report(Stage::Progress, 5_000.0, false, None, None).await;
                    phase.set(SharedString::from("mid-done"));
                });
            }

            let stop_reporter = reporter.clone();
            view()
                .child(text(move || {
                    let unsent = crate::downloads::of(other_id).and_then(|d| d.unsent);
                    SharedString::from(format!("{}={unsent:?}", phase.get()))
                }))
                .child(
                    view()
                        .on_press(move || {
                            let reporter = stop_reporter.clone();
                            spawn(async move {
                                reporter.report(Stage::Stopped, 10_000.0, true, None, None).await;
                                phase.set(SharedString::from("stop-done"));
                            });
                        })
                        .child(text("Stop")),
                )
        }

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            stub_status(204),
        )]));
        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network.clone());

        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("mid-done=Some(42000.0)").expect("start/progress must leave other unsent intact");
        let _ = app.wait(Duration::from_millis(100));
        let mid_requests = network.requests();
        assert_eq!(
            mid_requests.len(),
            2,
            "only Start and Progress should be sent before Stopped; got: {:?}",
            mid_requests.iter().map(|r| &r.url).collect::<Vec<_>>()
        );
        assert!(mid_requests[0].url.ends_with("/sessions/playing"));
        assert!(mid_requests[1].url.ends_with("/sessions/playing/progress"));

        app.press("Stop").unwrap();
        app.wait_for("stop-done=None").expect("Stopped should trigger downloads::sync and clear other unsent");
        let all_requests = network.requests();
        assert_eq!(
            all_requests.len(),
            5,
            "expected Start + Progress + Stopped + sync(Start + Stopped); got: {:?}",
            all_requests.iter().map(|r| &r.url).collect::<Vec<_>>()
        );
        assert!(all_requests[2].url.ends_with("/sessions/playing/stopped"));
        assert!(all_requests[3].url.ends_with("/sessions/playing"));
        assert!(all_requests[4].url.ends_with("/sessions/playing/stopped"));
    }

    #[test]
    fn report_keeps_unsent_position_on_unauthorized() {
        use std::rc::Rc;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::{IntoElement, SharedString, component, signal, spawn, text};
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, windowed_root};

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let dl_id = Uuid::new_v4();
            crate::downloads::set_for_test(vec![test_download(dl_id, user_id, None)]);

            let server = test_server(user_id);
            let reporter = Rc::new(Reporter::new(
                server,
                dl_id,
                Uuid::new_v4(),
                Some("sess-401".into()),
                PlayMethod::DirectPlay,
            ));

            let status = signal(SharedString::from("pending"));
            spawn(async move {
                reporter.report(Stage::Progress, 12_000.0, false, None, None).await;
                let after_progress = crate::downloads::of(dl_id).and_then(|d| d.unsent);
                reporter.report(Stage::Stopped, 12_500.0, true, None, None).await;
                let after_stop = crate::downloads::of(dl_id).and_then(|d| d.unsent);
                status.set(SharedString::from(format!("{after_progress:?}/{after_stop:?}")));
            });

            text(move || status.get())
        }

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            stub_status(401),
        )]));
        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network);

        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Some(12000.0)/Some(12500.0)")
            .expect("Unauthorized (401) should retain both progress and final stop position");
    }

    #[test]
    fn report_does_not_sync_while_another_playback_is_active() {
        use std::rc::Rc;
        use std::time::Duration;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::*;
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, windowed_root};

        let _lock = crate::downloads::SYNC_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let other_id = Uuid::new_v4();
            crate::downloads::set_for_test(vec![test_download(other_id, user_id, Some(42_000.0))]);

            let server = test_server(user_id);
            let outgoing = Rc::new(Reporter::new(
                server.clone(),
                Uuid::new_v4(),
                Uuid::new_v4(),
                Some("sess-old".into()),
                PlayMethod::DirectPlay,
            ));
            let incoming = Rc::new(Reporter::new(
                server,
                Uuid::new_v4(),
                Uuid::new_v4(),
                Some("sess-new".into()),
                PlayMethod::DirectPlay,
            ));

            let phase = signal(SharedString::from("switching"));
            spawn(async move {
                outgoing.report(Stage::Stopped, 10_000.0, false, None, None).await;
                phase.set(SharedString::from("first-stopped"));
            });

            view()
                .child(text(move || {
                    let unsent = crate::downloads::of(other_id).and_then(|d| d.unsent);
                    SharedString::from(format!("{}={unsent:?}", phase.get()))
                }))
                .child(
                    view()
                        .on_press(move || {
                            let incoming = incoming.clone();
                            spawn(async move {
                                incoming.report(Stage::Stopped, 20_000.0, true, None, None).await;
                                phase.set(SharedString::from("second-stopped"));
                            });
                        })
                        .child(text("StopNext")),
                )
        }

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            stub_status(204),
        )]));
        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network.clone());

        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("first-stopped=Some(42000.0)")
            .expect("stopping outgoing track must not sync while replacement playback is active");
        let _ = app.wait(Duration::from_millis(50));
        assert_eq!(network.requests().len(), 1, "only outgoing Stopped should be sent while next playback is active");

        app.press("StopNext").unwrap();
        app.wait_for("second-stopped=None")
            .expect("stopping the last active playback should sync other downloads");
        assert_eq!(network.requests().len(), 4, "expected outgoing Stopped + incoming Stopped + sync(Start + Stopped)");
    }

    #[test]
    fn stale_progress_response_does_not_clear_failed_stop_position() {
        use std::rc::Rc;
        use std::sync::Mutex;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::*;
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, StubReply, StubRoute, windowed_root};

        let held_progress: Arc<Mutex<Option<StubReply>>> = Arc::new(Mutex::new(None));
        let held_for_handler = held_progress.clone();
        let (progress_seen_tx, progress_seen_rx) = std::sync::mpsc::channel::<()>();
        let progress_seen_tx = Mutex::new(Some(progress_seen_tx));

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            StubRoute::Handler(Arc::new(move |req, reply| {
                if req.url.ends_with("/sessions/playing/progress") {
                    *held_for_handler.lock().unwrap() = Some(reply);
                    if let Some(tx) = progress_seen_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                } else {
                    reply.send(stub_status(500));
                }
            })),
        )]));

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let dl_id = Uuid::new_v4();
            crate::downloads::set_for_test(vec![test_download(dl_id, user_id, None)]);

            let server = test_server(user_id);
            let reporter = Rc::new(Reporter::new(
                server,
                dl_id,
                Uuid::new_v4(),
                Some("sess-stale".into()),
                PlayMethod::DirectPlay,
            ));

            let progress_done = signal(false);
            let stop_done = signal(false);
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 10_000.0, false, None, None).await;
                    progress_done.set(true);
                });
            }

            view()
                .child(text(move || {
                    let unsent = crate::downloads::of(dl_id).and_then(|d| d.unsent);
                    SharedString::from(format!("s={},p={},u={unsent:?}", stop_done.get(), progress_done.get()))
                }))
                .child(
                    view()
                        .on_press(move || {
                            let reporter = reporter.clone();
                            spawn(async move {
                                reporter.report(Stage::Stopped, 12_500.0, true, None, None).await;
                                stop_done.set(true);
                            });
                        })
                        .child(text("FailStop")),
                )
        }

        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network);

        let mut app = Headless::start(cfg).unwrap();
        progress_seen_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("Progress request should be in flight");
        app.press("FailStop").unwrap();
        app.wait_for("s=true,p=false,u=Some(12500.0)")
            .expect("failed Stopped should record final position");

        // Now resolve the earlier in-flight Progress request with 204 OK.
        held_progress.lock().unwrap().take().expect("held Progress reply").send(stub_status(204));
        app.wait_for("s=true,p=true,u=Some(12500.0)")
            .expect("stale Progress Ok must not clear failed Stopped position");
    }

    #[test]
    fn failed_progress_saves_while_newer_progress_is_in_flight() {
        use std::collections::VecDeque;
        use std::rc::Rc;
        use std::sync::Mutex;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::*;
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, StubReply, StubResponse, StubRoute, windowed_root};

        fn stub_unreachable(msg: &str) -> StubResponse {
            let mut resp = StubResponse::default();
            resp.error = Some(msg.into());
            resp
        }

        let held: Arc<Mutex<VecDeque<StubReply>>> = Arc::new(Mutex::new(VecDeque::new()));
        let held_for_handler = held.clone();
        let (seen_tx, seen_rx) = std::sync::mpsc::channel::<()>();
        let seen_tx = Mutex::new(seen_tx);

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            StubRoute::Handler(Arc::new(move |_req, reply| {
                held_for_handler.lock().unwrap().push_back(reply);
                let _ = seen_tx.lock().unwrap().send(());
            })),
        )]));

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let dl_id = Uuid::new_v4();
            crate::downloads::set_for_test(vec![test_download(dl_id, user_id, None)]);

            let server = test_server(user_id);
            let reporter = Rc::new(Reporter::new(
                server,
                dl_id,
                Uuid::new_v4(),
                Some("sess-timeout".into()),
                PlayMethod::DirectPlay,
            ));

            let p1_done = signal(false);
            let p2_done = signal(false);
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 10_000.0, false, None, None).await;
                    p1_done.set(true);
                });
            }
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 20_000.0, false, None, None).await;
                    p2_done.set(true);
                });
            }

            text(move || {
                let unsent = crate::downloads::of(dl_id).and_then(|d| d.unsent);
                SharedString::from(format!("p1={},p2={},u={unsent:?}", p1_done.get(), p2_done.get()))
            })
        }

        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network);

        let mut app = Headless::start(cfg).unwrap();
        seen_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("first progress in flight");
        seen_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("second progress in flight");

        // First progress times out while second is still in flight: must still save 10_000.0.
        held.lock().unwrap().pop_front().expect("first reply").send(stub_unreachable("timeout"));
        app.wait_for("p1=true,p2=false,u=Some(10000.0)")
            .expect("failed progress must be saved while a newer report is still unanswered");

        // Second progress then times out: advances saved position to 20_000.0.
        held.lock().unwrap().pop_front().expect("second reply").send(stub_unreachable("timeout"));
        app.wait_for("p1=true,p2=true,u=Some(20000.0)")
            .expect("second failed progress should advance saved position");
    }

    #[test]
    fn older_progress_ignored_after_newer_progress_answered() {
        use std::collections::VecDeque;
        use std::rc::Rc;
        use std::sync::Mutex;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::*;
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, StubReply, StubResponse, StubRoute, windowed_root};

        fn stub_unreachable(msg: &str) -> StubResponse {
            let mut resp = StubResponse::default();
            resp.error = Some(msg.into());
            resp
        }

        let held: Arc<Mutex<VecDeque<StubReply>>> = Arc::new(Mutex::new(VecDeque::new()));
        let held_for_handler = held.clone();
        let (seen_tx, seen_rx) = std::sync::mpsc::channel::<()>();
        let seen_tx = Mutex::new(seen_tx);

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            StubRoute::Handler(Arc::new(move |_req, reply| {
                held_for_handler.lock().unwrap().push_back(reply);
                let _ = seen_tx.lock().unwrap().send(());
            })),
        )]));

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let dl_id = Uuid::new_v4();
            crate::downloads::set_for_test(vec![test_download(dl_id, user_id, None)]);

            let server = test_server(user_id);
            let reporter = Rc::new(Reporter::new(
                server,
                dl_id,
                Uuid::new_v4(),
                Some("sess-ooo".into()),
                PlayMethod::DirectPlay,
            ));

            let p1_done = signal(false);
            let p2_done = signal(false);
            let p3_done = signal(false);
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 10_000.0, false, None, None).await;
                    p1_done.set(true);
                });
            }
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 20_000.0, false, None, None).await;
                    p2_done.set(true);
                });
            }
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 30_000.0, false, None, None).await;
                    p3_done.set(true);
                });
            }

            text(move || {
                let unsent = crate::downloads::of(dl_id).and_then(|d| d.unsent);
                SharedString::from(format!(
                    "p1={},p2={},p3={},u={unsent:?}",
                    p1_done.get(),
                    p2_done.get(),
                    p3_done.get()
                ))
            })
        }

        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network);

        let mut app = Headless::start(cfg).unwrap();
        for _ in 0..3 {
            seen_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("progress in flight");
        }
        let r1 = held.lock().unwrap().pop_front().expect("r1");
        let r2 = held.lock().unwrap().pop_front().expect("r2");
        let r3 = held.lock().unwrap().pop_front().expect("r3");

        // Newer p3 fails first -> saves 30_000.0.
        r3.send(stub_unreachable("offline"));
        app.wait_for("p1=false,p2=false,p3=true,u=Some(30000.0)")
            .expect("p3 failure should save 30_000.0");

        // Older p2 fails later -> must NOT roll back 30_000.0 to 20_000.0.
        r2.send(stub_unreachable("timeout"));
        app.wait_for("p1=false,p2=true,p3=true,u=Some(30000.0)")
            .expect("older failed progress must not overwrite newer answered progress");

        // Older p1 succeeds later -> must NOT clear 30_000.0.
        r1.send(stub_status(204));
        app.wait_for("p1=true,p2=true,p3=true,u=Some(30000.0)")
            .expect("older Ok progress must not clear newer answered progress");
    }

    #[test]
    fn older_failed_progress_ignored_after_newer_ok_answered() {
        use std::collections::VecDeque;
        use std::rc::Rc;
        use std::sync::Mutex;

        use nsh_core::platform::{Idiom, Os};
        use nsh_core::prelude::*;
        use nsh_engine::EngineConfig;
        use nsh_testing::{Headless, StubNetwork, StubReply, StubResponse, StubRoute, windowed_root};

        fn stub_unreachable(msg: &str) -> StubResponse {
            let mut resp = StubResponse::default();
            resp.error = Some(msg.into());
            resp
        }

        let held: Arc<Mutex<VecDeque<StubReply>>> = Arc::new(Mutex::new(VecDeque::new()));
        let held_for_handler = held.clone();
        let (seen_tx, seen_rx) = std::sync::mpsc::channel::<()>();
        let seen_tx = Mutex::new(seen_tx);

        let network = Arc::new(StubNetwork::new([(
            "POST http://remux.test/*".to_owned(),
            StubRoute::Handler(Arc::new(move |_req, reply| {
                held_for_handler.lock().unwrap().push_back(reply);
                let _ = seen_tx.lock().unwrap().send(());
            })),
        )]));

        #[component]
        fn Dummy() -> impl IntoElement {
            let user_id = Uuid::new_v4();
            let dl_id = Uuid::new_v4();
            crate::downloads::set_for_test(vec![test_download(dl_id, user_id, Some(5_000.0))]);

            let server = test_server(user_id);
            let reporter = Rc::new(Reporter::new(
                server,
                dl_id,
                Uuid::new_v4(),
                Some("sess-ok-first".into()),
                PlayMethod::DirectPlay,
            ));

            let p1_done = signal(false);
            let p2_done = signal(false);
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 10_000.0, false, None, None).await;
                    p1_done.set(true);
                });
            }
            {
                let reporter = reporter.clone();
                spawn(async move {
                    reporter.report(Stage::Progress, 20_000.0, false, None, None).await;
                    p2_done.set(true);
                });
            }

            text(move || {
                let unsent = crate::downloads::of(dl_id).and_then(|d| d.unsent);
                SharedString::from(format!("p1={},p2={},u={unsent:?}", p1_done.get(), p2_done.get()))
            })
        }

        let mut cfg = EngineConfig::new(windowed_root::<Dummy>());
        cfg.environment.os = Os::Web;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.network = Some(network);

        let mut app = Headless::start(cfg).unwrap();
        seen_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("p1 in flight");
        seen_rx.recv_timeout(std::time::Duration::from_secs(5)).expect("p2 in flight");
        let r1 = held.lock().unwrap().pop_front().expect("r1");
        let r2 = held.lock().unwrap().pop_front().expect("r2");

        // Newer p2 succeeds first -> clears unsent to None.
        r2.send(stub_status(204));
        app.wait_for("p1=false,p2=true,u=None")
            .expect("newer Ok progress should clear unsent");

        // Older p1 fails later -> must NOT re-record stale 10_000.0.
        r1.send(stub_unreachable("timeout"));
        app.wait_for("p1=true,p2=true,u=None")
            .expect("older failed progress must not re-record after newer Ok was answered");
    }
}
