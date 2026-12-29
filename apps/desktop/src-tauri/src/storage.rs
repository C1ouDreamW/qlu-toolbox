use crate::{
    crypto::CryptoBox,
    identity::{AppPaths, BuildInfo},
};
use chrono::{Local, SecondsFormat, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const MAX_SCHEDULE_BYTES: usize = 2 * 1024 * 1024;
const CREDIT_DEFAULTS: &str =
    include_str!("../../../../packages/academic-core/src/credit-defaults.json");
const ALLOWED_GRADE_FIELDS: &[&str] = &[
    "kch",
    "kcbh",
    "kcmc",
    "xf",
    "cj",
    "zcjmc",
    "xmcj",
    "cjsfzf",
    "kclbmc",
    "kcflmc",
    "kcbdlbmc",
    "kcxzmc",
    "kclb",
    "kcfl",
    "kcxz",
    "kclbdm",
    "xnm",
    "xnmmc",
    "xqm",
    "xqmmc",
];

pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic(path, bytes, false)
}

pub fn atomic_write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic(path, bytes, true)
}

fn write_atomic(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".lumatile-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = private;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

pub fn atomic_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    atomic_write(path, &serde_json::to_vec_pretty(value)?)
}

pub fn atomic_encrypted_json(
    crypto: &CryptoBox,
    path: &Path,
    purpose: &str,
    value: &impl Serialize,
) -> io::Result<()> {
    let plaintext = zeroize::Zeroizing::new(serde_json::to_vec(value)?);
    let encrypted = crypto.encrypt(purpose, &plaintext)?;
    atomic_write_private(path, &encrypted)
}

pub fn backup_broken(path: &Path) -> io::Result<()> {
    let mut filename = path.as_os_str().to_owned();
    filename.push(".broken");
    let original = PathBuf::from(&filename);
    if original.try_exists()? {
        filename.push(format!(".{}", Uuid::new_v4()));
    }
    fs::rename(path, PathBuf::from(filename))
}

pub fn load_json<T>(
    path: &Path,
    decode: impl FnOnce(Value) -> serde_json::Result<T>,
) -> io::Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match serde_json::from_slice(&bytes).and_then(decode) {
        Ok(value) => Ok(Some(value)),
        Err(_) => {
            backup_broken(path)?;
            Ok(None)
        }
    }
}

pub fn load_encrypted_json<T: Serialize>(
    crypto: &CryptoBox,
    path: &Path,
    purpose: &str,
    decode: impl FnOnce(Value) -> serde_json::Result<T>,
) -> io::Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if CryptoBox::is_encrypted(&bytes) {
        let Ok(plaintext) = crypto.decrypt(purpose, &bytes) else {
            backup_broken(path)?;
            return Ok(None);
        };
        return match serde_json::from_slice(&plaintext).and_then(decode) {
            Ok(value) => Ok(Some(value)),
            Err(_) => {
                backup_broken(path)?;
                Ok(None)
            }
        };
    }
    // 平滑迁移旧版明文 JSON（兼容可选 UTF-8 BOM）。
    let trimmed = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let looks_json = trimmed
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| matches!(byte, b'{' | b'['));
    if !looks_json {
        backup_broken(path)?;
        return Ok(None);
    }
    match serde_json::from_slice(trimmed).and_then(decode) {
        Ok(value) => {
            atomic_encrypted_json(crypto, path, purpose, &value)?;
            Ok(Some(value))
        }
        Err(_) => {
            backup_broken(path)?;
            Ok(None)
        }
    }
}

/// 裁剪学分成绩快照，仅保留学分统计必需的 20 个字段，移除学号、姓名、班级等个人身份字段。
pub fn sanitize_grade_items(items: &[Map<String, Value>]) -> Vec<Map<String, Value>> {
    items
        .iter()
        .map(|item| {
            let mut clean = Map::new();
            for &field in ALLOWED_GRADE_FIELDS {
                if let Some(value) = item.get(field) {
                    clean.insert(field.to_string(), value.clone());
                }
            }
            clean
        })
        .collect()
}

fn default_school_fetch_channel() -> String {
    "auto".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub schema_version: u32,
    pub welcome_accepted: bool,
    pub default_output_dir: String,
    pub keep_login_state: bool,
    #[serde(default = "default_school_fetch_channel")]
    pub school_fetch_channel: String,
    pub theme: String,
    pub check_updates: bool,
    pub anonymous_stats: bool,
    pub start_page: String,
}

