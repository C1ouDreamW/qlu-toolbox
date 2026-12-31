mod event;

pub use event::*;

use crate::storage;
use chrono::{DateTime, Days, NaiveDate, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    time::Instant,
};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

const FILE_BYTES: usize = 2 * 1024 * 1024;
const STORE_BYTES: usize = 10 * 1024 * 1024;
const QUEUE_SIZE: usize = 256;
const LINE_BYTES: usize = 1024;
const DISABLED: u64 = 1;
pub const SNAPSHOT_BYTES: usize = 496 * 1024;
const MAX_EVENTS: usize = 4096;
const DAY_SECONDS: i64 = 86_400;
const RETENTION_SECONDS: i64 = 7 * DAY_SECONDS;
const QUOTA_LIFETIME_MS: i64 = DAY_SECONDS * 1000;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frozen {
    pub id: String,
    pub contents: String,
}

#[derive(Serialize)]
pub struct Settings {
    enabled: bool,
    bytes: Option<usize>,
}

struct Line {
    time: DateTime<Utc>,
    trace: String,
    important: bool,
    json: String,
}

impl Line {
    fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > LINE_BYTES {
            return None;
        }
        let mut value: Value = serde_json::from_slice(bytes).ok()?;
        let timestamp = value.as_object_mut()?.remove("timestamp")?;
        let timestamp = timestamp.as_str()?;
        let time = DateTime::parse_from_rfc3339(timestamp)
            .ok()?
            .with_timezone(&Utc);
        if !(20..=30).contains(&timestamp.len())
            || !timestamp.ends_with('Z')
            || !timestamp.as_bytes().first()?.is_ascii_digit()
            || !(1..=9999).contains(&chrono::Datelike::year(&time))
            || chrono::Timelike::nanosecond(&time) >= 1_000_000_000
            || (timestamp.len() > 20 && timestamp.as_bytes().get(19) != Some(&b'.'))
            || timestamp.as_bytes().get(10) != Some(&b'T')
        {
            return None;
        }
        Self::encode(serde_json::from_value(value).ok()?, time)
    }

    fn encode(record: Record, time: DateTime<Utc>) -> Option<Self> {
        if !record.valid() {
            return None;
        }
        let important = matches!(record.level, Level::Warn | Level::Error);
        let trace = record.trace_id.clone();
        let mut json = serde_json::to_value(record).ok()?;
        json["timestamp"] = time.to_rfc3339_opts(SecondsFormat::Millis, true).into();
        let json = serde_json::to_string(&json).ok()?;
        Some(Self {
            time,
            trace,
            important,
            json,
        })
    }
}

#[derive(Clone)]
pub struct Diagnostics {
    shared: Arc<Shared>,
    queue: SyncSender<Job>,
}

#[derive(Clone)]
pub struct Operation {
    sink: Diagnostics,
    trace: String,
    module: Module,
}

impl Operation {
    pub fn new(sink: Diagnostics, trace: impl Into<String>, module: Module) -> Self {
        Self {
            sink,
            trace: trace.into(),
            module,
        }
    }

    pub fn in_app(app: &AppHandle, trace: &str, module: Module) -> Option<Self> {
        Some(Self::new(
            app.try_state::<crate::commands::Desktop>()?
                .diagnostics
                .clone(),
            trace,
            module,
        ))
    }

    pub fn event(
        &self,
        stage: Stage,
        event: Outcome,
        channel: Channel,
        error: Option<ErrorCode>,
        status: Option<u16>,
        started: Option<Instant>,
    ) {
        let module = match stage {
            Stage::Authentication | Stage::Renewal => Module::Session,
            _ => self.module,
        };
        let mut record = Record::new(&self.trace, module, stage, event);
        record.channel = Some(channel);
        record.error_code = error;
        record.duration_ms = started.map(duration_ms);
        record.http_status =
            status.filter(|code| (100..=599).contains(code) || matches!(code, 901 | 904));
        self.sink.record(record);
    }

    pub fn finish_query(
        &self,
        stage: Stage,
        event: Outcome,
        channel: Channel,
        error: Option<ErrorCode>,
        status: Option<u16>,
        started: Instant,
    ) {
        // 查询覆盖整个通道的一次尝试。另保留采集、导出或具体失败阶段，便于定位。
        self.event(Stage::Query, event, channel, error, status, Some(started));
        if stage != Stage::Query {
            self.event(stage, event, channel, error, status, Some(started));
        }
    }

