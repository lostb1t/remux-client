//! The files of downloads on a desktop (Mac, Windows, Linux), which has no DownloadManager as
//! Android has: two threads that fetch them, and what the shared code asks of Android's
//! (`enqueue`, `remove`, `snapshot`, with the same words) so that the rest of `downloads` is the
//! same on both.
//!
//! A file comes into `video.part` beside where it goes, and gets its name when it is whole. What
//! came of it is kept: it is taken up from there after the line broke off and after the app was
//! closed (`downloads::resume`), with a Range request, as long as it is still the same file on the
//! server (`video.info` has its length and its validator).

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// How many files come at the same time; the others wait for their turn.
const AT_ONCE: usize = 2;
/// How often in a row the server may answer with an error of its own (5xx) before it is given up.
/// A line that is gone is waited for without an end.
const SERVER_ERRORS: u32 = 10;

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Queued,
    Waiting(&'static str),
    Running,
    Done,
    Failed(String),
}

struct Job {
    id: i64,
    url: String,
    path: PathBuf,
    stage: Stage,
    bytes: u64,
    total: u64,
    /// Not tried again before.
    not_before: Instant,
    /// Tries in a row that brought nothing.
    tries: u32,
    /// A thread is at it.
    active: bool,
    /// Taken away while a thread is at it, which ends it and cleans up.
    cancelled: bool,
}

#[derive(Default)]
struct Jobs {
    list: Vec<Job>,
    last: i64,
}

static JOBS: LazyLock<Mutex<Jobs>> = LazyLock::new(Default::default);
static WAKE: Condvar = Condvar::new();
/// Goes up with every change, so that who looks each second sees there is nothing new.
static VERSION: AtomicU64 = AtomicU64::new(1);

fn jobs() -> MutexGuard<'static, Jobs> {
    JOBS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn changed() {
    VERSION.fetch_add(1, Ordering::Release);
}

pub fn version() -> u64 {
    VERSION.load(Ordering::Acquire)
}

fn beside(path: &Path, extension: &str) -> PathBuf {
    path.with_extension(extension)
}

/// How much of the file `path` came already.
pub fn came(path: &Path) -> u64 {
    std::fs::metadata(beside(path, "part")).map_or(0, |file| file.len())
}

/// Starts fetching `url` into the file `path` (its folder is there): the job's id.
pub fn enqueue(url: &str, path: &Path) -> i64 {
    static THREADS: Once = Once::new();
    THREADS.call_once(|| {
        for _ in 0..AT_ONCE {
            if let Err(error) = std::thread::Builder::new().name("download".into()).spawn(work) {
                log::error!("downloads: no thread: {error}");
            }
        }
    });
    let mut jobs = jobs();
    jobs.last += 1;
    let id = jobs.last;
    jobs.list.push(Job {
        id,
        url: url.to_owned(),
        path: path.to_owned(),
        stage: Stage::Queued,
        bytes: came(path),
        total: 0,
        not_before: Instant::now(),
        tries: 0,
        active: false,
        cancelled: false,
    });
    drop(jobs);
    changed();
    WAKE.notify_all();
    id
}

/// Stops a download. What came of it goes, here or (a thread is at it) as the thread ends.
pub fn remove(id: i64) {
    let mut jobs = jobs();
    let Some(at) = jobs.list.iter().position(|job| job.id == id) else { return };
    if jobs.list[at].active {
        jobs.list[at].cancelled = true;
    } else {
        let job = jobs.list.remove(at);
        discard(&job.path);
    }
    drop(jobs);
    changed();
}

/// How far the downloads are, as Android's `Downloads.snapshot` says it.
pub fn snapshot() -> Value {
    jobs()
        .list
        .iter()
        .filter(|job| !job.cancelled)
        .map(|job| {
            let (state, reason) = match &job.stage {
                Stage::Queued => ("queued", ""),
                Stage::Waiting(why) => ("waiting", *why),
                Stage::Running => ("running", ""),
                Stage::Done => ("done", ""),
                Stage::Failed(why) => ("failed", why.as_str()),
            };
            json!({ "id": job.id, "state": state, "reason": reason, "bytes": job.bytes, "total": job.total })
        })
        .collect()
}

