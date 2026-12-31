use crate::{
    crypto::CryptoBox,
    diagnostics::{duration_ms, Diagnostics, ErrorCode, Module, Outcome, Record, Stage},
    identity::{AppPaths, BuildInfo},
    network::NetworkIssue,
    school_window::{self, GradeOptions, Request, ScheduleOptions},
    session_vault::SessionVault,
    storage::{self, CreditRulesStore, ScheduleStore, SettingsStore, TaskStore},
    workbook,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Instant,
};
use tauri::{utils::config::Color, Manager, State, Theme, Url, WebviewWindow};

pub struct Desktop {
    pub paths: AppPaths,
    pub info: BuildInfo,
    pub diagnostics: Diagnostics,
    crypto: CryptoBox,
    vault: SessionVault,
    settings: SettingsStore,
    schedules: ScheduleStore,
    tasks: TaskStore,
    credit_rules: CreditRulesStore,
    rehearsal: bool,
}

impl Desktop {
    pub fn new(paths: AppPaths, info: BuildInfo, rehearsal: bool) -> io::Result<Self> {
        let crypto = CryptoBox::open(&paths, &info, rehearsal)?;
        let vault = SessionVault::new(&paths, crypto.clone());
        let settings = SettingsStore::new(&paths, &info);
        let schedules = ScheduleStore::new(&paths, crypto.clone());
        let diagnostics = Diagnostics::open(&paths.log_dir, &paths.data_dir);
        let tasks = TaskStore::open_notifying(&paths, |id, tool| {
            let module = match tool.as_str() {
                "grade-export" => Module::Grades,
                "schedule-import" => Module::Schedule,
                "credit-report" => Module::Credits,
                _ => return,
            };
            diagnostics.record(Record::new(id, module, None, Outcome::Interrupted));
        })?;
        let credit_rules = CreditRulesStore::new(&paths, crypto.clone());
        if !rehearsal {
            let keep_login = settings.load().map(|s| s.keep_login_state).unwrap_or(false);
            let _ = vault.set_enabled(keep_login);
            // 主动迁移旧版明文课表与遗留学分快照。
            let _ = schedules.list();
            credit_rules.migrate_legacy_snapshots();
        }
        Ok(Self {
            paths,
            info,
            diagnostics,
            crypto,
            vault,
            settings,
            schedules,
            tasks,
            credit_rules,
            rehearsal,
        })
    }
}

type Response = Result<Value, String>;

fn read_workbook<T: Serialize>(
    diagnostics: &Diagnostics,
    module: Module,
    params: &Value,
    read: fn(&Path) -> io::Result<T>,
) -> Response {
    let started = Instant::now();
    let result = read(Path::new(string(params, "filePath")?));
    // 原生失败保留错误类型，成功则由 Vue 完成行解析后记录整个阶段。
    if let (Err(error), Some(trace)) = (&result, params["diagnosticTraceId"].as_str()) {
        let mut record = Record::new(trace, module, Stage::Parse, Outcome::Failed);
        record.duration_ms = Some(duration_ms(started));
        record.error_code = Some(match error.kind() {
            io::ErrorKind::InvalidData => ErrorCode::ParseFailed,
            io::ErrorKind::InvalidInput => ErrorCode::InvalidData,
            _ => ErrorCode::ReadFailed,
        });
        diagnostics.record(record);
    }
    response(result)
}