impl Settings {
    fn normalized(mut self, defaults: &Self) -> Self {
        if self.default_output_dir.is_empty() {
            self.default_output_dir
                .clone_from(&defaults.default_output_dir);
        }
        if !matches!(self.school_fetch_channel.as_str(), "auto" | "webview") {
            self.school_fetch_channel = "auto".into();
        }
        if !matches!(self.theme.as_str(), "light" | "dark" | "system") {
            self.theme = "light".into();
        }
        if !matches!(self.start_page.as_str(), "home" | "schedule" | "last") {
            self.start_page = "home".into();
        }
        self
    }

    fn merge(&self, patch: Map<String, Value>) -> serde_json::Result<Self> {
        let mut fields: Map<String, Value> = serde_json::from_value(serde_json::to_value(self)?)?;
        for (key, value) in patch {
            if let Some(field) = fields.get_mut(&key) {
                *field = value;
            }
        }
        serde_json::from_value(Value::Object(fields))
    }
}

pub struct SettingsStore {
    pub path: PathBuf,
    defaults: Settings,
}

impl SettingsStore {
    pub fn new(paths: &AppPaths, info: &BuildInfo) -> Self {
        let downloads = dirs::download_dir()
            .filter(|path| path.is_dir())
            .or_else(dirs::home_dir);
        Self {
            path: paths.config_dir.join("settings.json"),
            defaults: Settings {
                schema_version: 1,
                welcome_accepted: false,
                keep_login_state: true,
                school_fetch_channel: "auto".into(),
                theme: "light".into(),
                default_output_dir: downloads
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                check_updates: info.updates_enabled,
                anonymous_stats: info.telemetry_enabled,
                start_page: "home".into(),
            },
        }
    }

    pub fn load(&self) -> io::Result<Settings> {
        let settings = load_json(&self.path, |value| {
            self.defaults.merge(serde_json::from_value(value)?)
        })?;
        Ok(settings
            .unwrap_or_else(|| self.defaults.clone())
            .normalized(&self.defaults))
    }