/// Takes away what came of a file that is not whole.
fn discard(path: &Path) {
    let _ = std::fs::remove_file(beside(path, "part"));
    let _ = std::fs::remove_file(beside(path, "info"));
}

/// A thread's work: the next file whose turn it is, for as long as the app runs.
fn work() {
    loop {
        let (id, url, path) = next();
        let outcome = fetch(&url, &path, &|bytes, total| {
            let mut jobs = jobs();
            let Some(job) = jobs.list.iter_mut().find(|job| job.id == id) else { return false };
            if job.cancelled {
                return false;
            }
            if (&job.stage, job.bytes, job.total) != (&Stage::Running, bytes, total) {
                (job.stage, job.bytes, job.total) = (Stage::Running, bytes, total);
                changed();
            }
            true
        });
        finish(id, outcome);
    }
}

/// Waits for a job that can be done now, and takes it.
fn next() -> (i64, String, PathBuf) {
    let mut jobs = jobs();
    loop {
        let now = Instant::now();
        // A file that was taken away and asked for again: first the thread that is at it stops.
        let busy: Vec<PathBuf> = jobs.list.iter().filter(|job| job.active).map(|job| job.path.clone()).collect();
        let open = |job: &Job| !job.active && !job.cancelled && matches!(job.stage, Stage::Queued | Stage::Waiting(_));
        if let Some(job) = jobs.list.iter_mut().find(|job| open(job) && job.not_before <= now && !busy.contains(&job.path)) {
            job.active = true;
            return (job.id, job.url.clone(), job.path.clone());
        }
        let wait = jobs.list.iter().filter(|job| open(job) && job.not_before > now).map(|job| job.not_before - now).min();
        jobs = match wait {
            Some(wait) => WAKE.wait_timeout(jobs, wait).unwrap_or_else(PoisonError::into_inner).0,
            None => WAKE.wait(jobs).unwrap_or_else(PoisonError::into_inner),
        };
    }
}

fn finish(id: i64, outcome: Outcome) {
    let mut jobs = jobs();
    let Some(at) = jobs.list.iter().position(|job| job.id == id) else { return };
    if jobs.list[at].cancelled {
        let job = jobs.list.remove(at);
        discard(&job.path);
        // Windows keeps the folder while the file in it is open. Not when it was asked for again.
        if !jobs.list.iter().any(|other| other.path == job.path)
            && let Some(folder) = job.path.parent()
        {
            let _ = std::fs::remove_dir(folder);
        }
    } else {
        let job = &mut jobs.list[at];
        job.active = false;
        job.stage = match outcome {
            Outcome::Done(bytes) => {
                (job.bytes, job.total) = (bytes, bytes);
                Stage::Done
            }
            Outcome::Broke { why, server, came } => {
                job.tries = if came { 0 } else { job.tries + 1 };
                if server && job.tries >= SERVER_ERRORS {
                    Stage::Failed("The server keeps answering with an error".into())
                } else {
                    // 2, 4, 8 … 60 seconds.
                    job.not_before = Instant::now() + Duration::from_secs((2_u64 << job.tries.min(5)).min(60));
                    Stage::Waiting(why)
                }
            }
            Outcome::Failed(why) => Stage::Failed(why),
            Outcome::Stopped => Stage::Failed("It was stopped".into()),
        };
        if let Stage::Failed(why) = &job.stage {
            log::warn!("download job {id}: {why}");
            discard(&job.path);
        }
    }
    drop(jobs);
    changed();
    // The other thread may have waited for this path.
    WAKE.notify_all();
}

/// How a try ended.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// The file is there, this long.
    Done(u64),
    /// Worth trying again: the line, or (`server`) an error of the server's own. `came`: this try
    /// brought something.
    Broke { why: &'static str, server: bool, came: bool },
    Failed(String),
    /// Taken away meanwhile.
    Stopped,
}

