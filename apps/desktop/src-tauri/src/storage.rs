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
const ACADEMIC_PROGRESS_FILE: &str = "academic_progress_v2.json";
const ACADEMIC_PROGRESS_PURPOSE: &str = "academic-progress-v2";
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

/// 裁剪旧版学分成绩快照，仅保留学分统计必需的 20 个字段，移除学号、姓名、班级等个人身份字段。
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

fn json_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.trim_start_matches('\u{feff}').trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn json_credit(value: Option<&Value>) -> f64 {
    let parsed = match value {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if !trimmed.is_empty()
                && trimmed
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'.')
            {
                trimmed.parse::<f64>().ok()
            } else {
                None
            }
        }
        _ => None,
    };
    match parsed {
        Some(v) if v.is_finite() && v >= 0.0 => (v * 100.0).round() / 100.0,
        _ => 0.0,
    }
}

fn json_opt_credit(value: Option<&Value>) -> Option<f64> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| (v * 100.0).round() / 100.0),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .map(|v| (v * 100.0).round() / 100.0)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn json_opt_u64(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn sanitize_progress_course(value: &Value) -> Option<Value> {
    let obj = value.as_object()?;
    let code = json_text(obj.get("code"));
    let name = json_text(obj.get("name"));
    if code.is_empty() && name.is_empty() {
        return None;
    }
    let mut clean = Map::new();
    clean.insert("code".into(), Value::String(code.clone()));
    clean.insert(
        "name".into(),
        Value::String(if name.is_empty() { code } else { name }),
    );
    clean.insert("credit".into(), serde_json::json!(json_credit(obj.get("credit"))));
    for field in [
        "hours",
        "statusCode",
        "score",
        "maxScore",
        "makeupScore",
        "retakeScore",
        "gradePoint",
        "termYear",
        "termSemester",
        "nature",
        "category",
        "groupName",
        "inPlan",
        "suggestedYear",
        "suggestedSemester",
    ] {
        clean.insert(field.into(), Value::String(json_text(obj.get(field))));
    }
    Some(Value::Object(clean))
}

fn sanitize_innovation_item(value: &Value) -> Option<Value> {
    let obj = value.as_object()?;
    let code = json_text(obj.get("code"));
    let name = json_text(obj.get("name"));
    if code.is_empty() && name.is_empty() {
        return None;
    }
    let mut clean = Map::new();
    clean.insert("code".into(), Value::String(code.clone()));
    clean.insert(
        "name".into(),
        Value::String(if name.is_empty() { code } else { name }),
    );
    clean.insert("credit".into(), serde_json::json!(json_credit(obj.get("credit"))));
    for field in [
        "statusCode",
        "score",
        "termYear",
        "termSemester",
        "category",
        "note",
    ] {
        clean.insert(field.into(), Value::String(json_text(obj.get(field))));
    }
    Some(Value::Object(clean))
}

/// 二次结构校验与白名单脱敏（v2 学业进度快照）：剥离原始 HTML 与一切个人身份字段。
pub fn sanitize_academic_progress_capture(value: &Value) -> Result<Value, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "学业进度数据格式无效".to_string())?;
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(2) {
        return Err("不支持的学业进度数据版本".into());
    }
    let raw_nodes = obj
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| "培养方案树缺失".to_string())?;
    if raw_nodes.is_empty() {
        return Err("培养方案树为空".into());
    }

    let mut seen_ids = std::collections::HashSet::new();
    let mut nodes = Vec::with_capacity(raw_nodes.len());
    for entry in raw_nodes {
        let Some(node) = entry.as_object() else {
            continue;
        };
        let id = json_text(node.get("id"));
        if id.is_empty() || id == "qtkcxfyq" || id == "cxcyqkxfyq" || !seen_ids.insert(id.clone())
        {
            continue;
        }
        let parent_raw = json_text(node.get("parentId"));
        let parent_id = if parent_raw.is_empty()
            || parent_raw == id
            || parent_raw == "qtkcxfyq"
            || parent_raw == "cxcyqkxfyq"
        {
            Value::Null
        } else {
            Value::String(parent_raw)
        };
        let label = {
            let text = json_text(node.get("label"));
            if text.is_empty() {
                "未命名模块".into()
            } else {
                text
            }
        };
        let mut groups = Vec::new();
        if let Some(raw_groups) = node.get("courseGroups").and_then(Value::as_array) {
            for item in raw_groups {
                let text = json_text(Some(item));
                if !text.is_empty() && !groups.contains(&text) {
                    groups.push(text);
                }
            }
        }
        let courses = node
            .get("courses")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(sanitize_progress_course).collect())
            .unwrap_or_else(Vec::new);
        let mut clean_node = Map::new();
        clean_node.insert("id".into(), Value::String(id));
        clean_node.insert("parentId".into(), parent_id);
        clean_node.insert("label".into(), Value::String(label));
        clean_node.insert("relationCode".into(), Value::String(json_text(node.get("relationCode"))));
        clean_node.insert("courseAttr".into(), Value::String(json_text(node.get("courseAttr"))));
        clean_node.insert("isLeaf".into(), Value::Bool(node.get("isLeaf").and_then(Value::as_bool).unwrap_or(false)));
        clean_node.insert(
            "requiredCredits".into(),
            json_opt_credit(node.get("requiredCredits"))
                .map(|v| serde_json::json!(v))
                .unwrap_or(Value::Null),
        );
        clean_node.insert(
            "earnedCredits".into(),
            json_opt_credit(node.get("earnedCredits"))
                .map(|v| serde_json::json!(v))
                .unwrap_or(Value::Null),
        );
        clean_node.insert(
            "passedFlag".into(),
            node.get("passedFlag")
                .and_then(Value::as_bool)
                .map(Value::Bool)
                .unwrap_or(Value::Null),
        );
        clean_node.insert(
            "courseGroups".into(),
            Value::Array(groups.into_iter().map(Value::String).collect()),
        );
        clean_node.insert("courses".into(), Value::Array(courses));
        nodes.push(Value::Object(clean_node));
    }
    if nodes.is_empty() {
        return Err("未解析到有效的培养方案节点".into());
    }
    // 清理指向未知/外部容器节点（如 ul<xh_id>start）的悬空 parentId，防止学号标识落盘。
    for node in &mut nodes {
        if let Some(obj) = node.as_object_mut() {
            let dangling = obj
                .get("parentId")
                .and_then(Value::as_str)
                .is_some_and(|pid| !seen_ids.contains(pid));
            if dangling {
                obj.insert("parentId".into(), Value::Null);
            }
        }
    }
    // 校验 parentId 不存在循环引用，防止坏快照落盘后每次打开页面静默失败。
    let parent_map: std::collections::HashMap<String, Option<String>> = nodes
        .iter()
        .filter_map(|value| {
            let id = value.get("id")?.as_str()?.to_string();
            let parent = value
                .get("parentId")
                .and_then(Value::as_str)
                .map(str::to_string);
            Some((id, parent))
        })
        .collect();
    let mut visit_state: std::collections::HashMap<String, u8> = std::collections::HashMap::new();
    for id in parent_map.keys() {
        let mut cursor = Some(id.as_str());
        let mut path_ids = Vec::new();
        while let Some(curr) = cursor {
            match visit_state.get(curr).copied() {
                Some(2) => break,
                Some(1) => return Err("培养方案树存在循环父子关系".into()),
                _ => {
                    visit_state.insert(curr.to_string(), 1);
                    path_ids.push(curr.to_string());
                    cursor = parent_map
                        .get(curr)
                        .and_then(|p| p.as_deref())
                        .filter(|p| parent_map.contains_key(*p));
                }
            }
        }
        for done in path_ids {
            visit_state.insert(done, 2);
        }
    }

    let outside_courses = obj
        .get("outsideCourses")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(sanitize_progress_course).collect())
        .unwrap_or_else(Vec::new);
    let innovation_items = obj
        .get("innovationItems")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(sanitize_innovation_item).collect())
        .unwrap_or_else(Vec::new);
    let mut warnings = Vec::new();
    if let Some(raw_warnings) = obj.get("warnings").and_then(Value::as_array) {
        for item in raw_warnings {
            let text = json_text(Some(item));
            if !text.is_empty() && !warnings.contains(&text) {
                warnings.push(text);
            }
        }
    }

    let mut clean = Map::new();
    clean.insert("schemaVersion".into(), Value::Number(2.into()));
    clean.insert("generatedAt".into(), Value::String(json_text(obj.get("generatedAt"))));
    clean.insert("capturedAt".into(), Value::String(json_text(obj.get("capturedAt"))));
    if let Some(summary) = obj.get("summaryCounts").and_then(Value::as_object) {
        let mut clean_summary = Map::new();
        for field in [
            "planTotal",
            "planPassed",
            "planFailed",
            "planUntaken",
            "planInProgress",
            "outsidePassed",
            "outsideFailed",
        ] {
            if let Some(n) = json_opt_u64(summary.get(field)) {
                clean_summary.insert(field.into(), Value::Number(n.into()));
            }
        }
        if !clean_summary.is_empty() {
            clean.insert("summaryCounts".into(), Value::Object(clean_summary));
        }
    }
    clean.insert("nodes".into(), Value::Array(nodes));
    clean.insert("outsideCourses".into(), Value::Array(outside_courses));
    clean.insert("innovationItems".into(), Value::Array(innovation_items));
    clean.insert(
        "warnings".into(),
        Value::Array(warnings.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(clean))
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

    pub fn migrate_legacy_snapshots(&self) {
        // 启动时静默加密遗留的明文快照并剥离 grades_snapshot 中的个人身份字段。
        let _ = load_encrypted_json(
            &self.crypto,
            &self.directory.join("plan_snapshot.json"),
            "credit-plan-snapshot",
            require_object,
        );
        let _ = load_encrypted_json(
            &self.crypto,
            &self.directory.join("grades_snapshot.json"),
            "credit-grades-snapshot",
            |value| {
                let raw: Vec<Map<String, Value>> = serde_json::from_value(value)?;
                Ok(sanitize_grade_items(&raw))
            },
        );
    }

    pub fn progress_snapshot_path(&self) -> PathBuf {
        self.directory.join(ACADEMIC_PROGRESS_FILE)
    }

    pub fn progress_snapshot(&self) -> io::Result<Option<Value>> {
        let path = self.progress_snapshot_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        // v2 快照为全新文件，拒绝未加密明文篡改并自动备份损坏文件。
        if !CryptoBox::is_encrypted(&bytes) {
            backup_broken(&path)?;
            return Ok(None);
        }
        let Ok(plaintext) = self.crypto.decrypt(ACADEMIC_PROGRESS_PURPOSE, &bytes) else {
            backup_broken(&path)?;
            return Ok(None);
        };
        let Ok(parsed) = serde_json::from_slice::<Value>(&plaintext) else {
            backup_broken(&path)?;
            return Ok(None);
        };
        match sanitize_academic_progress_capture(&parsed) {
            Ok(clean) => Ok(Some(clean)),
            Err(_) => {
                backup_broken(&path)?;
                Ok(None)
            }
        }
    }

    pub fn save_progress_snapshot(&self, capture: &Value) -> io::Result<Value> {
        let sanitized = sanitize_academic_progress_capture(capture)
            .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
        atomic_encrypted_json(
            &self.crypto,
            &self.progress_snapshot_path(),
            ACADEMIC_PROGRESS_PURPOSE,
            &sanitized,
        )?;
        Ok(sanitized)
    }

    pub fn clear_progress_snapshot(&self) -> io::Result<()> {
        for name in [
            ACADEMIC_PROGRESS_FILE,
            "plan_snapshot.json",
            "grades_snapshot.json",
        ] {
            match fs::remove_file(self.directory.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        // 一并清理同前缀的 .broken / .broken.* 备份文件，确保清除彻底。
        if let Ok(entries) = fs::read_dir(&self.directory) {
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let name = file_name.to_string_lossy();
                let is_backup = [
                    ACADEMIC_PROGRESS_FILE,
                    "plan_snapshot.json",
                    "grades_snapshot.json",
                ]
                .iter()
                .any(|base| {
                    name.strip_prefix(base)
                        .is_some_and(|rest| rest == ".broken" || rest.starts_with(".broken."))
                });
                if is_backup {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(())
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
        Self::open_notifying(paths, |_, _| {})
    }

    pub fn open_notifying(paths: &AppPaths, mut interrupted: impl FnMut(String, String)) -> io::Result<Self> {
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
        let recovered = {
            let mut statement = transaction.prepare(
                "UPDATE tasks SET status = 'interrupted', error_message = '上次运行异常中断', finished_at = ?1
                 WHERE status = 'running' RETURNING id, tool_id",
            ).map_err(io::Error::other)?;
            let rows = statement.query_map([timestamp()], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(io::Error::other)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(io::Error::other)?
        };
        transaction.commit().map_err(io::Error::other)?;
        for (id, tool) in recovered {
            interrupted(id, tool);
        }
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
    fn academic_progress_v2_encrypts_strips_pii_backs_up_corruption_and_migrates_legacy() {
        let root = TempDir::new().unwrap();
        let paths = paths(&root);
        let crypto = CryptoBox::for_test(&paths.config_dir, "student.qlu.toolbox.debug");
        let store = CreditRulesStore::new(&paths, crypto);

        // 旧明文快照迁移与 PII 剥离
        let plan_path = store.directory.join("plan_snapshot.json");
        let plan = json!({"plan": null, "course_map": {}, "items": [{"kcmc": "合成通识课"}]});
        atomic_json(&plan_path, &plan).unwrap();
        let grades_path = store.directory.join("grades_snapshot.json");
        let raw_item = json!({
            "kch": "C001", "kcmc": "合成艺术鉴赏", "xf": "2", "cj": "92",
            "xh": "2024000001", "xm": "测试姓名", "bj": "计科2401", "jgmc": "计算机学院"
        });
        atomic_json(&grades_path, &vec![raw_item]).unwrap();
        store.migrate_legacy_snapshots();
        assert!(CryptoBox::is_encrypted(&fs::read(&plan_path).unwrap()));
        let encrypted_grades = fs::read(&grades_path).unwrap();
        assert!(CryptoBox::is_encrypted(&encrypted_grades));
        assert!(!String::from_utf8_lossy(&encrypted_grades).contains("2024000001"));

        // v2 快照保存、校验、去敏与加密
        let capture = json!({
            "schemaVersion": 2,
            "generatedAt": "2026-12-29 10:00",
            "capturedAt": "2026-12-29T02:00:00Z",
            "html": "<html>SECRET_HTML_SHOULD_DROP</html>",
            "xh_id": "SECRET_XH_ID",
            "summaryCounts": {"planTotal": 8, "planPassed": 5, "extra": 99},
            "nodes": [{
                "id": "ROOT",
                "parentId": null,
                "label": "主修",
                "relationCode": "1",
                "courseAttr": "",
                "isLeaf": false,
                "requiredCredits": 10,
                "earnedCredits": 6,
                "passedFlag": false,
                "courseGroups": ["人文社科类", "人文社科类"],
                "xh": "2024000001",
                "courses": [{
                    "code": "G001", "name": "合成课程", "credit": "2", "statusCode": "4",
                    "score": "88", "xh": "2024000001", "xm": "测试姓名", "bjmc": "软件2401"
                }]
            }],
            "outsideCourses": [],
            "innovationItems": [],
            "warnings": ["提示A", "提示A"]
        });
        let sanitized = store.save_progress_snapshot(&capture).unwrap();
        assert!(sanitized.get("html").is_none());
        assert!(sanitized.get("xh_id").is_none());
        assert!(sanitized["summaryCounts"].get("extra").is_none());
        assert_eq!(sanitized["nodes"][0]["courseGroups"], json!(["人文社科类"]));
        assert!(sanitized["nodes"][0]["courses"][0].get("xm").is_none());
        assert!(sanitized["nodes"][0]["courses"][0].get("bjmc").is_none());
        assert_eq!(sanitized["warnings"], json!(["提示A"]));

        let disk_path = store.progress_snapshot_path();
        let disk_bytes = fs::read(&disk_path).unwrap();
        assert!(CryptoBox::is_encrypted(&disk_bytes));
        let disk_text = String::from_utf8_lossy(&disk_bytes);
        for forbidden in ["SECRET_HTML", "SECRET_XH_ID", "2024000001", "测试姓名", "合成课程"] {
            assert!(!disk_text.contains(forbidden), "{forbidden}");
        }
        assert_eq!(store.progress_snapshot().unwrap(), Some(sanitized));

        // 损坏密文自动备份并安全回退 None
        let mut corrupted = disk_bytes.clone();
        let last = corrupted.len() - 1;
        corrupted[last] ^= 0xff;
        fs::write(&disk_path, &corrupted).unwrap();
        assert_eq!(store.progress_snapshot().unwrap(), None);
        assert_eq!(fs::read(disk_path.with_extension("json.broken")).unwrap(), corrupted);

        // 明文篡改文件拒绝直接读取并自动备份
        fs::write(&disk_path, br#"{"schemaVersion":2,"nodes":[{"id":"R","label":"x"}]}"#).unwrap();
        assert_eq!(store.progress_snapshot().unwrap(), None);

        // 拒绝旧版 schemaVersion 与循环 parentId
        assert!(store.save_progress_snapshot(&json!({"schemaVersion": 1, "nodes": []})).is_err());
        assert!(store.save_progress_snapshot(&json!({
            "schemaVersion": 2,
            "nodes": [
                {"id": "A", "parentId": "B", "label": "A"},
                {"id": "B", "parentId": "A", "label": "B"}
            ]
        })).is_err());

        // 悬空 parentId（如 ul<xh_id>start 容器 ID）会被强制归零为 null 且不得落盘
        let dangling = store
            .save_progress_snapshot(&json!({
                "schemaVersion": 2,
                "nodes": [
                    {"id": "ROOT1", "parentId": "2024000001start", "label": "主修"}
                ]
            }))
            .unwrap();
        assert_eq!(dangling["nodes"][0]["parentId"], Value::Null);
        assert!(!dangling.to_string().contains("2024000001start"));

        // 清除快照同时移除遗留快照与 .broken 备份文件
        store.save_progress_snapshot(&capture).unwrap();
        store.clear_progress_snapshot().unwrap();
        assert!(!disk_path.exists());
        assert!(!disk_path.with_extension("json.broken").exists());
        assert!(!plan_path.exists());
        assert!(!grades_path.exists());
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