    pub fn save(&self, patch: Map<String, Value>) -> io::Result<Settings> {
        let settings = self.load()?.merge(patch)?.normalized(&self.defaults);
        atomic_json(&self.path, &settings)?;
        Ok(settings)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRecord {
    pub id: String,
    pub name: String,
    pub payload: String,
    pub updated_at: String,
    pub is_active: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScheduleFile {
    schema_version: u32,
    schedules: Vec<ScheduleRecord>,
}

pub struct ScheduleStore {
    pub path: PathBuf,
    crypto: CryptoBox,
}

impl ScheduleStore {
    pub fn new(paths: &AppPaths, crypto: CryptoBox) -> Self {
        Self {
            path: paths.data_dir.join("schedules.json"),
            crypto,
        }
    }

    pub fn list(&self) -> io::Result<Vec<ScheduleRecord>> {
        let file = load_encrypted_json(&self.crypto, &self.path, "schedules", |document| {
            let file: ScheduleFile = serde_json::from_value(document)?;
            if file.schema_version != 1 || file.schedules.iter().any(|row| row.id.is_empty()) {
                return Err(serde::de::Error::custom("课表存储结构无效"));
            }
            Ok(file)
        })?;
        let mut rows = file.map(|file| file.schedules).unwrap_or_default();
        rows.sort_by(|a, b| {
            b.is_active
                .cmp(&a.is_active)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        Ok(rows)
    }

    pub fn save(
        &self,
        id: &str,
        name: &str,
        payload: String,
        make_active: bool,
    ) -> io::Result<ScheduleRecord> {
        let id = schedule_id(id)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(invalid("课表名称不能为空"));
        }
        if payload.len() > MAX_SCHEDULE_BYTES {
            return Err(invalid("课表内容超过 2 MB 限制"));
        }
        let document: Value =
            serde_json::from_str(&payload).map_err(|_| invalid("课表内容不是有效的 JSON"))?;
        if document.get("schemaVersion").and_then(Value::as_u64) != Some(1)
            || !document.get("courses").is_some_and(Value::is_array)
        {
            return Err(invalid("课表格式不受支持"));
        }
        let mut schedules = self.list()?;
        schedules.retain(|record| record.id != id);
        if make_active {
            for row in &mut schedules {
                row.is_active = false;
            }
        }
        let row = ScheduleRecord {
            id: id.into(),
            name: name.chars().take(120).collect(),
            payload,
            updated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false),
            is_active: make_active || schedules.is_empty(),
        };
        schedules.push(row.clone());
        self.write(schedules)?;
        Ok(row)
    }

    pub fn activate(&self, id: &str) -> io::Result<bool> {
        let id = schedule_id(id)?;
        let mut schedules = self.list()?;
        if !schedules.iter().any(|record| record.id == id) {
            return Err(invalid("课表不存在"));
        }
        for row in &mut schedules {
            row.is_active = row.id == id;
        }
        self.write(schedules)?;
        Ok(true)
    }

    pub fn delete(&self, id: &str) -> io::Result<bool> {
        let id = schedule_id(id)?;
        let mut schedules = self.list()?;
        let previous_count = schedules.len();
        schedules.retain(|record| record.id != id);
        if schedules.len() == previous_count {
            return Err(invalid("课表不存在"));
        }
        if !schedules.is_empty() && !schedules.iter().any(|row| row.is_active) {
            schedules[0].is_active = true;
        }
        self.write(schedules)?;
        Ok(true)
    }

    fn write(&self, schedules: Vec<ScheduleRecord>) -> io::Result<()> {
        atomic_encrypted_json(
            &self.crypto,
            &self.path,
            "schedules",
            &ScheduleFile {
                schema_version: 1,
                schedules,
            },
        )
    }
}

fn schedule_id(id: &str) -> io::Result<&str> {
    let id = id.trim();
    if id.is_empty() {
        Err(invalid("课表编号不能为空"))
    } else {
        Ok(id)
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[derive(Clone)]
pub struct CreditRulesStore {
    pub directory: PathBuf,
    crypto: CryptoBox,
}

impl CreditRulesStore {
    pub fn new(paths: &AppPaths, crypto: CryptoBox) -> Self {
        Self {
            directory: paths.data_dir.join("credit-report"),
            crypto,
        }
    }

    pub fn load(&self) -> io::Result<Value> {
        let rules = load_json(&self.directory.join("rules.json"), require_object)?;
        Ok(rules.unwrap_or_else(|| {
            serde_json::from_str(CREDIT_DEFAULTS).expect("嵌入的默认学分规则应为 JSON")
        }))
    }

    pub fn save(&self, rules: Value) -> io::Result<Value> {
        let rules = require_object(rules)?;
        atomic_json(&self.directory.join("rules.json"), &rules)?;
        Ok(rules)
    }

    pub fn reset(&self) -> io::Result<Value> {
        match fs::remove_file(self.directory.join("rules.json")) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.load()
    }

    pub fn plan_draft(&self) -> io::Result<Option<Value>> {
        load_encrypted_json(
            &self.crypto,
            &self.directory.join("plan_snapshot.json"),
            "credit-plan-snapshot",
            require_object,
        )
    }

    pub fn save_plan_snapshot(&self, snapshot: &Value) -> io::Result<()> {
        atomic_encrypted_json(
            &self.crypto,
            &self.directory.join("plan_snapshot.json"),
            "credit-plan-snapshot",
            snapshot,
        )
    }

    pub fn save_grades_snapshot(&self, items: &[Map<String, Value>]) -> io::Result<Vec<Map<String, Value>>> {
        let sanitized = sanitize_grade_items(items);
        atomic_encrypted_json(
            &self.crypto,
            &self.directory.join("grades_snapshot.json"),
            "credit-grades-snapshot",
            &sanitized,
        )?;
        Ok(sanitized)
    }

    pub fn grades_snapshot(&self) -> io::Result<Option<Vec<Map<String, Value>>>> {
        load_encrypted_json(
            &self.crypto,
            &self.directory.join("grades_snapshot.json"),
            "credit-grades-snapshot",
            |value| {
                let raw: Vec<Map<String, Value>> = serde_json::from_value(value)?;
                Ok(sanitize_grade_items(&raw))
            },
        )
    }
}

fn require_object(value: Value) -> serde_json::Result<Value> {
    if value.is_object() {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("JSON 对象格式无效"))
    }
}

#[derive(Debug, Serialize)]
pub struct TaskRecord {
    pub id: String,
    pub tool_id: String,
    pub tool_name: String,
    pub tool_version: String,
    pub status: String,
    pub summary: String,
    pub result_path: String,
    pub error_message: String,
    pub created_at: String,
    pub started_at: String,
    pub finished_at: String,
}

#[derive(Clone, Copy, Debug)]
pub enum TaskEnd {
    Success,
    Failed,
    Cancelled,
    Interrupted,
}

impl TaskEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }
}

#[derive(Clone)]
pub struct TaskStore {
    pub path: PathBuf,
}

impl TaskStore {
    pub fn open(paths: &AppPaths) -> io::Result<Self> {
        fs::create_dir_all(&paths.data_dir)?;
        let store = Self {
            path: paths.data_dir.join("tasks.sqlite3"),
        };
        let mut connection = store.connect().map_err(io::Error::other)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;
        transaction
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                tool_id TEXT NOT NULL,
                tool_name TEXT NOT NULL,
                tool_version TEXT NOT NULL,
                status TEXT NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                result_path TEXT NOT NULL DEFAULT '',
                error_message TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                started_at TEXT NOT NULL DEFAULT '',
                finished_at TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX IF NOT EXISTS idx_tasks_created_at ON tasks(created_at DESC);",
            )
            .map_err(io::Error::other)?;
        transaction.execute(
            "UPDATE tasks SET status = 'interrupted', error_message = '上次运行异常中断', finished_at = ?1 WHERE status = 'running'",
            [timestamp()],
        ).map_err(io::Error::other)?;
        transaction.commit().map_err(io::Error::other)?;
        Ok(store)
    }

    fn connect(&self) -> rusqlite::Result<Connection> {
        let connection = Connection::open(&self.path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        Ok(connection)
    }

    pub fn create(
        &self,
        tool_id: &str,
        tool_name: &str,
        tool_version: &str,
        summary: &str,
    ) -> rusqlite::Result<String> {
        let id = Uuid::new_v4().to_string();
        self.connect()?.execute(
            "INSERT INTO tasks (id, tool_id, tool_name, tool_version, status, summary, created_at, started_at)
            VALUES (?1, ?2, ?3, ?4, 'running', ?5, ?6, ?6)",
            params![id, tool_id, tool_name, tool_version, summary, timestamp()],
        )?;
        Ok(id)
    }

    pub fn finish(
        &self,
        id: &str,
        status: TaskEnd,
        result_path: &str,
        message: &str,
    ) -> rusqlite::Result<bool> {
        let changed = self.connect()?.execute(
            "UPDATE tasks SET status = ?1, result_path = ?2, error_message = ?3, finished_at = ?4
            WHERE id = ?5 AND status = 'running'",
            params![status.as_str(), result_path, message, timestamp(), id],
        )?;
        Ok(changed == 1)
    }

    pub fn list(&self, limit: u32) -> rusqlite::Result<Vec<TaskRecord>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT id, tool_id, tool_name, tool_version, status, summary, result_path, error_message, created_at, started_at, finished_at
            FROM tasks ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit], |row| {
            Ok(TaskRecord {
                id: row.get(0)?,
                tool_id: row.get(1)?,
                tool_name: row.get(2)?,
                tool_version: row.get(3)?,
                status: row.get(4)?,
                summary: row.get(5)?,
                result_path: row.get(6)?,
                error_message: row.get(7)?,
                created_at: row.get(8)?,
                started_at: row.get(9)?,
                finished_at: row.get(10)?,
            })
        })?;
        rows.collect()
    }

    pub fn clear(&self) -> rusqlite::Result<()> {
        self.connect()?
            .execute("DELETE FROM tasks WHERE status != 'running'", [])?;
        Ok(())
    }
}