/// The client the files come through: the system's certificates, as the app's other requests.
/// Nothing for 30 seconds is a line that broke off; a whole film may take as long as it takes.
fn agent(url: &str) -> &'static ureq::Agent {
    static PROXIED: OnceLock<ureq::Agent> = OnceLock::new();
    static DIRECT: OnceLock<ureq::Agent> = OnceLock::new();
    // A server on this machine: not through a proxy of the environment.
    let direct = url::Url::parse(url).is_ok_and(|url| match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    });
    (if direct { &DIRECT } else { &PROXIED }).get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .http_status_as_error(false)
            // The file as it is, whose length is the one that is said.
            .accept_encoding("identity");
        let config = if direct { config.proxy(None) } else { config };
        config.build().into()
    })
}

/// The file on the server that a part is of: its length, and what the server knows it by (an
/// ETag or a date; empty: neither).
#[derive(Clone, Debug, PartialEq)]
struct Info {
    total: u64,
    validator: String,
}

impl Info {
    fn read(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(beside(path, "info")).ok()?;
        let (total, validator) = text.split_once('\n')?;
        Some(Self { total: total.parse().ok()?, validator: validator.to_owned() })
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(beside(path, "info"), format!("{}\n{}", self.total, self.validator))
    }
}

/// "bytes 100-199/200": where it starts, and the length of the whole (0: not said).
fn content_range(text: &str) -> Option<(u64, u64)> {
    let (range, total) = text.trim().strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.parse().ok()?, total.parse().unwrap_or(0)))
}

fn not_written(error: &std::io::Error) -> Outcome {
    log::warn!("download: {error}");
    Outcome::Failed(match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "Not enough space on the disk".into(),
        _ => "Could not write the file".into(),
    })
}

/// One try to fetch `url` into `path`, from where an earlier one came to. `progress` hears how far
/// it is (the bytes, and the whole or 0) and says whether to go on.
fn fetch(url: &str, path: &Path, progress: &dyn Fn(u64, u64) -> bool) -> Outcome {
    let part = beside(path, "part");
    let known = Info::read(path);
    let mut have = match &known {
        Some(info) if info.total == 0 || came(path) <= info.total => came(path),
        _ => 0,
    };
    if let Some(info) = &known
        && have > 0
        && have == info.total
    {
        // Whole already: the app was closed just before it got its name.
        return named(&part, path, have);
    }
    let mut request = agent(url).get(url);
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
        if let Some(info) = known.as_ref().filter(|info| !info.validator.is_empty()) {
            request = request.header("If-Range", &info.validator);
        }
    }
    let line = |came: bool| Outcome::Broke { why: "Waiting for a connection", server: false, came };
    let mut response = match request.call() {
        Ok(response) => response,
        Err(error) => {
            // The address has the user's token in it: only what went wrong, not where.
            log::info!("download: no answer ({error})");
            return line(false);
        }
    };
    let header = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned();
    let status = response.status().as_u16();
    let etag = header("etag");
    let strong = !etag.is_empty() && !etag.starts_with("W/");
    // Whether the rest is of the file the part is of. Looked at here too: some servers give the
    // rest whatever `If-Range` says.
    let same = |total: u64| {
        known.as_ref().is_none_or(|info| info.total == total && (!strong || !info.validator.starts_with('"') || info.validator == etag))
    };
    let total = match status {
        200 => {
            // From the start: asked so, or another file by now, or a server without ranges.
            have = 0;
            header("content-length").parse().unwrap_or(0)
        }
        206 => match content_range(&header("content-range")) {
            Some((start, total)) if start == have && same(total) => total,
            _ => {
                discard(path);
                return Outcome::Broke { why: "Trying again soon", server: true, came: false };
            }
        },
        416 if have > 0 => {
            discard(path);
            return Outcome::Broke { why: "Trying again soon", server: true, came: false };
        }
        401 | 403 => return Outcome::Failed("The server does not allow it (any more)".into()),
        404 | 410 => return Outcome::Failed("The server does not have the file".into()),
        408 | 429 | 500..=599 => return Outcome::Broke { why: "Trying again soon", server: true, came: false },
        _ => return Outcome::Failed(format!("The server answered {status}")),
    };
    // A page instead of the film: a hotel's network that wants a login, a proxy.
    if header("content-type").starts_with("text/html") {
        return Outcome::Broke { why: "Trying again soon", server: true, came: false };
    }
    let validator = if strong { etag } else { header("last-modified") };
    let info = Info { total, validator };

    let opened = OpenOptions::new().create(true).write(true).truncate(false).open(&part).and_then(|mut file| {
        file.set_len(have)?;
        file.seek(SeekFrom::Start(have))?;
        info.write(path)?;
        Ok(file)
    });
    let mut file: File = match opened {
        Ok(file) => file,
        // Its folder went as it was taken away.
        Err(_) if !progress(have, total) => return Outcome::Stopped,
        Err(error) => return not_written(&error),
    };
    if !progress(have, total) {
        return Outcome::Stopped;
    }
    let from = have;
    let mut body = response.body_mut().as_reader();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let read = match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => {
                log::info!("download: broke off at {have} of {total} ({error})");
                return line(have > from);
            }
        };
        if let Err(error) = file.write_all(&buffer[..read]) {
            return not_written(&error);
        }
        have += read as u64;
        if !progress(have, total) {
            return Outcome::Stopped;
        }
    }
    if total > 0 && have < total {
        return line(have > from);
    }
    if let Err(error) = file.sync_all() {
        return not_written(&error);
    }
    drop(file);
    named(&part, path, have)
}