    pub fn credit_capture(&self, channel: Channel, capture: &Value, started: Instant) {
        let partial = capture["warnings"].as_array().is_some_and(|items| !items.is_empty());
        self.finish_query(
            Stage::Collect,
            if partial { Outcome::Partial } else { Outcome::Succeeded },
            channel,
            partial.then_some(ErrorCode::InvalidResponse),
            None,
            started,
        );
    }
}

pub fn duration_ms(started: Instant) -> u32 {
    started.elapsed().as_millis().min(86_400_000) as u32
}

pub fn write_error(error: &io::Error) -> ErrorCode {
    match error.kind() {
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => ErrorCode::InvalidData,
        io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        io::ErrorKind::StorageFull => ErrorCode::StorageFull,
        _ => ErrorCode::WriteFailed,
    }
}

enum Job {
    Append(u64, Line),
    Barrier(mpsc::Sender<()>),
}

struct Shared {
    state: AtomicU64,
    store: Mutex<Store>,
    disabled_path: PathBuf,
    admission_path: PathBuf,
    submission: tokio::sync::Mutex<()>,
}

struct Store {
    root: PathBuf,
    active: Option<PathBuf>,
    frozen: Option<Frozen>,
    pending: Option<(String, String)>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Admission {
    quota_key: Option<String>,
    quota_expires_at: i64,
    retry_until: i64,
}

impl Diagnostics {
    pub fn open(log_dir: &Path, local_data_dir: &Path) -> Self {
        let state_dir = local_data_dir.join("diagnostics-state");
        let disabled_path = state_dir.join("disabled");
        let enabled = matches!(disabled_path.try_exists(), Ok(false));
        let shared = Arc::new(Shared {
            state: AtomicU64::new(if enabled { 0 } else { DISABLED }),
            store: Mutex::new(Store {
                root: log_dir.join("diagnostics-v1"),
                active: None,
                frozen: None,
                pending: None,
            }),
            disabled_path,
            admission_path: state_dir.join("admission.json"),
            submission: tokio::sync::Mutex::new(()),
        });
        let (queue, rx) = mpsc::sync_channel(QUEUE_SIZE);
        let worker = shared.clone();
        // 诊断线程启动、排队或磁盘出错都不影响产品功能。
        let _ = std::thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || {
                if let Ok(mut store) = worker.store.lock() {
                    let _ = clean_temps(&state_dir);
                    let _ = store.prune(Utc::now(), 0);
                    let _ = worker.admission(Utc::now().timestamp_millis());
                }
                while let Ok(job) = rx.recv() {
                    match job {
                        Job::Append(generation, line) => {
                            if let Ok(mut store) = worker.store.lock() {
                                if generation == worker.state.load(Ordering::Acquire) {
                                    let _ = store.append(line, Utc::now());
                                }
                            }
                        }
                        Job::Barrier(ready) => {
                            let _ = ready.send(());
                        }
                    }
                }
            });
        Self { shared, queue }
    }

    pub fn record(&self, record: Record) {
        let generation = self.shared.state.load(Ordering::Acquire);
        if generation & DISABLED == 0 {
            if let Some(line) = Line::encode(record, Utc::now()) {
                let _ = self.queue.try_send(Job::Append(generation, line));
            }
        }
    }