fn timestamp() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    fn paths(root: &TempDir) -> AppPaths {
        AppPaths::from_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            "LumaTile-Stable",
        )
    }

    #[test]
    fn legacy_settings_keep_user_choices_and_drop_retired_browser_field() {
        let root = TempDir::new().unwrap();
        let paths = paths(&root);
        let path = paths.config_dir.join("settings.json");
        atomic_write(&path, br#"{"schema_version":1,"preferred_browser":"edge","theme":"dark","keep_login_state":false}"#).unwrap();
        let store = SettingsStore {
            path: path.clone(),
            defaults: Settings {
                schema_version: 1,
                welcome_accepted: false,
                default_output_dir: "/synthetic".into(),
                theme: "light".into(),
                keep_login_state: true,
                school_fetch_channel: "auto".into(),
                check_updates: true,
                anonymous_stats: true,
                start_page: "home".into(),
            },
        };
        let loaded = store.load().unwrap();
        assert_eq!(loaded.theme, "dark");
        assert!(!loaded.keep_login_state);
        assert_eq!(loaded.school_fetch_channel, "auto");
        assert_eq!(loaded.default_output_dir, "/synthetic");
        let saved = store
            .save(
                serde_json::from_value(
                    json!({"welcome_accepted": true, "school_fetch_channel": "webview"}),
                )
                .unwrap(),
            )
            .unwrap();
        assert!(saved.welcome_accepted);
        assert!(!saved.keep_login_state);
        assert_eq!(saved.school_fetch_channel, "webview");
        let normalized = store
            .save(serde_json::from_value(json!({"school_fetch_channel": "invalid"})).unwrap())
            .unwrap();
        assert_eq!(normalized.school_fetch_channel, "auto");
        assert!(!fs::read_to_string(&path)
            .unwrap()
            .contains("preferred_browser"));
        assert_eq!(fs::read_dir(&paths.config_dir).unwrap().count(), 1);
        fs::write(&path, b"broken").unwrap();
        assert_eq!(store.load().unwrap().theme, "light");
        assert_eq!(
            fs::read(paths.config_dir.join("settings.json.broken")).unwrap(),
            b"broken"
        );
        fs::write(&path, b"second broken file").unwrap();
        assert_eq!(store.load().unwrap().theme, "light");
        assert_eq!(
            fs::read(paths.config_dir.join("settings.json.broken")).unwrap(),
            b"broken"
        );
        assert_eq!(fs::read_dir(&paths.config_dir).unwrap().count(), 2);
    }

    #[test]
    fn legacy_schedules_migrate_to_encrypted_format_and_backup_corrupted_ciphertext() {
        let root = TempDir::new().unwrap();
        let paths = paths(&root);
        let crypto = CryptoBox::for_test(&paths.config_dir, "student.qlu.toolbox.debug");
        let store = ScheduleStore::new(&paths, crypto.clone());
        let payload = r#"{"schemaVersion":1,"courses":[{"name":"合成高数"}]}"#;
        atomic_json(
            &store.path,
            &json!({
                "schemaVersion": 1, "schedules": [{
                    "id": "old", "name": "旧课表", "updatedAt": "2026-06-20T12:11:10+00:00",
                    "payload": payload, "isActive": true,
                }],
            }),
        )
        .unwrap();
        assert!(!CryptoBox::is_encrypted(&fs::read(&store.path).unwrap()));
        assert_eq!(store.list().unwrap()[0].payload, payload);
        let migrated_bytes = fs::read(&store.path).unwrap();
        assert!(CryptoBox::is_encrypted(&migrated_bytes));
        assert!(!String::from_utf8_lossy(&migrated_bytes).contains("合成高数"));

        store.save("new", "新课表", payload.into(), true).unwrap();
        assert_eq!(store.list().unwrap()[0].id, "new");
        let saved_bytes = fs::read(&store.path).unwrap();
        assert!(CryptoBox::is_encrypted(&saved_bytes));
        assert!(!String::from_utf8_lossy(&saved_bytes).contains("新课表"));
        store.activate("old").unwrap();
        store.delete("old").unwrap();
        assert!(store.list().unwrap()[0].is_active);
        assert!(store.save("bad", "无效", "{}".into(), true).is_err());

        let mut corrupted = fs::read(&store.path).unwrap();
        let last = corrupted.len() - 1;
        corrupted[last] ^= 0xff;
        fs::write(&store.path, &corrupted).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert_eq!(
            fs::read(store.path.with_extension("json.broken")).unwrap(),
            corrupted
        );

        fs::write(&store.path, b"[]").unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn legacy_credit_rules_stay_plain_while_snapshots_encrypt_and_strip_pii() {
        let root = TempDir::new().unwrap();
        let paths = paths(&root);
        let crypto = CryptoBox::for_test(&paths.config_dir, "student.qlu.toolbox.debug");
        let store = CreditRulesStore::new(&paths, crypto);
        let path = store.directory.join("rules.json");
        let sample = json!({"schema_version": 1, "art_major": true, "total_required": 11.5});
        atomic_json(&path, &sample).unwrap();
        assert_eq!(store.load().unwrap(), sample);

        let plan_path = store.directory.join("plan_snapshot.json");
        let plan = json!({"plan": null, "course_map": {}, "items": [{"kcmc": "合成通识课"}]});
        atomic_json(&plan_path, &plan).unwrap();
        assert_eq!(store.plan_draft().unwrap(), Some(plan.clone()));
        let plan_bytes = fs::read(&plan_path).unwrap();
        assert!(CryptoBox::is_encrypted(&plan_bytes));
        assert!(!String::from_utf8_lossy(&plan_bytes).contains("合成通识课"));

        let grades_path = store.directory.join("grades_snapshot.json");
        let raw_item: Map<String, Value> = serde_json::from_value(json!({
            "kch": "C001", "kcbh": "CB001", "kcmc": "合成艺术鉴赏", "xf": "2",
            "cj": "92", "zcjmc": "92", "xmcj": "92", "cjsfzf": "否",
            "kclbmc": "公选", "kcflmc": "人文", "kcbdlbmc": "通识", "kcxzmc": "通识选修",
            "kclb": "G", "kcfl": "R", "kcxz": "X", "kclbdm": "10",
            "xnm": "2025", "xnmmc": "2025-2026", "xqm": "3", "xqmmc": "1",
            "xh": "2024000001", "xm": "测试姓名", "bj": "计科2401", "jgmc": "计算机学院",
            "jg_id": "JG1", "njdm_id": "2024", "zyh_id": "ZY1"
        }))
        .unwrap();
        atomic_json(&grades_path, &vec![raw_item.clone()]).unwrap();
        let migrated_grades = store.grades_snapshot().unwrap().unwrap();
        assert_eq!(migrated_grades.len(), 1);
        assert_eq!(migrated_grades[0].len(), ALLOWED_GRADE_FIELDS.len());
        for forbidden in ["xh", "xm", "bj", "jgmc", "jg_id", "njdm_id", "zyh_id"] {
            assert!(!migrated_grades[0].contains_key(forbidden), "{forbidden}");
        }
        let encrypted_grades = fs::read(&grades_path).unwrap();
        assert!(CryptoBox::is_encrypted(&encrypted_grades));
        assert!(!String::from_utf8_lossy(&encrypted_grades).contains("2024000001"));
        assert!(!String::from_utf8_lossy(&encrypted_grades).contains("合成艺术鉴赏"));

        let saved_sanitized = store.save_grades_snapshot(&[raw_item]).unwrap();
        assert!(!saved_sanitized[0].contains_key("xh"));
        assert_eq!(saved_sanitized[0]["kcmc"], json!("合成艺术鉴赏"));

        store.save(json!({"art_major": false})).unwrap();
        assert!(!CryptoBox::is_encrypted(&fs::read(&path).unwrap()));
        fs::write(&path, b"{noop").unwrap();
        assert_eq!(store.load().unwrap()["art_major"], false);
        assert_eq!(
            fs::read(path.with_extension("json.broken")).unwrap(),
            b"{noop"
        );
        assert_eq!(store.plan_draft().unwrap(), Some(plan));
    }

    #[test]
    fn startup_recovers_old_running_tasks_and_final_status_cannot_be_overwritten() {
        let root = TempDir::new().unwrap();
        let paths = paths(&root);
        let store = TaskStore::open(&paths).unwrap();
        let connection = Connection::open(&store.path).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, tool_id, tool_name, tool_version, status, summary, created_at, started_at)
            VALUES ('legacy', 'schedule-import', '旧课表', '1.0.0', 'running', '旧记录', '2026-06-20T12:00:00+08:00', '2026-06-20T12:00:00+08:00')",
            [],
        ).unwrap();
        drop(connection);
        let store = TaskStore::open(&paths).unwrap();
        let rows = store.list(10).unwrap();
        assert_eq!(rows[0].status, "interrupted");
        assert_eq!(rows[0].summary, "旧记录");
        assert!(!rows[0].finished_at.is_empty());
        let cancelled = store.create("grade", "成绩", "1.0.0", "合成任务").unwrap();
        assert!(store
            .finish(&cancelled, TaskEnd::Cancelled, "", "")
            .unwrap());
        assert!(!store
            .finish(&cancelled, TaskEnd::Success, "should-not-write", "")
            .unwrap());
        let running = store.create("credit", "学分", "1.0.0", "").unwrap();
        store.clear().unwrap();
        let rows = store.list(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, running);
    }
}