#[tauri::command]
pub fn desktop_invoke(
    window: WebviewWindow,
    state: State<Desktop>,
    method: &str,
    params: Value,
) -> Response {
    if window.label() != "main" {
        return Err("该窗口无权执行本地操作".into());
    }
    match method {
        "bootstrap" => {
            let metadata = "https://github.com/C1ouDreamW/qlu-toolbox";
            let data = json!({
                "version": state.info.version,
                "channel": match state.info.channel {
                    crate::identity::Channel::Debug => "debug",
                    crate::identity::Channel::Alpha => "alpha",
                    crate::identity::Channel::Stable => "stable",
                },
                "settings": state.settings.load().map_err(err)?,
                "schedules": state.schedules.list().map_err(err)?,
                "tasks": state.tasks.list(50).map_err(err)?,
                "paths": {
                    "settings": state.settings.path,
                    "schedules": state.schedules.path,
                    "tasks": state.tasks.path,
                    "logs": state.paths.log_dir,
                    "profiles": state.paths.profile_dir,
                    "data": state.paths.data_dir,
                },
                "metadata": {
                    "author": "C1ouDreamW", "email": "cloud_aaa@163.com", "github": "https://github.com/C1ouDreamW",
                    "repository": metadata, "issues": format!("{metadata}/issues"), "releases": format!("{metadata}/releases"),
                },
            });
            #[cfg(debug_assertions)]
            if std::env::args().any(|arg| arg == "--ui-rehearsal") {
                eprintln!("Tauri 主窗口已读取本地测试数据");
            }
            Ok(data)
        }
        "saveSettings" => {
            let settings = state.settings.save(parse(params)?).map_err(err)?;
            if !state.rehearsal {
                state
                    .vault
                    .set_enabled(settings.keep_login_state)
                    .map_err(err)?;
                if !settings.keep_login_state {
                    let app_handle = window.app_handle().clone();
                    let profile_dir = state.paths.profile_dir.clone();
                    let vault_path = state.vault.path.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ =
                            school_window::clear_login(app_handle, profile_dir, vault_path).await;
                    });
                }
            }
            response(Ok::<_, io::Error>(settings))
        }
        "listSchedules" => response(state.schedules.list()),
        "saveSchedule" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Options {
                id: String,
                name: String,
                payload: String,
                make_active: bool,
            }
            let options: Options = parse(params)?;
            response(state.schedules.save(
                &options.id,
                &options.name,
                options.payload,
                options.make_active,
            ))
        }
        "activateSchedule" => response(state.schedules.activate(string(&params, "id")?)),
        "deleteSchedule" => response(state.schedules.delete(string(&params, "id")?)),
        "listTasks" => response(
            state
                .tasks
                .list(params["limit"].as_u64().unwrap_or(50).min(200) as u32),
        ),
        "clearTasks" => response(state.tasks.clear()),
        "parseScheduleSource" => read_workbook(&state.diagnostics, Module::Schedule, &params, workbook::read_schedule_file),
        "parseGradeWorkbook" => read_workbook(&state.diagnostics, Module::Gpa, &params, workbook::read_grade_file),
        "getCreditSnapshot" => response(state.credit_rules.progress_snapshot()),
        "clearCreditSnapshot" => {
            response(state.credit_rules.clear_progress_snapshot().map(|()| true))
        }
        "startGradeExport" | "startScheduleImport" | "startCreditReport" => {
            let requested_channel = params["channel"]
                .as_str()
                .filter(|v| matches!(*v, "auto" | "webview"))
                .map(str::to_owned);
            let request = match method {
                "startGradeExport" => {
                    let options: GradeOptions = parse(params)?;
                    if !options.output_dir.is_dir() {
                        return Err("保存位置不存在".into());
                    }
                    Request::Grade(options)
                }
                "startScheduleImport" => {
                    let options: ScheduleOptions = if params.is_null() {
                        ScheduleOptions::default()
                    } else {
                        parse(params)?
                    };
                    Request::Schedule(options)
                }
                _ => Request::Credit,
            };
            let settings = state.settings.load().map_err(err)?;
            let keep_login = settings.keep_login_state && !state.rehearsal;
            let channel = requested_channel
                .as_deref()
                .unwrap_or(settings.school_fetch_channel.as_str());
            let task_id = school_window::start_task(
                window.app_handle(),
                &state.paths,
                state.tasks.clone(),
                state.vault.clone(),
                state.crypto.clone(),
                request,
                keep_login,
                channel,
            )?;
            Ok(json!({"taskId": task_id}))
        }
        "gradeCommand" | "scheduleCommand" | "creditCommand" => {
            let event = match method {
                "gradeCommand" => "gradeExport",
                "scheduleCommand" => "scheduleImport",
                _ => "creditReport",
            };
            response(school_window::command(
                window.app_handle(),
                event,
                string(&params, "command")?,
            ))
        }
        "finishCreditAnalysis" => response(school_window::credit_analysis_finished(
            window.app_handle(),
            string(&params, "taskId")?,
            params["success"].as_bool().ok_or("统计终态无效")?,
        )),
        "windowAction" => {
            let result = match string(&params, "action")? {
                "minimize" => window.minimize(),
                "maximize" if window.is_maximized().map_err(err)? => window.unmaximize(),
                "maximize" => window.maximize(),
                "close" => window.close(),
                "drag" => window.start_dragging(),
                _ => return Err("不支持的窗口操作".into()),
            };
            response(result)
        }
        "syncTheme" => {
            let theme = match string(&params, "theme")? {
                "dark" => Some(Theme::Dark),
                "light" => Some(Theme::Light),
                "system" => None,
                _ => return Err("不支持的界面主题".into()),
            };
            window.app_handle().set_theme(theme);
            let dark = params["dark"].as_bool().unwrap_or(false);
            response(window.set_background_color(Some(if dark {
                Color(15, 20, 32, 255)
            } else {
                Color(243, 246, 251, 255)
            })))
        }
        "selectDirectory" => Ok(json!(dialog(&window, &params).pick_folder())),
        "selectFile" => {
            let mut dialog = dialog(&window, &params);
            if let Some(extensions) = params["extensions"].as_array() {
                let extensions: Vec<_> = extensions.iter().filter_map(Value::as_str).collect();
                if !extensions.is_empty() {
                    dialog = dialog.add_filter(
                        params["filterName"].as_str().unwrap_or("支持的文件"),
                        &extensions,
                    );
                }
            }
            Ok(json!(dialog.pick_file()))
        }
        "saveTextFile" => {
            let diagnostics_id = params["diagnosticSnapshotId"].as_str();
            if diagnostics_id.is_some_and(|id| state.diagnostics.frozen(id).is_none()) {
                return Ok(json!("expired"));
            }
            let mut dialog = dialog(&window, &params);
            if let Some(name) = params["defaultName"].as_str() {
                dialog = dialog.set_file_name(name);
            }
            let Some(path) = dialog.save_file() else {
                return Ok(if diagnostics_id.is_some() { json!("cancelled") } else { Value::Null });
            };
            if let Some(id) = diagnostics_id {
                return Ok(json!(if state.diagnostics.save(id, &path).map_err(err)? { "saved" } else { "expired" }));
            } else {
                storage::atomic_write(&path, string(&params, "contents")?.as_bytes()).map_err(err)?;
            }
            Ok(json!(path))
        }
        "openPath" => {
            let path = native_path(&params)?;
            Ok(json!(open::that_detached(path)
                .err()
                .map(err)
                .unwrap_or_default()))
        }
        "showItem" => response(reveal(&native_path(&params)?)),
        "copyText" => response(arboard::Clipboard::new().and_then(|mut clipboard| {
            clipboard.set_text(string(&params, "value").unwrap_or_default().to_owned())
        })),
        "openExternal" => response(open::that_detached(
            external_url(string(&params, "url")?)?.as_str(),
        )),
        "openDownloadPage" => response(open::that_detached(crate::network::download_page())),
        "readUiState" => {
            #[cfg(target_os = "macos")]
            if !school_window::mac_named_web_stores() {
                let data = storage::load_json(
                    &state.paths.config_dir.join("ui-state.json"),
                    serde_json::from_value::<serde_json::Map<String, Value>>,
                )
                .map_err(err)?;
                return Ok(json!(data.unwrap_or_default()));
            }
            Ok(Value::Null)
        }
        "writeUiState" => response(storage::atomic_json(
            &state.paths.config_dir.join("ui-state.json"),
            &parse::<serde_json::Map<String, Value>>(params)?,
        )),
        _ => Err("未知桌面操作".into()),
    }
}