/// The whole file gets its name.
fn named(part: &Path, path: &Path, bytes: u64) -> Outcome {
    match std::fs::rename(part, path) {
        Ok(()) => {
            let _ = std::fs::remove_file(beside(path, "info"));
            Outcome::Done(bytes)
        }
        Err(error) => not_written(&error),
    }
}

/// The address of a file, as the players and the pictures take it: also on Windows, and in a
/// folder with a space or a `%` in its name.
pub fn file_url(path: &str) -> String {
    url::Url::from_file_path(path).map_or_else(|()| format!("file://{path}"), String::from)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;

    use super::*;

    /// A server with one file, whose `answer` gets the request (lowercase) and the line.
    fn serve(answer: impl Fn(usize, &str, &mut TcpStream) + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/film", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let mut request = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                while reader.read_line(&mut request).unwrap() > 2 {}
                let request = request.to_lowercase();
                log.lock().unwrap().push(request.clone());
                answer(n, &request, &mut stream);
            }
        });
        (url, asked)
    }

    fn film() -> Vec<u8> {
        (0..1_000_000_u32).map(|n| (n % 251) as u8).collect()
    }

    fn range(request: &str) -> Option<usize> {
        request.lines().find_map(|line| line.strip_prefix("range: bytes=")).map(|range| range.trim_end_matches(['-', '\r']).parse().unwrap())
    }

    /// Answers as a server with ranges does, `upto` bytes of it, then hangs up.
    fn send(stream: &mut TcpStream, request: &str, film: &[u8], etag: &str, upto: usize) {
        let whole = film.len();
        let from = range(request).filter(|_| request.contains(&format!("if-range: {etag}")));
        let head = match from {
            Some(from) => format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{whole}\r\nContent-Length: {}", whole - 1, whole - from),
            None => format!("HTTP/1.1 200 OK\r\nContent-Length: {whole}"),
        };
        let from = from.unwrap_or(0);
        let _ = write!(stream, "{head}\r\nETag: {etag}\r\nContent-Type: video/mp4\r\nConnection: close\r\n\r\n");
        let _ = stream.write_all(&film[from..from.saturating_add(upto).min(whole)]);
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("remux downloads {name} {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        folder.join("video")
    }

    fn until(id: i64, state: &str) -> Value {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let all = snapshot();
            let job = all.as_array().unwrap().iter().find(|job| job["id"] == id).cloned().unwrap_or_default();
            if job["state"] == state {
                return job;
            }
            assert!(Instant::now() < end, "never {state}: {job}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_file_that_broke_off_is_taken_up_where_it_was() {
        let (url, asked) = serve(|n, request, stream| send(stream, request, &film(), "\"a\"", if n == 0 { 400_000 } else { usize::MAX }));
        let path = folder("broke");
        assert_eq!(fetch(&url, &path, &|_, _| true), Outcome::Broke { why: "Waiting for a connection", server: false, came: true });
        let first = came(&path) as usize;
        assert!(first > 0 && !path.exists());
        assert_eq!(fetch(&url, &path, &|_, _| true), Outcome::Done(1_000_000));
        assert_eq!(range(&asked.lock().unwrap()[1]), Some(first));
        assert!(std::fs::read(&path).unwrap() == film());
        assert!(!beside(&path, "part").exists() && !beside(&path, "info").exists());
    }

    #[test]
    fn another_file_on_the_server_starts_again() {
        let (url, _) = serve(|n, request, stream| {
            let mut film = film();
            if n == 0 {
                film.fill(0);
                send(stream, request, &film, "\"a\"", 400_000);
            } else {
                send(stream, request, &film, "\"b\"", usize::MAX);
            }
        });
        let path = folder("another");
        assert!(matches!(fetch(&url, &path, &|_, _| true), Outcome::Broke { came: true, .. }));
        assert_eq!(fetch(&url, &path, &|_, _| true), Outcome::Done(1_000_000));
        assert!(std::fs::read(&path).unwrap() == film(), "nothing of the old file is in it");
    }

    #[test]
    fn a_server_that_ignores_if_range_does_not_mix_two_files() {
        let (url, _) = serve(|n, request, stream| {
            let mut film = film();
            if n == 0 {
                film.fill(0);
            }
            let etag = if n == 0 { "\"a\"" } else { "\"b\"" };
            // As if the condition held.
            let request = request.replace("if-range: \"a\"", &format!("if-range: {etag}"));
            send(stream, &request, &film, etag, if n == 0 { 400_000 } else { usize::MAX });
        });
        let path = folder("ignores");
        assert!(matches!(fetch(&url, &path, &|_, _| true), Outcome::Broke { came: true, .. }));
        assert!(matches!(fetch(&url, &path, &|_, _| true), Outcome::Broke { came: false, .. }));
        assert_eq!(fetch(&url, &path, &|_, _| true), Outcome::Done(1_000_000));
        assert!(std::fs::read(&path).unwrap() == film());
    }

    #[test]
    fn what_the_server_refuses_is_not_kept_as_the_film() {
        let answer = |head: &'static str| serve(move |_, _, stream| write!(stream, "HTTP/1.1 {head}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno").unwrap()).0;
        let path = folder("refused");
        let go = |url: String| fetch(&url, &path, &|_, _| true);
        assert!(matches!(go(answer("401 Unauthorized")), Outcome::Failed(_)));
        assert!(matches!(go(answer("404 Not Found")), Outcome::Failed(_)));
        assert!(matches!(go(answer("503 Service Unavailable")), Outcome::Broke { server: true, .. }));
        assert!(matches!(go(answer("200 OK\r\nContent-Type: text/html")), Outcome::Broke { .. }));
        assert!(!path.exists());
    }

    #[test]
    fn a_job_goes_on_by_itself_after_the_line_broke_off() {
        let (url, _) = serve(|n, request, stream| send(stream, request, &film(), "\"a\"", if n == 0 { 300_000 } else { usize::MAX }));
        let path = folder("job");
        let id = enqueue(&url, &path);
        until(id, "waiting");
        let job = until(id, "done");
        assert_eq!((job["bytes"].as_u64(), job["total"].as_u64()), (Some(1_000_000), Some(1_000_000)));
        assert!(std::fs::read(&path).unwrap() == film());
        remove(id);
    }

    #[test]
    fn taking_one_away_while_it_comes_leaves_nothing() {
        let (url, _) = serve(|_, request, stream| {
            let film = film();
            send(stream, request, &film, "\"a\"", 300_000);
            // The line stays open, slowly going on.
            for byte in film[300_000..].chunks(1000) {
                if stream.write_all(byte).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let path = folder("away");
        let id = enqueue(&url, &path);
        until(id, "running");
        remove(id);
        assert!(!snapshot().as_array().unwrap().iter().any(|job| job["id"] == id));
        let end = Instant::now() + Duration::from_secs(10);
        while path.parent().unwrap().exists() {
            assert!(Instant::now() < end, "its folder stays");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_file_address_goes_there_and_back() {
        let path = std::env::temp_dir().join("a b%20c").join("video");
        let address = file_url(path.to_str().unwrap());
        assert!(address.starts_with("file:///") && !address.contains(' '));
        assert_eq!(url::Url::parse(&address).unwrap().to_file_path().unwrap(), path);
    }
}