    fn store(&self) -> io::Result<std::sync::MutexGuard<'_, Store>> {
        self.shared
            .store
            .lock()
            .map_err(|_| io::Error::other("diagnostics unavailable"))
    }

    pub fn settings(&self) -> io::Result<Settings> {
        self.with_enabled(None)
    }

    pub fn set_enabled(&self, enabled: bool) -> io::Result<Settings> {
        self.with_enabled(Some(enabled))
    }

    fn with_enabled(&self, new_value: Option<bool>) -> io::Result<Settings> {
        let mut store = self.store()?;
        let current = self.shared.state.load(Ordering::Acquire);
        if let Some(enabled) = new_value.filter(|enabled| *enabled != (current & DISABLED == 0)) {
            if enabled {
                delete(&self.shared.disabled_path)?;
            } else {
                storage::atomic_write_private(&self.shared.disabled_path, b"1")?;
            }
            self.shared.state.store(
                ((current + 2) & !DISABLED) | u64::from(!enabled),
                Ordering::Release,
            );
        }
        let bytes = store.prune(Utc::now(), 0).ok();
        Ok(Settings {
            enabled: self.shared.state.load(Ordering::Acquire) & DISABLED == 0,
            bytes,
        })
    }

    pub fn clear(&self) -> io::Result<Settings> {
        let mut store = self.store()?;
        self.shared.state.fetch_add(2, Ordering::AcqRel);
        store.active = None;
        store.invalidate_snapshot();
        let mut failure = clean_temps(&store.root).err();
        for file in store.files()? {
            if let Err(error) = delete(&file.path) {
                failure = Some(error);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(Settings {
            enabled: self.shared.state.load(Ordering::Acquire) & DISABLED == 0,
            bytes: Some(0),
        })
    }

    pub fn freeze(&self, hours: u32) -> io::Result<Frozen> {
        if !matches!(hours, 1 | 24 | 72 | 168) {
            return Err(io::Error::other("invalid diagnostics range"));
        }
        let (ready, wait) = mpsc::channel();
        if self.queue.send(Job::Barrier(ready)).is_ok() {
            let _ = wait.recv();
        }
        let mut store = self.store()?;
        store.invalidate_snapshot();
        let now = Utc::now();
        store.prune(now, 0)?;
        let cutoff = now - chrono::Duration::hours(i64::from(hours));
        let mut lines = Vec::new();
        for file in store
            .files()?
            .into_iter()
            .filter(|file| file.day >= cutoff.date_naive())
        {
            lines.extend(
                read_lines(&file.path)?
                    .into_iter()
                    .filter(|line| (cutoff..=now).contains(&line.time)),
            );
        }
        let frozen = Frozen {
            id: Uuid::new_v4().to_string(),
            contents: pack(lines, hours, SNAPSHOT_BYTES),
        };
        store.frozen = Some(frozen.clone());
        Ok(frozen)
    }

    pub fn frozen(&self, id: &str) -> Option<Frozen> {
        self.store()
            .ok()?
            .frozen
            .as_ref()
            .filter(|frozen| frozen.id == id)
            .cloned()
    }

    pub fn release(&self, id: &str) {
        if let Ok(mut store) = self.store() {
            if store.frozen.as_ref().is_some_and(|frozen| frozen.id == id) {
                store.invalidate_snapshot();
            }
        }
    }

    pub fn freeze_body(
        &self,
        snapshot_id: &str,
        request_id: &str,
        build: impl FnOnce(&str) -> Result<String, &'static str>,
    ) -> Result<String, &'static str> {
        let mut store = self.store().map_err(|_| "localStorage")?;
        let snapshot = store
            .frozen
            .as_ref()
            .filter(|frozen| frozen.id == snapshot_id)
            .ok_or("expiredSnapshot")?;
        if let Some((_, body)) = store.pending.as_ref().filter(|(id, _)| id == request_id) {
            return Ok(body.clone());
        }
        let body = build(&snapshot.contents)?;
        store.pending = Some((request_id.to_owned(), body.clone()));
        Ok(body)
    }

    pub fn save(&self, id: &str, path: &Path) -> io::Result<bool> {
        let store = self.store()?;
        let Some(frozen) = store.frozen.as_ref().filter(|frozen| frozen.id == id) else {
            return Ok(false);
        };
        if let Some(parent) = path.parent().and_then(|parent| parent.canonicalize().ok()) {
            let inside = |root: &Path| {
                root.canonicalize()
                    .is_ok_and(|root| parent.starts_with(root))
            };
            if inside(&store.root) || self.shared.admission_path.parent().is_some_and(inside) {
                return Err(io::Error::other(
                    "cannot export into private diagnostics storage",
                ));
            }
        }
        storage::atomic_write(path, frozen.contents.as_bytes())?;
        Ok(true)
    }

    pub fn start_submission(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        self.shared.submission.try_lock().ok()
    }

    pub fn cooldown(&self) -> io::Result<i64> {
        let _store = self.store()?;
        Ok(self
            .shared
            .admission(Utc::now().timestamp_millis())?
            .retry_until)
    }

    pub fn quota_key(&self, request_id: &str) -> io::Result<String> {
        let _store = self.store()?;
        let now = Utc::now().timestamp_millis();
        let mut admission = self.shared.admission(now)?;
        if let Some(key) = admission.quota_key {
            if key == request_id {
                return Err(io::Error::other("independent diagnostic IDs required"));
            }
            return Ok(key);
        }
        let key = Uuid::new_v4().to_string();
        admission.quota_key = Some(key.clone());
        admission.quota_expires_at = now + QUOTA_LIFETIME_MS;
        self.shared.write_admission(&admission)?;
        Ok(key)
    }

    pub fn set_cooldown(&self, seconds: u32) -> io::Result<()> {
        let _store = self.store()?;
        let now = Utc::now().timestamp_millis();
        let mut admission = self.shared.admission(now)?;
        admission.retry_until = admission.retry_until.max(now + i64::from(seconds) * 1000);
        self.shared.write_admission(&admission)
    }
}