#[tauri::command]
pub async fn desktop_diagnostics(
    window: WebviewWindow,
    state: State<'_, Desktop>,
    method: String,
    params: Value,
) -> Response {
    if window.label() != "main" {
        return Err("该窗口无权管理诊断".into());
    }
    let diagnostics = state.diagnostics.clone();
    if method == "recordDiagnostic" {
        // 不将可能包含拒绝字段的反序列化异常返回给日志调用方。
        let record = serde_json::from_value::<Record>(params)
            .map_err(|_| "诊断事件无效")?;
        diagnostics.record(record);
        return Ok(Value::Null);
    }
    tauri::async_runtime::spawn_blocking(move || match method.as_str() {
        "diagnosticSettings" => response(diagnostics.settings()),
        "diagnosticCooldown" => response(diagnostics.cooldown()),
        "setDiagnosticEnabled" => response(diagnostics.set_enabled(
            params["enabled"].as_bool().ok_or("诊断设置无效")?,
        )),
        "clearDiagnostics" => response(diagnostics.clear()),
        "freezeDiagnostics" => response(diagnostics.freeze(
            params["rangeHours"].as_u64().and_then(|hours| u32::try_from(hours).ok())
                .ok_or("诊断范围无效")?,
        )),
        "releaseDiagnostics" => {
            diagnostics.release(string(&params, "id")?);
            Ok(Value::Null)
        }
        _ => Err("未知诊断操作".into()),
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub async fn clear_school_login(
    window: WebviewWindow,
    state: State<'_, Desktop>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("该窗口无权执行本地操作".into());
    }
    if state.rehearsal {
        return Ok(());
    }
    school_window::clear_login(
        window.app_handle().clone(),
        state.paths.profile_dir.clone(),
        state.vault.path.clone(),
    )
    .await
}

#[tauri::command]
pub async fn desktop_network(
    window: WebviewWindow,
    state: State<'_, Desktop>,
    method: String,
    params: Value,
) -> Response {
    if window.label() != "main" {
        return Err("该窗口无权执行联网操作".into());
    }
    match method.as_str() {
        "checkUpdate" => {
            let trace = uuid::Uuid::new_v4().to_string();
            let started = Instant::now();
            let result = crate::network::check_update(&state.info, |issue| {
                let record = Record::new(&trace, Module::Update, Stage::Check, Outcome::Fallback);
                log_network_result(&state, record, Some(issue), started);
            }).await;
            let outcome = if result.is_ok() { Outcome::Succeeded } else { Outcome::Failed };
            let record = Record::new(trace, Module::Update, Stage::Check, outcome);
            log_network_result(&state, record, result.as_ref().err().map(|(_, issue)| *issue), started);
            response(result.map_err(|(message, _)| message))
        }
        "fetchAnnouncement" => crate::network::fetch_announcement(&state.info).await,
        "fetchRemoteConfig" => {
            let cache_only = params["cacheOnly"].as_bool().unwrap_or(false);
            let started = Instant::now();
            let result = crate::network::fetch_remote_config(
                &state.info,
                &state.paths.config_dir,
                params["force"].as_bool().unwrap_or(false),
                cache_only,
            )
            .await;
            if !cache_only {
                let stage = if !result.failed && result.issue.is_some() { Stage::Save } else { Stage::Refresh };
                let outcome = if result.issue.is_some() { Outcome::Failed } else { Outcome::Succeeded };
                let record = Record::new(uuid::Uuid::new_v4().to_string(), Module::Config, stage, outcome);
                log_network_result(&state, record, result.issue, started);
            }
            serde_json::to_value(result).map_err(err)
        }
        "sendStatsBeacon" => {
            let settings = state.settings.load().map_err(err)?;
            if settings.welcome_accepted && settings.anonymous_stats {
                return Ok(json!(
                    crate::network::send_stats(&state.info, &state.paths.config_dir).await
                ));
            }
            Ok(Value::Bool(false))
        }
        "submitFeedback" => crate::network::submit_feedback(&state.info, &params).await,
        "submitFeedbackWithDiagnostics" => {
            if state.rehearsal { return Ok(json!({ "ok": false, "code": "unavailable" })); }
            Ok(crate::network::submit_feedback_with_diagnostics(&state.info, &state.diagnostics, &params).await)
        }
        _ => Err("未知联网操作".into()),
    }
}

fn log_network_result(state: &Desktop, mut record: Record, issue: Option<NetworkIssue>, started: Instant) {
    if let Some(issue) = issue {
        record.error_code = Some(issue.code);
        record.http_status = issue.status.filter(|status| (100..=599).contains(status));
    }
    record.duration_ms = Some(duration_ms(started));
    state.diagnostics.record(record);
}

fn dialog(window: &WebviewWindow, params: &Value) -> rfd::FileDialog {
    let mut dialog = rfd::FileDialog::new()
        .set_parent(window)
        .set_title(params["title"].as_str().unwrap_or("选择文件"));
    if let Some(path) = params["defaultPath"].as_str() {
        let path = Path::new(path);
        if path.is_dir() {
            dialog = dialog.set_directory(path);
        }
    }
    dialog
}

fn native_path(params: &Value) -> Result<PathBuf, String> {
    let path = PathBuf::from(string(params, "target")?);
    if !path.is_absolute() {
        return Err("文件路径无效".into());
    }
    Ok(path)
}

fn reveal(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .spawn()?;

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        std::process::Command::new("explorer.exe")
            .raw_arg(explorer_select_arg(path)?)
            .spawn()?;
    }
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
fn explorer_select_arg(path: &Path) -> io::Result<std::ffi::OsString> {
    let path = path.as_os_str();
    if path
        .as_encoded_bytes()
        .iter()
        .any(|&byte| byte == b'"' || byte < b' ')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "文件路径包含无效字符",
        ));
    }
    // Explorer expects its /select, switch and quoted path to be adjacent.
    let mut arg = std::ffi::OsString::from("/select,\"");
    arg.push(path);
    arg.push("\"");
    Ok(arg)
}