impl Shared {
    fn admission(&self, now: i64) -> io::Result<Admission> {
        let mut text = Vec::new();
        match File::open(&self.admission_path) {
            Ok(file) => file.take(1025).read_to_end(&mut text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Admission::default())
            }
            Err(error) => return Err(error),
        };
        let mut admission: Admission = serde_json::from_slice(&text).unwrap_or_default();
        let expired = admission.quota_key.as_deref().is_some_and(|key| {
            !uuid_v4(key)
                || admission.quota_expires_at <= now
                || admission.quota_expires_at > now + QUOTA_LIFETIME_MS
        });
        if expired {
            admission.quota_key = None;
            admission.quota_expires_at = 0;
        }
        if admission.retry_until <= now {
            let had_cooldown = admission.retry_until != 0;
            admission.retry_until = 0;
            if expired || had_cooldown {
                if admission.quota_key.is_some() {
                    self.write_admission(&admission)?;
                } else {
                    delete(&self.admission_path)?;
                }
            }
        } else if expired {
            self.write_admission(&admission)?;
        }
        Ok(admission)
    }

    fn write_admission(&self, admission: &Admission) -> io::Result<()> {
        storage::atomic_write_private(&self.admission_path, &serde_json::to_vec(admission)?)
    }
}

struct LogFile {
    path: PathBuf,
    day: NaiveDate,
    size: usize,
}

impl Store {
    fn invalidate_snapshot(&mut self) {
        self.pending = None;
        self.frozen = None;
    }

    fn files(&self) -> io::Result<Vec<LogFile>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some((date, number)) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".jsonl")?.split_once('_'))
            else {
                continue;
            };
            if number.len() != 8
                || !number.bytes().all(|byte| byte.is_ascii_digit())
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            if let Ok(day) = NaiveDate::parse_from_str(date, "%Y-%m-%d") {
                files.push(LogFile {
                    path: entry.path(),
                    day,
                    size: entry.metadata()?.len().min((STORE_BYTES + 1) as u64) as usize,
                });
            }
        }
        files.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(files)
    }

    fn remove(&mut self, path: &Path) -> io::Result<()> {
        delete(path)?;
        if self.active.as_deref() == Some(path) {
            self.active = None;
        }
        Ok(())
    }

    fn prune(&mut self, now: DateTime<Utc>, incoming: usize) -> io::Result<usize> {
        clean_temps(&self.root)?;
        let cutoff = now - chrono::Duration::seconds(RETENTION_SECONDS);
        let day = cutoff.date_naive();
        let mut live = Vec::new();
        let mut total = 0usize;
        for mut file in self.files()? {
            if file.day < day
                || file.day
                    > now
                        .date_naive()
                        .checked_add_days(Days::new(1))
                        .unwrap_or(now.date_naive())
                || file.size > FILE_BYTES
            {
                self.remove(&file.path)?;
                continue;
            }
            if file.day == day {
                let retained: Vec<_> = read_lines(&file.path)?
                    .into_iter()
                    .filter(|line| line.time >= cutoff)
                    .collect();
                if retained.is_empty() {
                    self.remove(&file.path)?;
                    continue;
                }
                let json = retained
                    .into_iter()
                    .map(|line| line.json + "\n")
                    .collect::<String>();
                if json.len() != file.size {
                    storage::atomic_write_private(&file.path, json.as_bytes())?;
                    file.size = json.len();
                }
            }
            total = total.saturating_add(file.size);
            live.push(file);
        }
        for file in live {
            if total.saturating_add(incoming) <= STORE_BYTES {
                break;
            }
            self.remove(&file.path)?;
            total -= file.size;
        }
        Ok(total)
    }

    fn append(&mut self, line: Line, now: DateTime<Utc>) -> io::Result<()> {
        if line.time < now - chrono::Duration::seconds(RETENTION_SECONDS) {
            return Ok(());
        }
        let bytes = (line.json + "\n").into_bytes();
        self.prune(now, bytes.len())?;
        let day = line.time.date_naive();
        let prefix = format!("{day}_");
        fs::create_dir_all(&self.root)?;
        let active = self.active.take().filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
                && fs::metadata(path)
                    .is_ok_and(|meta| meta.len() + bytes.len() as u64 <= FILE_BYTES as u64)
        });
        let (path, mut file) = if let Some(path) = active {
            let file = OpenOptions::new().append(true).open(&path)?;
            (path, file)
        } else {
            let next = self
                .files()?
                .into_iter()
                .rev()
                .find(|file| file.day == day)
                .and_then(|file| {
                    file.path
                        .file_stem()?
                        .to_str()?
                        .split_once('_')?
                        .1
                        .parse::<u32>()
                        .ok()
                })
                .map_or(0, |number| number + 1);
            let path = self.root.join(format!("{prefix}{next:08}.jsonl"));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let file = options.open(&path)?;
            (path, file)
        };
        // 写入中途中断时，旧文件的尾行在读取时被跳过，下一次另开文件。
        file.write_all(&bytes)?;
        self.active = Some(path);
        Ok(())
    }
}