#[cfg(test)]
#[test]
fn file_import_distinguishes_missing_and_damaged_workbooks_without_logging_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let diagnostics = Diagnostics::open(dir.path(), dir.path());
    let path = dir.path().join("private-example.xlsx");
    let trace = uuid::Uuid::new_v4().to_string();
    let params = json!({"filePath": path, "diagnosticTraceId": trace});
    assert!(read_workbook(&diagnostics, Module::Schedule, &params, workbook::read_schedule_file).is_err());
    fs::write(path, b"PK\x03\x04broken").unwrap();
    assert!(read_workbook(&diagnostics, Module::Gpa, &params, workbook::read_grade_file).is_err());
    diagnostics.record(Record::new(&trace, Module::Credits, None, Outcome::Interrupted));
    let packed = diagnostics.freeze(24).unwrap().contents;
    assert!(!packed.contains("private-example"));
    let snapshot: Value = serde_json::from_str(&packed).unwrap();
    let events = snapshot["events"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(|event| event["traceId"] == trace));
    assert_eq!(events[0]["errorCode"], "read_failed");
    assert_eq!(events[1]["errorCode"], "parse_failed");
    assert!(events[1]["durationMs"].is_u64());
    assert!(events[2].get("stage").is_none());
}

#[cfg(test)]
#[test]
fn explorer_selection_preserves_a_path_with_spaces_and_rejects_quotes() {
    let path = Path::new(r"C:\Users\My Name\Downloads\分项 成绩.xlsx");
    assert_eq!(
        explorer_select_arg(path).unwrap(),
        r#"/select,"C:\Users\My Name\Downloads\分项 成绩.xlsx""#
    );
    for invalid in ["C:\\test\".xlsx", "C:\\test\0.xlsx"] {
        assert_eq!(
            explorer_select_arg(Path::new(invalid)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

pub fn external_url(input: &str) -> Result<Url, String> {
    let url = Url::parse(input).map_err(|_| "无法识别该链接")?;
    if !matches!(url.scheme(), "https" | "mailto") {
        return Err("不允许打开此链接".into());
    }
    Ok(url)
}

pub fn clear_directory(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::create_dir_all(path)
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}
fn response<T: Serialize, E: std::fmt::Display>(value: Result<T, E>) -> Response {
    serde_json::to_value(value.map_err(err)?).map_err(err)
}
fn parse<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(err)
}
fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value[field]
        .as_str()
        .ok_or_else(|| format!("参数 {field} 无效"))
}