fn delete(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn clean_temps(root: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut failure = None;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let is_temp = name
            .to_str()
            .and_then(|name| name.strip_prefix(".lumatile-"))
            .and_then(|name| name.strip_suffix(".tmp"))
            .is_some_and(|id| {
                !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
            });
        if is_temp && entry.file_type()?.is_file() {
            if let Err(error) = delete(&entry.path()) {
                failure = Some(error);
            }
        }
    }
    failure.map_or(Ok(()), Err)
}

fn read_lines(path: &Path) -> io::Result<Vec<Line>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(FILE_BYTES as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes
        .split_inclusive(|byte| *byte == b'\n')
        .filter_map(|line| Line::read(line.strip_suffix(b"\n")?))
        .collect())
}

fn pack(mut lines: Vec<Line>, hours: u32, max_bytes: usize) -> String {
    lines.sort_by_key(|line| line.time);
    let prefix = format!(r#"{{"schemaVersion":1,"rangeHours":{hours},"truncated":"#);
    let mut remaining = max_bytes - prefix.len() - r#"false,"events":[]}"#.len();
    let important = lines
        .iter()
        .filter(|line| line.important)
        .map(|line| line.trace.as_str())
        .collect::<HashSet<_>>();
    let mut chosen = vec![false; lines.len()];
    let mut count = 0;
    for class in 0..3 {
        for (index, line) in lines.iter().enumerate().rev() {
            let priority = if line.important {
                0
            } else if important.contains(line.trace.as_str()) {
                1
            } else {
                2
            };
            let size = line.json.len() + usize::from(count != 0);
            if class == priority && size <= remaining && count < MAX_EVENTS {
                remaining -= size;
                chosen[index] = true;
                count += 1;
            }
        }
    }
    let mut json = format!("{prefix}{},\"events\":[", count != lines.len());
    for (index, line) in lines
        .into_iter()
        .zip(chosen)
        .filter_map(|(line, keep)| keep.then_some(line))
        .enumerate()
    {
        if index != 0 {
            json.push(',');
        }
        json.push_str(&line.json);
    }
    json.push_str("]}");
    json
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str =
        include_str!("../../../../packages/contracts/fixtures/diagnostics-v1.json");

    #[test]
    fn credit_capture_never_records_warnings_or_confuses_partial_with_success() {
        let dir = tempfile::tempdir().unwrap();
        let log = Diagnostics::open(dir.path(), dir.path());
        let op = Operation::new(log.clone(), Uuid::new_v4().to_string(), Module::Credits);
        let started = Instant::now() - std::time::Duration::from_millis(42);
        for channel in [Channel::Api, Channel::Webview] {
            op.credit_capture(channel, &serde_json::json!({"warnings":["private-example"]}), started);
            op.credit_capture(channel, &serde_json::json!({"warnings":[]}), started);
        }
        let packed = log.freeze(24).unwrap().contents;
        assert!(!packed.contains("private-example"));
        let snapshot: Value = serde_json::from_str(&packed).unwrap();
        let events = snapshot["events"].as_array().unwrap();
        assert_eq!(events.len(), 8);
        for channel in ["api", "webview"] {
            for stage in ["query", "collect"] {
                let matching: Vec<_> = events.iter().filter(|event| event["channel"] == channel && event["stage"] == stage).collect();
                assert_eq!(matching[0]["event"], "partial");
                assert_eq!(matching[0]["errorCode"], "invalid_response");
                assert_eq!(matching[1]["event"], "succeeded");
                assert!(matching[1]["errorCode"].is_null());
                assert!(matching.iter().all(|event| event["durationMs"].as_u64().unwrap() >= 42));
            }
        }
        if let Some(earlier) = started.checked_sub(std::time::Duration::from_secs(86_401)) {
            assert_eq!(duration_ms(earlier), 86_400_000);
        }
    }

    #[test]
    fn rejects_sensitive_fields_and_packs_in_time_order() {
        let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
        let input = fixture["events"].as_array().unwrap();
        let mut unsafe_event = input[0].clone();
        unsafe_event["studentName"] = "合成隐私值".into();
        assert!(Line::read(unsafe_event.to_string().as_bytes()).is_none());
        let lines: Vec<_> = input
            .iter()
            .rev()
            .map(|value| Line::read(value.to_string().as_bytes()).unwrap())
            .collect();
        let full = pack(lines, 24, SNAPSHOT_BYTES);
        assert_eq!(
            serde_json::from_str::<Value>(&full).unwrap()["events"],
            fixture["events"].clone()
        );
        let mut lines: Vec<_> = input
            .iter()
            .map(|value| Line::read(value.to_string().as_bytes()).unwrap())
            .collect();
        let mut recent = input[0].clone();
        recent["traceId"] = Uuid::new_v4().to_string().into();
        recent["timestamp"] = "2026-12-31T08:00:03Z".into();
        lines.push(Line::read(recent.to_string().as_bytes()).unwrap());
        let limited: Value = serde_json::from_str(&pack(lines, 24, full.len())).unwrap();
        assert_eq!(limited["truncated"], true);
        assert_eq!(limited["events"], fixture["events"]);
    }

    #[test]
    fn expires_before_cutoff_and_skips_corrupt_and_partial_lines() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = Store {
            root: temp.path().into(),
            active: None,
            frozen: None,
            pending: None,
        };
        let now = "2027-01-07T08:00:01Z".parse::<DateTime<Utc>>().unwrap();
        let value: Value = serde_json::from_str(FIXTURE).unwrap();
        let lines: Vec<_> = value["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::to_string)
            .collect();
        let file = temp.path().join("2026-12-31_00000000.jsonl");
        fs::write(
            &file,
            format!("{}\n{{bad}}\n{}\n{}", lines[0], lines[2], lines[3]),
        )
        .unwrap();
        fs::write(temp.path().join("2026-12-30_00000000.jsonl"), b"{}\n").unwrap();
        store.prune(now, 0).unwrap();
        assert_eq!(store.files().unwrap().len(), 1);
        assert_eq!(read_lines(&file).unwrap().len(), 1);
    }

    #[test]
    fn clears_snapshots_without_touching_export_or_another_channel() {
        let temp = tempfile::tempdir().unwrap();
        let stable = temp.path().join("stable");
        let debug = temp.path().join("debug");
        let diagnostics = Diagnostics::open(&stable, &stable);
        let other = Diagnostics::open(&debug, &debug);
        let snapshot = diagnostics.freeze(24).unwrap();
        let other_snapshot = other.freeze(24).unwrap();
        let export = temp.path().join("export.json");
        assert!(diagnostics.save(&snapshot.id, &export).unwrap());
        diagnostics.set_enabled(false).unwrap();
        assert_eq!(diagnostics.clear().unwrap().bytes, Some(0));
        assert!(!diagnostics.settings().unwrap().enabled);
        assert!(!diagnostics.save(&snapshot.id, &export).unwrap());
        assert_eq!(fs::read_to_string(export).unwrap(), snapshot.contents);
        assert!(other.frozen(&other_snapshot.id).is_some());
    }

    #[test]
    fn concurrent_producers_cannot_restore_an_old_generation() {
        let temp = tempfile::tempdir().unwrap();
        let diagnostics = Diagnostics::open(temp.path(), temp.path());
        let before_clear = diagnostics.shared.state.load(Ordering::Acquire);
        diagnostics.clear().unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let logger = diagnostics.clone();
                scope.spawn(move || {
                    let record = Record::new(
                        Uuid::new_v4().to_string(),
                        Module::Schedule,
                        Stage::Query,
                        Outcome::Started,
                    );
                    let line = Line::encode(record, Utc::now()).unwrap();
                    logger.queue.send(Job::Append(before_clear, line)).unwrap();
                });
            }
        });
        let snapshot = diagnostics.freeze(24).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&snapshot.contents).unwrap()["events"],
            serde_json::json!([])
        );
    }

    #[test]
    fn disk_failure_isolated_and_rotation_keeps_limits() {
        let temp = tempfile::tempdir().unwrap();
        let blocked = temp.path().join("diagnostics-v1");
        fs::write(&blocked, b"blocked").unwrap();
        let diagnostics = Diagnostics::open(temp.path(), temp.path());
        let event = || {
            Record::new(
                Uuid::new_v4().to_string(),
                Module::App,
                Stage::Startup,
                Outcome::Started,
            )
        };
        diagnostics.record(event());
        assert!(diagnostics.freeze(1).is_err());
        let disabled = diagnostics.set_enabled(false).unwrap();
        assert!(!disabled.enabled);
        assert!(disabled.bytes.is_none());
        fs::remove_file(&blocked).unwrap();
        fs::create_dir(&blocked).unwrap();
        let now = Utc::now();
        let mut store = Store {
            root: blocked,
            active: None,
            frozen: None,
            pending: None,
        };
        for index in 0..5 {
            let path = store
                .root
                .join(format!("{}_{index:08}.jsonl", now.date_naive()));
            File::create(&path)
                .unwrap()
                .set_len(FILE_BYTES as u64)
                .unwrap();
            store.active = Some(path);
        }
        store
            .append(Line::encode(event(), now).unwrap(), now)
            .unwrap();
        let files = store.files().unwrap();
        assert_eq!(files.len(), 5);
        assert!(files.iter().all(|file| file.size <= FILE_BYTES));
        assert!(files.iter().map(|file| file.size).sum::<usize>() <= STORE_BYTES);
    }

    #[test]
    fn removes_only_diagnostic_temporary_files_and_preserves_admission_on_clear() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("diagnostics-v1");
        fs::create_dir(&root).unwrap();
        let orphan = root.join(".lumatile-123AbC.tmp");
        let unrelated = root.join("keep.tmp");
        fs::write(&orphan, b"synthetic snapshot").unwrap();
        fs::write(&unrelated, b"unrelated").unwrap();
        let diagnostics = Diagnostics::open(temp.path(), temp.path());
        diagnostics.freeze(24).unwrap();
        assert!(!orphan.exists());
        fs::write(&orphan, b"synthetic snapshot").unwrap();
        let request = Uuid::new_v4().to_string();
        let quota = diagnostics.quota_key(&request).unwrap();
        diagnostics.set_cooldown(60).unwrap();
        assert!(diagnostics.cooldown().unwrap() > Utc::now().timestamp_millis());
        diagnostics.clear().unwrap();
        assert!(!orphan.exists());
        assert!(unrelated.exists());
        assert_eq!(diagnostics.quota_key(&request).unwrap(), quota);
        assert!(diagnostics.cooldown().unwrap() > Utc::now().timestamp_millis());
    }

    #[test]
    fn keeps_the_exact_retry_bytes_only_while_the_snapshot_is_current() {
        let temp = tempfile::tempdir().unwrap();
        let diagnostics = Diagnostics::open(temp.path(), temp.path());
        let frozen = diagnostics.freeze(24).unwrap();
        let first = diagnostics
            .freeze_body(&frozen.id, "first", |_| Ok("冻结".into()))
            .unwrap();
        let retry = diagnostics
            .freeze_body(&frozen.id, "first", |_| panic!("must not rebuild"))
            .unwrap();
        assert_eq!(first.as_bytes(), retry.as_bytes());
        let edited = diagnostics
            .freeze_body(&frozen.id, "second", |_| Ok("修改".into()))
            .unwrap();
        assert_ne!(first, edited);
        diagnostics.release(&frozen.id);
        assert_eq!(
            diagnostics.freeze_body(&frozen.id, "second", |_| panic!("released")),
            Err("expiredSnapshot")
        );
    }
}
