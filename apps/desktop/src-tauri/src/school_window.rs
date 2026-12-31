#[cfg(target_os = "macos")]
mod macos;
mod transfer;
#[cfg(target_os = "macos")]
mod webkit_eval;
#[cfg(target_os = "windows")]
mod windows;

use crate::{
    crypto::CryptoBox,
    diagnostics::{write_error, Channel as DiagnosticChannel, ErrorCode, Module, Operation, Outcome as DiagnosticOutcome, Stage},
    identity::AppPaths,
    school_api::{self, ApiOutcome, CancelHandle},
    session_vault::{CookieJar, SessionVault},
    storage::{CreditRulesStore, TaskEnd, TaskStore},
    workbook::{self, MAX_WORKBOOK_BYTES},
};
use chrono::Local;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, Url, Window, WindowBuilder, WindowEvent};
use tempfile::TempDir;
use transfer::{school_origin, Gate, Message, PayloadKind};
use uuid::Uuid;
#[cfg(target_os = "windows")]
use wry::PageLoadEvent;
use wry::{NewWindowResponse, WebView, WebViewBuilder};

const LABEL: &str = "school-session";
const LOGIN_URL: &str = "https://jw.qlu.edu.cn/";
const SSO_ORIGIN: &str = "https://sso.qlu.edu.cn";
const SCHEDULE_PATH: &str = "/jwglxt/kbcx/xskbcx_cxXskbcxIndex.html";
const SCHEDULE_EXPORT_PATH: &str = "/jwglxt/kbcx/xskbcx_cxDcExcelXskb.html";
const SCORE_PATH: &str = "/jwglxt/cjcx/cjcx_cxDgXscj.html";
pub(crate) const GRADE_EXPORT_PATH: &str = "/jwglxt/cjcx/cjcx_dcXsKccjList.html";
const ACADEMIC_PROGRESS_PATH: &str = "/jwglxt/xsxy/xsxyqk_cxXsxyqkIndex.html";
const SCHEDULE_SCRIPT: &str = include_str!("../../../../packages/school-web/qlu-schedule-dom.js");
const SCHEDULE_EXPORT: &str =
    include_str!("../../../../packages/school-web/schedule-export-interceptor.js");
const GRADE_SCRIPT: &str = include_str!("../../../../packages/school-web/grade-export.js");
const CREDIT_SCRIPT: &str = include_str!("../../../../packages/school-web/credit-capture.js");
const TRANSPORT: &str = include_str!("school_window/transport.js");
const NETWORK_ERROR: &str = "访问教务超时，请检查校园网或学校 VPN 后重试";
type DownloadError = (ErrorCode, &'static str);
const DOWNLOAD_FAILED: DownloadError = (ErrorCode::NetworkUnavailable, "教务下载未完成");
const DOWNLOAD_SIZE_ERROR: DownloadError = (ErrorCode::InvalidData, "教务下载为空或超过 20 MB 限制");
pub(crate) const EXPORT_COLUMNS: [&str; 9] = [
    "kcmc@课程名称",
    "xnmmc@学年",
    "xqmmc@学期",
    "kkbmmc@开课学院",
    "kch@课程代码",
    "jxbmc@教学班",
    "xf@学分",
    "xmcj@成绩",
    "xmblmc@成绩分项",
];

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static PENDING_DROP: RefCell<Vec<(Uuid, WebView, Window)>> = const { RefCell::new(Vec::new()) };
}
static PENDING_DROP_COUNT: AtomicUsize = AtomicUsize::new(0);

fn flush_pending_drops() {
    let pending = PENDING_DROP.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    let removed = pending.len();
    if removed > 0 {
        PENDING_DROP_COUNT.fetch_sub(removed, Ordering::AcqRel);
    }
    for (_, view, window) in pending {
        drop(view);
        let _ = window.destroy();
    }
}

fn drop_pending_by_id(drop_id: Uuid) {
    if let Some((_, view, window)) = PENDING_DROP.with(|slot| {
        let mut list = slot.borrow_mut();
        list.iter()
            .position(|(item_id, _, _)| *item_id == drop_id)
            .map(|idx| list.remove(idx))
    }) {
        PENDING_DROP_COUNT.fetch_sub(1, Ordering::AcqRel);
        drop(view);
        let _ = window.destroy();
    }
}

enum ActiveTask {
    Api {
        task_id: String,
        event_name: &'static str,
        cancel: CancelHandle,
        analysis_started: Option<Instant>,
        task_store: TaskStore,
        credit_dir: PathBuf,
    },
    WebView {
        task_id: String,
        event_name: &'static str,
        module: Module,
        task_store: TaskStore,
    },
}

fn active_task() -> &'static Mutex<Option<ActiveTask>> {
    static SLOT: OnceLock<Mutex<Option<ActiveTask>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn release_active_task(task_id: &str) {
    if let Ok(mut guard) = active_task().lock() {
        if guard.as_ref().is_some_and(|task| match task {
            ActiveTask::Api { task_id: id, .. } | ActiveTask::WebView { task_id: id, .. } => {
                id == task_id
            }
        }) {
            guard.take();
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleOptions {
    pub academic_year: Option<String>,
    pub semester: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeOptions {
    pub academic_year: String,
    pub semester: String,
    pub output_dir: PathBuf,
}

#[derive(Clone)]
pub enum Request {
    Grade(GradeOptions),
    Schedule(ScheduleOptions),
    Credit,
}

impl Request {
    fn diagnostic_module(&self) -> Module {
        match self {
            Self::Grade(_) => Module::Grades,
            Self::Schedule(_) => Module::Schedule,
            Self::Credit => Module::Credits,
        }
    }

    fn metadata(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Grade(_) => ("grade-export", "分项成绩导出", "gradeExport"),
            Self::Schedule(_) => ("schedule-import", "导入教务课表", "scheduleImport"),
            Self::Credit => ("credit-report", "学分修读情况", "creditReport"),
        }
    }

    fn summary(&self) -> String {
        let (_, title, _) = self.metadata();
        match self {
            Self::Grade(options) => format!(
                "{} 第{}学期",
                options.academic_year,
                if options.semester == "3" { 1 } else { 2 }
            ),
            Self::Schedule(options) => match (&options.academic_year, &options.semester) {
                (Some(year), Some(sem)) => {
                    format!("{year} 第{}学期", if sem == "12" || sem == "2" { 2 } else { 1 })
                }
                _ => title.into(),
            },
            Self::Credit => title.into(),
        }
    }

    fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Grade(options) => {
                validate_academic_year(&options.academic_year)?;
                if !matches!(options.semester.as_str(), "3" | "12") {
                    return Err("学期无效");
                }
                if !options.output_dir.is_absolute() {
                    return Err("请选择有效的保存位置");
                }
            }
            Self::Schedule(options) => {
                if let (Some(year), Some(sem)) = (&options.academic_year, &options.semester) {
                    if !year.trim().is_empty() && !sem.trim().is_empty() {
                        validate_academic_year(year)?;
                        if !matches!(sem.as_str(), "3" | "12" | "1" | "2") {
                            return Err("学期无效");
                        }
                    }
                }
            }
            Self::Credit => {}
        }
        Ok(())
    }
}

fn validate_academic_year(academic_year: &str) -> Result<(), &'static str> {
    let (start, end) = academic_year.split_once('-').ok_or("学年格式无效")?;
    if start.len() != 4
        || !start
            .parse::<u32>()
            .is_ok_and(|year| (2000..=2100).contains(&year) && end == (year + 1).to_string())
    {
        return Err("学年无效");
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Login,
    Schedule,
    Grade,
    Credit,
}

impl Phase {
    fn page(self) -> Option<(&'static str, &'static str, &'static str)> {
        match self {
            Self::Login => None,
            Self::Schedule => Some((SCHEDULE_PATH, "N253508", "schedule")),
            Self::Grade => Some((SCORE_PATH, "N305005", "gradeFile")),
            Self::Credit => Some((ACADEMIC_PROGRESS_PATH, "N105515", "academicProgress")),
        }
    }

    fn accepts(self, kind: PayloadKind) -> bool {
        matches!(
            (self, kind),
            (
                Self::Schedule,
                PayloadKind::ScheduleDom | PayloadKind::ScheduleFile
            ) | (Self::Grade, PayloadKind::GradeFile)
                | (Self::Credit, PayloadKind::AcademicProgress)
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WebViewMode {
    /// 仅作为快速接口通道获取登录态使用；登录成功后立刻回采 Cookie、关闭窗口并自动切回纯接口。
    LoginForApi,
    /// 完整浏览器兜底/手动通道。
    FullWorkflow,
}

struct Session {
    view: WebView,
    #[cfg(target_os = "macos")]
    navigation: objc2::rc::Retained<macos::NavigationHandler>,
    window: Window,
    request: Request,
    mode: WebViewMode,
    phase: Phase,
    phase_started: Instant,
    gate: Gate,
    task_id: String,
    session_id: Uuid,
    last_page: Option<Url>,
    native_download: Option<(Uuid, PathBuf, PayloadKind)>,
    temp: TempDir,
    paths: AppPaths,
    crypto: CryptoBox,
    task_store: TaskStore,
    credit_store: CreditRulesStore,
    vault: SessionVault,
    vault_epoch: u64,
    keep_login: bool,
    awaiting_credit_analysis: bool,
    grade_attempt: usize,
}

enum NativeEvent {
    #[cfg(target_os = "macos")]
    CookiesReady(Uuid),
    #[cfg(target_os = "windows")]
    Page(String),
    #[cfg(target_os = "macos")]
    MacPage(String, u64),
    Message(String, String),
    NativeDownload(Result<(), DownloadError>),
    #[cfg(target_os = "macos")]
    NetworkFailure,
    #[cfg(target_os = "macos")]
    ScriptFailure(Uuid, u64),
    Closed,
    Timeout(Uuid),
}

fn emit_task_event(app: &AppHandle, event_name: &'static str, task_id: &str, mut event: Value) {
    let _ = app.emit_to(
        tauri::EventTarget::webview_window("main"),
        event_name,
        json!({"taskId": task_id, "event": event}),
    );
    #[cfg(debug_assertions)]
    if std::env::args().any(|arg| arg == "--school-rehearsal") {
        if let Some(task_type) = event["type"].as_str() {
            eprintln!(
                "{event_name}：{task_type} {}",
                event["message"].as_str().unwrap_or_default()
            );
        }
    }
    let _ = &mut event;
}

pub fn start_task(
    app: &AppHandle,
    paths: &AppPaths,
    tasks: TaskStore,
    vault: SessionVault,
    crypto: CryptoBox,
    request: Request,
    keep: bool,
    preferred_channel: &str,
) -> Result<String, String> {
    request.validate()?;
    let (tool_id, title, event_name) = request.metadata();
    let summary = request.summary();

    let task_id = {
        let mut slot = active_task()
            .lock()
            .map_err(|_| "任务调度状态异常".to_string())?;
        let window_blocks = app.get_window(LABEL).is_some()
            && PENDING_DROP_COUNT.load(Ordering::Acquire) == 0;
        if slot.is_some() || window_blocks {
            return Err("已有教务任务正在运行".into());
        }
        let id = tasks
            .create(tool_id, title, "1.0.0", &summary)
            .map_err(|e| e.to_string())?;
        *slot = Some(ActiveTask::WebView {
            task_id: id.clone(),
            event_name,
            module: request.diagnostic_module(),
            task_store: tasks.clone(),
        });
        id
    };

    if preferred_channel == "webview" {
        if let Err(error) = start_webview_with_task(
            app,
            paths,
            tasks.clone(),
            vault,
            crypto,
            request,
            keep,
            WebViewMode::FullWorkflow,
            task_id.clone(),
            Some("已按设置使用教务浏览器通道"),
        ) {
            let _ = tasks.finish(&task_id, TaskEnd::Failed, "", &error);
            release_active_task(&task_id);
            return Err(error);
        }
        return Ok(task_id);
    }

    if !keep || !vault.has_usable_cookies() {
        let reason = if !keep {
            "请在教务窗口完成登录，登录后将自动继续快速接口（本次不保存登录态）"
        } else {
            "本地暂无可用登录态，请在教务窗口登录后自动继续快速接口"
        };
        if let Err(error) = start_webview_with_task(
            app,
            paths,
            tasks.clone(),
            vault,
            crypto,
            request,
            keep,
            WebViewMode::LoginForApi,
            task_id.clone(),
            Some(reason),
        ) {
            let _ = tasks.finish(&task_id, TaskEnd::Failed, "", &error);
            release_active_task(&task_id);
            return Err(error);
        }
        return Ok(task_id);
    }

    let vault_epoch = vault.current_epoch();
    spawn_api_task(
        app,
        paths,
        tasks,
        vault,
        vault_epoch,
        crypto,
        request,
        keep,
        task_id.clone(),
        None,
        true,
    )?;
    Ok(task_id)
}

#[allow(clippy::too_many_arguments)]
fn spawn_api_task(
    app: &AppHandle,
    paths: &AppPaths,
    tasks: TaskStore,
    vault: SessionVault,
    vault_epoch: u64,
    crypto: CryptoBox,
    request: Request,
    keep: bool,
    task_id: String,
    initial_jar: Option<CookieJar>,
    allow_login_handoff: bool,
) -> Result<(), String> {
    let (_, _, event_name) = request.metadata();
    let (cancel_handle, mut cancel_token) = CancelHandle::pair();
    cancel_token.diagnostics = Operation::in_app(app, &task_id, request.diagnostic_module());
    if initial_jar.is_some() {
        if let Some(op) = &cancel_token.diagnostics {
            op.event(Stage::Authentication, DiagnosticOutcome::Succeeded, DiagnosticChannel::Webview, None, None, None);
        }
    }
    let cancel_observer = cancel_token.clone();
    let credit_store = CreditRulesStore::new(paths, crypto.clone());
    let credit_dir = credit_store.directory.clone();
    {
        let mut slot = active_task()
            .lock()
            .map_err(|_| "任务调度状态异常".to_string())?;
        *slot = Some(ActiveTask::Api {
            task_id: task_id.clone(),
            event_name,
            cancel: cancel_handle,
            analysis_started: None,
            task_store: tasks.clone(),
            credit_dir,
        });
    }

    let app_handle = app.clone();
    let paths_cloned = paths.clone_paths();
    let task_id_worker = task_id.clone();
    let vault_worker = vault.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = school_api::run_task(
            &request,
            vault_worker.clone(),
            vault_epoch,
            initial_jar,
            credit_store,
            keep,
            cancel_token,
            |progress| {
                emit_task_event(
                    &app_handle,
                    event_name,
                    &task_id_worker,
                    json!({
                        "type": "status",
                        "channel": "api",
                        "stage": progress.stage,
                        "message": progress.message,
                        "step": progress.step,
                        "totalSteps": progress.total_steps,
                    }),
                );
            },
        )
        .await;

        let still_active = active_task().lock().is_ok_and(|slot| {
            matches!(
                slot.as_ref(),
                Some(ActiveTask::Api { task_id: id, .. }) if id == &task_id_worker
            )
        });
        if !still_active {
            return;
        }

        match outcome {
            ApiOutcome::Success(mut payload) => {
                let path = payload["path"].as_str().unwrap_or_default().to_string();
                let message = payload["message"].as_str().unwrap_or_default().to_string();
                if tasks
                    .finish(&task_id_worker, TaskEnd::Success, &path, &message)
                    .is_ok()
                {
                    payload["type"] = json!("success");
                    payload["channel"] = json!("api");
                    emit_task_event(&app_handle, event_name, &task_id_worker, payload);
                } else {
                    emit_task_event(
                        &app_handle,
                        event_name,
                        &task_id_worker,
                        json!({"type": "error", "channel": "api", "message": "无法更新本地任务记录"}),
                    );
                }
                release_active_task(&task_id_worker);
            }
            ApiOutcome::CreditCaptured { capture, directory } => {
                let started = Instant::now();
                if let Ok(mut slot) = active_task().lock() {
                    if let Some(ActiveTask::Api {
                        task_id: id,
                        analysis_started,
                        ..
                    }) = slot.as_mut()
                    {
                        if id == &task_id_worker {
                            *analysis_started = Some(started);
                        }
                    }
                }
                emit_task_event(
                    &app_handle,
                    event_name,
                    &task_id_worker,
                    json!({
                        "type": "captured",
                        "channel": "api",
                        "capture": capture,
                        "path": directory,
                    }),
                );
                let app_timeout = app_handle.clone();
                let tid = task_id_worker.clone();
                let tasks_timeout = tasks.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    let timed_out = active_task().lock().ok().and_then(|mut slot| {
                        let hit = matches!(
                            slot.as_ref(),
                            Some(ActiveTask::Api {
                                task_id: id,
                                analysis_started: Some(_),
                                ..
                            }) if id == &tid
                        );
                        if hit {
                            slot.take()
                        } else {
                            None
                        }
                    });
                    if timed_out.is_some() {
                        record_api_analysis(&app_timeout, &tid, started, TaskEnd::Failed, Some(ErrorCode::Timeout));
                        let _ = tasks_timeout.finish(&tid, TaskEnd::Failed, "", "学分统计分析超时");
                        emit_task_event(
                            &app_timeout,
                            event_name,
                            &tid,
                            json!({"type": "error", "channel": "api", "message": "学分统计分析超时"}),
                        );
                    }
                });
            }
            ApiOutcome::NeedsLogin { reason } => {
                let target_mode = if allow_login_handoff {
                    WebViewMode::LoginForApi
                } else {
                    WebViewMode::FullWorkflow
                };
                if cancel_observer.is_cancelled() {
                    if let Some(op) = &cancel_observer.diagnostics {
                        op.event(Stage::Authentication, DiagnosticOutcome::Cancelled, DiagnosticChannel::Api, None, None, None);
                    }
                    let _ = tasks.finish(&task_id_worker, TaskEnd::Cancelled, "", "操作已取消");
                    emit_task_event(
                        &app_handle,
                        event_name,
                        &task_id_worker,
                        json!({"type": "cancelled", "channel": "api", "message": "操作已取消"}),
                    );
                    release_active_task(&task_id_worker);
                    return;
                }
                if let Ok(mut slot) = active_task().lock() {
                    if matches!(
                        slot.as_ref(),
                        Some(ActiveTask::Api { task_id: id, .. }) if id == &task_id_worker
                    ) {
                        *slot = Some(ActiveTask::WebView {
                            task_id: task_id_worker.clone(),
                            event_name,
                            module: request.diagnostic_module(),
                            task_store: tasks.clone(),
                        });
                    } else {
                        return;
                    }
                }
                emit_task_event(
                    &app_handle,
                    event_name,
                    &task_id_worker,
                    json!({
                        "type": "status",
                        "channel": "webview",
                        "stage": "login",
                        "message": reason,
                    }),
                );
                let app_main = app_handle.clone();
                let app_for_start = app_handle.clone();
                let tid = task_id_worker.clone();
                let _ = app_main.run_on_main_thread(move || {
                    if let Err(error) = start_webview_with_task(
                        &app_for_start,
                        &paths_cloned,
                        tasks.clone(),
                        vault_worker,
                        crypto,
                        request,
                        keep,
                        target_mode,
                        tid.clone(),
                        Some(&reason),
                    ) {
                        let _ = tasks.finish(&tid, TaskEnd::Failed, "", &error);
                        emit_task_event(
                            &app_for_start,
                            event_name,
                            &tid,
                            json!({"type": "error", "channel": "webview", "message": error}),
                        );
                        release_active_task(&tid);
                    }
                });
            }
            ApiOutcome::FallbackToWebView { reason } => {
                if cancel_observer.is_cancelled() {
                    if let Some(op) = &cancel_observer.diagnostics {
                        op.event(Stage::Navigate, DiagnosticOutcome::Cancelled, DiagnosticChannel::Api, None, None, None);
                    }
                    let _ = tasks.finish(&task_id_worker, TaskEnd::Cancelled, "", "操作已取消");
                    emit_task_event(
                        &app_handle,
                        event_name,
                        &task_id_worker,
                        json!({"type": "cancelled", "channel": "api", "message": "操作已取消"}),
                    );
                    release_active_task(&task_id_worker);
                    return;
                }
                if let Ok(mut slot) = active_task().lock() {
                    if matches!(
                        slot.as_ref(),
                        Some(ActiveTask::Api { task_id: id, .. }) if id == &task_id_worker
                    ) {
                        *slot = Some(ActiveTask::WebView {
                            task_id: task_id_worker.clone(),
                            event_name,
                            module: request.diagnostic_module(),
                            task_store: tasks.clone(),
                        });
                    } else {
                        return;
                    }
                }
                emit_task_event(
                    &app_handle,
                    event_name,
                    &task_id_worker,
                    json!({
                        "type": "status",
                        "channel": "webview",
                        "stage": "browser",
                        "message": reason,
                    }),
                );
                let app_main = app_handle.clone();
                let app_for_start = app_handle.clone();
                let tid = task_id_worker.clone();
                let _ = app_main.run_on_main_thread(move || {
                    if let Err(error) = start_webview_with_task(
                        &app_for_start,
                        &paths_cloned,
                        tasks.clone(),
                        vault_worker,
                        crypto,
                        request,
                        keep,
                        WebViewMode::FullWorkflow,
                        tid.clone(),
                        Some(&reason),
                    ) {
                        let _ = tasks.finish(&tid, TaskEnd::Failed, "", &error);
                        emit_task_event(
                            &app_for_start,
                            event_name,
                            &tid,
                            json!({"type": "error", "channel": "webview", "message": error}),
                        );
                        release_active_task(&tid);
                    }
                });
            }
            ApiOutcome::Cancelled => {
                let _ = tasks.finish(&task_id_worker, TaskEnd::Cancelled, "", "操作已取消");
                emit_task_event(
                    &app_handle,
                    event_name,
                    &task_id_worker,
                    json!({"type": "cancelled", "channel": "api", "message": "操作已取消"}),
                );
                release_active_task(&task_id_worker);
            }
            ApiOutcome::Failed(message) => {
                let _ = tasks.finish(&task_id_worker, TaskEnd::Failed, "", &message);
                emit_task_event(
                    &app_handle,
                    event_name,
                    &task_id_worker,
                    json!({"type": "error", "channel": "api", "message": message}),
                );
                release_active_task(&task_id_worker);
            }
        }
    });

    Ok(())
}

#[cfg(debug_assertions)]
pub fn start(
    app: &AppHandle,
    paths: &AppPaths,
    tasks: TaskStore,
    vault: SessionVault,
    crypto: CryptoBox,
    request: Request,
    keep: bool,
) -> Result<String, String> {
    start_task(app, paths, tasks, vault, crypto, request, keep, "webview")
}

#[allow(clippy::too_many_arguments)]
fn start_webview_with_task(
    app: &AppHandle,
    paths: &AppPaths,
    tasks: TaskStore,
    vault: SessionVault,
    crypto: CryptoBox,
    request: Request,
    keep: bool,
    mode: WebViewMode,
    task_id: String,
    initial_note: Option<&str>,
) -> Result<(), String> {
    // 若上一任务的隐藏窗口正等待 Cookie 回采回调销毁，立即清理以避免窗口 label 冲突。
    flush_pending_drops();
    let still_active = active_task().lock().is_ok_and(|slot| {
        matches!(
            slot.as_ref(),
            Some(ActiveTask::WebView { task_id: id, .. }) if id == &task_id
        )
    });
    if !still_active {
        return Ok(());
    }
    if SESSION.with(|slot| slot.borrow().is_some()) || app.get_window(LABEL).is_some() {
        return Err("已有教务任务正在运行".into());
    }
    let phase_started = Instant::now();
    let diagnostics = Operation::in_app(app, &task_id, request.diagnostic_module());
    if let Some(op) = &diagnostics {
        op.event(Stage::Navigate, DiagnosticOutcome::Started, DiagnosticChannel::Webview, None, None, None);
    }
    let startup_failure = |code| {
        if let Some(op) = &diagnostics {
            op.event(Stage::Navigate, DiagnosticOutcome::Failed, DiagnosticChannel::Webview, Some(code), None, Some(phase_started));
        }
    };
    let temp = tempfile::Builder::new()
        .prefix("lumatile-school-")
        .tempdir()
        .inspect_err(|error| startup_failure(write_error(error)))
        .map_err(|e| e.to_string())?;
    let (_, title, _) = request.metadata();
    let window = WindowBuilder::new(app, LABEL)
        .title(format!("学校教务系统 · {title}"))
        .inner_size(1050.0, 760.0)
        .min_inner_size(700.0, 480.0)
        .visible(false)
        .build()
        .inspect_err(|_| startup_failure(ErrorCode::Unexpected))
        .map_err(|e| e.to_string())?;
    let session_id = Uuid::new_v4();
    let events = event_queue(app, session_id);
    #[cfg(target_os = "windows")]
    let mut context = {
        let profile = if keep {
            paths.profile_dir.join("school-session")
        } else {
            temp.path().join("profile")
        };
        wry::WebContext::new(Some(profile))
    };
    #[cfg(target_os = "windows")]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        let received = events.clone();
        WebViewBuilder::new_with_web_context(&mut context)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_ipc_handler(move |message| {
                let uri = message.uri().to_string();
                if message.body().len() <= transfer::MAX_MESSAGE_BYTES
                    && Url::parse(&uri).is_ok_and(|url| school_origin(&url))
                {
                    let _ = received.try_send(NativeEvent::Message(uri, message.into_body()));
                }
            })
    };
    #[cfg(target_os = "macos")]
    let builder = {
        use wry::WebViewBuilderExtMacos;
        let config = macos::configuration(&app.config().identifier, keep, events.clone())
            .inspect_err(|_| startup_failure(ErrorCode::Unexpected))?;
        WebViewBuilder::new().with_webview_configuration(config)
    };
    let builder = builder
        .with_incognito(!keep)
        .with_devtools(false)
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_navigation_handler(|raw| Url::parse(&raw).is_ok_and(|url| navigation_allowed(&url)))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny);
    #[cfg(target_os = "windows")]
    let builder = {
        let loaded = events.clone();
        builder.with_on_page_load_handler(move |event, raw| {
            if matches!(event, PageLoadEvent::Finished) {
                let _ = loaded.try_send(NativeEvent::Page(raw));
            }
        })
    };
    let view = builder.build(&window);
    let view = match view {
        Ok(view) => view,
        Err(error) => {
            startup_failure(ErrorCode::Unexpected);
            let _ = window.destroy();
            return Err(format!("无法启动教务 WebView：{error}"));
        }
    };
    #[cfg(target_os = "macos")]
    let navigation = macos::install_navigation(&view, session_id, events.clone())
        .inspect_err(|_| startup_failure(ErrorCode::Unexpected))?;
    #[cfg(target_os = "windows")]
    if let Err(error) = windows::install_hooks(&view, session_id, events.clone()) {
        startup_failure(ErrorCode::Unexpected);
        drop(view);
        let _ = window.destroy();
        return Err(format!("无法初始化教务下载校验：{error}"));
    }
    let close_events = events.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            if close_events.try_send(NativeEvent::Closed).is_ok() {
                api.prevent_close();
            }
        }
        WindowEvent::Destroyed => {
            let _ = close_events.try_send(NativeEvent::Closed);
        }
        _ => {}
    });
    let vault_epoch = vault.current_epoch();
    let saved_cookies = if keep && vault.can_persist(vault_epoch) {
        vault
            .load()
            .map(|jar| jar.cookies().to_vec())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let session = Session {
        view,
        #[cfg(target_os = "macos")]
        navigation,
        window,
        request,
        mode,
        phase: Phase::Login,
        phase_started,
        gate: Gate::new(Instant::now() + Duration::from_secs(300)),
        task_id,
        session_id,
        last_page: None,
        native_download: None,
        temp,
        paths: paths.clone_paths(),
        crypto: crypto.clone(),
        task_store: tasks,
        credit_store: CreditRulesStore::new(paths, crypto),
        vault,
        vault_epoch,
        keep_login: keep,
        awaiting_credit_analysis: false,
        grade_attempt: 0,
    };
    session.status("login", initial_note.unwrap_or("请在教务窗口手动登录"));
    session.arm_timeout();
    let shown = session.window.show().map_err(|_| (ErrorCode::Unexpected, "无法显示教务窗口"));
    #[cfg(target_os = "windows")]
    let shown = shown.and_then(|()| {
        if !saved_cookies.is_empty() {
            let _ = windows::inject_cookies(&session.view, &saved_cookies);
        }
        session
            .view
            .load_url(LOGIN_URL)
            .map_err(|_| (ErrorCode::NetworkUnavailable, NETWORK_ERROR))
    });
    #[cfg(target_os = "macos")]
    let should_inject = shown.is_ok();
    SESSION.with(|slot| *slot.borrow_mut() = Some(session));
    if let Err((code, error)) = shown {
        finish_current(session_id, TaskEnd::Failed, json!({"message": error}), Some((Stage::Navigate, code)));
        return Err(error.into());
    }
    if let Some(op) = &diagnostics {
        op.event(Stage::Navigate, DiagnosticOutcome::Succeeded, DiagnosticChannel::Webview, None, None, Some(phase_started));
        op.event(Stage::Authentication, DiagnosticOutcome::Started, DiagnosticChannel::Webview, None, None, None);
    }
    #[cfg(target_os = "macos")]
    if should_inject {
        SESSION.with(|slot| {
            if let Some(session) = slot.borrow().as_ref().filter(|s| s.session_id == session_id) {
                macos::inject_cookies_and_notify(&session.view, &saved_cookies, events, session_id);
            }
        });
    }
    Ok(())
}

fn event_queue(app: &AppHandle, id: Uuid) -> mpsc::SyncSender<NativeEvent> {
    let app = app.clone();
    // 容量容纳上限 20 MiB 的一次完整分片传输。单消费者保持原生消息顺序，
    // 并在原生回调已经返回后切换页面或销毁窗口。
    let (sender, receiver) = mpsc::sync_channel(448);
    tauri::async_runtime::spawn_blocking(move || {
        while let Ok(event) = receiver.recv() {
            let (confirmed, wait) = mpsc::channel();
            if app
                .run_on_main_thread(move || {
                    dispatch(id, event);
                    let _ = confirmed.send(());
                })
                .is_err()
                || wait.recv().is_err()
            {
                break;
            }
        }
    });
    sender
}

enum DispatchAction {
    Finish(TaskEnd, Value),
    HandoffLoginToApi,
}

struct CaptureError {
    stage: Stage,
    code: ErrorCode,
    message: String,
}

impl CaptureError {
    fn new(stage: Stage, code: ErrorCode, message: impl ToString) -> Self {
        Self { stage, code, message: message.to_string() }
    }

    fn invalid(message: impl ToString) -> Self {
        Self::new(Stage::Parse, ErrorCode::InvalidData, message)
    }
}

fn dispatch(id: Uuid, event: NativeEvent) {
    let outcome = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let session = slot.as_mut().filter(|session| session.session_id == id)?;
        Some(match event {
            #[cfg(target_os = "macos")]
            NativeEvent::CookiesReady(target_id) if target_id == id => session
                .view
                .load_url(LOGIN_URL)
                .map(|()| None)
                .map_err(|_| CaptureError::new(Stage::Authentication, ErrorCode::NetworkUnavailable, NETWORK_ERROR)),
            #[cfg(target_os = "macos")]
            NativeEvent::CookiesReady(_) => Ok(None),
            #[cfg(target_os = "windows")]
            NativeEvent::Page(url) => session.page(&url),
            #[cfg(target_os = "macos")]
            NativeEvent::MacPage(url, generation)
                if session.navigation.generation() == generation =>
            {
                session.page(&url)
            }
            #[cfg(target_os = "macos")]
            NativeEvent::MacPage(_, _) => Ok(None),
            NativeEvent::Message(uri, raw) => session.receive(&uri, &raw),
            NativeEvent::NativeDownload(result) => session.finish_native_download(result),
            #[cfg(target_os = "macos")]
            NativeEvent::NetworkFailure => Err(CaptureError::new(
                session.current_stage(), ErrorCode::NetworkUnavailable, "无法加载教务页面，请检查校园网或学校 VPN",
            )),
            #[cfg(target_os = "macos")]
            NativeEvent::ScriptFailure(token, generation)
                if session.gate.token == token && session.navigation.generation() == generation =>
            {
                Err(CaptureError::new(session.current_stage(), ErrorCode::Unexpected, "无法执行教务采集脚本，请重新打开教务任务"))
            }
            #[cfg(target_os = "macos")]
            NativeEvent::ScriptFailure(_, _) => Ok(None),
            NativeEvent::Closed => Ok(Some(DispatchAction::Finish(
                TaskEnd::Interrupted,
                json!({"message": "教务窗口已关闭"}),
            ))),
            NativeEvent::Timeout(token) if session.gate.token == token => {
                Err(CaptureError::new(session.current_stage(), ErrorCode::Timeout, NETWORK_ERROR))
            }
            NativeEvent::Timeout(_) => Ok(None),
        })
    });
    match outcome {
        Some(Ok(Some(DispatchAction::Finish(status, event)))) => finish_current(id, status, event, None),
        Some(Ok(Some(DispatchAction::HandoffLoginToApi))) => handoff_login_to_api(id),
        Some(Err(error)) => finish_current(id, TaskEnd::Failed, json!({"message": error.message}), Some((error.stage, error.code))),
        _ => {}
    }
}

type Outcome = Result<Option<DispatchAction>, CaptureError>;

fn handoff_login_to_api(id: Uuid) {
    let session = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|session| session.session_id == id)
        {
            slot.take()
        } else {
            None
        }
    });
    let Some(session) = session else {
        return;
    };
    let app = session.window.app_handle().clone();
    let app_for_cb = app.clone();
    let app_for_timeout = app.clone();
    let event_name = session.request.metadata().2;
    let diagnostics = session.diagnostics();
    let timeout_diagnostics = diagnostics.clone();
    let phase_started = session.phase_started;
    let task_id = session.task_id.clone();
    let paths = session.paths.clone_paths();
    let crypto = session.crypto.clone();
    let tasks = session.task_store.clone();
    let request = session.request.clone();
    let vault = session.vault.clone();
    let vault_epoch = session.vault_epoch;
    let keep_login = session.keep_login;
    let window = session.window.clone();
    let Session {
        view,
        #[cfg(target_os = "macos")]
        navigation,
        temp,
        ..
    } = session;
    #[cfg(target_os = "macos")]
    navigation.cancel_download(temp);
    #[cfg(not(target_os = "macos"))]
    drop(temp);

    // 立刻隐藏登录窗口，只留快速接口状态条，避免用户再看到跳转页。
    let _ = window.hide();
    emit_task_event(
        &app,
        event_name,
        &task_id,
        json!({
            "type": "status",
            "channel": "api",
            "stage": "environment",
            "message": "登录成功，正在切换快速接口拉取数据…",
        }),
    );

    let drop_id = Uuid::new_v4();
    let handled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handled_cb = std::sync::Arc::clone(&handled);
    let handled_timeout = std::sync::Arc::clone(&handled);
    let task_id_timeout = task_id.clone();
    let tasks_timeout = tasks.clone();
    let app_for_timeout_err = app.clone();
    let on_collected = move |collected: Vec<crate::session_vault::StoredCookie>| {
        let _ = app_for_cb.run_on_main_thread(move || {
            if handled_cb.swap(true, Ordering::AcqRel) {
                return;
            }
            drop_pending_by_id(drop_id);
            let still_active = active_task().lock().is_ok_and(|slot| {
                matches!(
                    slot.as_ref(),
                    Some(ActiveTask::WebView { task_id: current, .. }) if current == &task_id
                )
            });
            if !still_active {
                return;
            }
            let now = chrono::Utc::now().timestamp();
            let mut jar = if keep_login && vault.can_persist(vault_epoch) {
                vault.load().unwrap_or_else(|_| CookieJar::new())
            } else {
                CookieJar::new()
            };
            jar.merge(collected, now);
            if keep_login && vault.can_persist(vault_epoch) {
                let _ = vault.save_if_epoch(&jar, vault_epoch);
            }
            if jar.has_usable_cookies(now) {
                if let Err(error) = spawn_api_task(
                    &app,
                    &paths,
                    tasks.clone(),
                    vault,
                    vault_epoch,
                    crypto,
                    request,
                    keep_login,
                    task_id.clone(),
                    Some(jar),
                    false,
                ) {
                    let _ = tasks.finish(&task_id, TaskEnd::Failed, "", &error);
                    emit_task_event(
                        &app,
                        event_name,
                        &task_id,
                        json!({"type": "error", "channel": "api", "message": error}),
                    );
                    release_active_task(&task_id);
                }
            } else {
                let reason = "未能读取到登录态，请在教务窗口继续操作";
                if let Some(op) = &diagnostics {
                    op.event(Stage::Authentication, DiagnosticOutcome::Fallback, DiagnosticChannel::Webview, Some(ErrorCode::ReadFailed), None, Some(phase_started));
                }
                if let Err(error) = start_webview_with_task(
                    &app,
                    &paths,
                    tasks.clone(),
                    vault,
                    crypto,
                    request,
                    keep_login,
                    WebViewMode::FullWorkflow,
                    task_id.clone(),
                    Some(reason),
                ) {
                    let _ = tasks.finish(&task_id, TaskEnd::Failed, "", &error);
                    emit_task_event(
                        &app,
                        event_name,
                        &task_id,
                        json!({"type": "error", "channel": "webview", "message": error}),
                    );
                    release_active_task(&task_id);
                }
            }
        });
    };

    #[cfg(target_os = "macos")]
    macos::collect_cookies(&view, on_collected);
    #[cfg(target_os = "windows")]
    windows::collect_cookies(&view, on_collected);

    PENDING_DROP_COUNT.fetch_add(1, Ordering::AcqRel);
    PENDING_DROP.with(|slot| slot.borrow_mut().push((drop_id, view, window)));
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let _ = app_for_timeout.run_on_main_thread(move || {
            if handled_timeout.swap(true, Ordering::AcqRel) {
                return;
            }
            drop_pending_by_id(drop_id);
            let still_active = active_task().lock().is_ok_and(|slot| {
                matches!(
                    slot.as_ref(),
                    Some(ActiveTask::WebView { task_id: current, .. }) if current == &task_id_timeout
                )
            });
            if still_active {
                let message = "读取登录态超时，请重试";
                if let Some(op) = &timeout_diagnostics {
                    op.event(Stage::Authentication, DiagnosticOutcome::Failed, DiagnosticChannel::Webview, Some(ErrorCode::Timeout), None, Some(phase_started));
                }
                let _ = tasks_timeout.finish(&task_id_timeout, TaskEnd::Failed, "", message);
                emit_task_event(
                    &app_for_timeout_err,
                    event_name,
                    &task_id_timeout,
                    json!({"type": "error", "channel": "api", "message": message}),
                );
                release_active_task(&task_id_timeout);
            }
        });
    });
}

fn task_outcome(status: TaskEnd) -> DiagnosticOutcome {
    match status {
        TaskEnd::Success => DiagnosticOutcome::Succeeded,
        TaskEnd::Failed => DiagnosticOutcome::Failed,
        TaskEnd::Cancelled => DiagnosticOutcome::Cancelled,
        TaskEnd::Interrupted => DiagnosticOutcome::Interrupted,
    }
}

fn record_api_analysis(app: &AppHandle, id: &str, started: Instant, status: TaskEnd, error: Option<ErrorCode>) {
    if let Some(op) = Operation::in_app(app, id, Module::Credits) {
        op.event(Stage::Calculate, task_outcome(status), DiagnosticChannel::Api, error, None, Some(started));
    }
}

fn finish_current(id: Uuid, status: TaskEnd, mut event: Value, failure: Option<(Stage, ErrorCode)>) {
    let session = SESSION.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|session| session.session_id == id)
        {
            slot.take()
        } else {
            None
        }
    });
    if let Some(session) = session {
        if let Some(op) = session.diagnostics() {
            // 演练模式仅验证学分采集，未发起分析，采集结果已单独记录。
            if !matches!(status, TaskEnd::Success) || session.phase != Phase::Credit || session.awaiting_credit_analysis {
                let stage = failure.map_or_else(|| session.current_stage(), |(stage, _)| stage);
                let code = failure.map(|(_, code)| code);
                if session.phase == Phase::Login || session.awaiting_credit_analysis {
                    op.event(stage, task_outcome(status), DiagnosticChannel::Webview, code, None, Some(session.phase_started));
                } else {
                    op.finish_query(stage, task_outcome(status), DiagnosticChannel::Webview, code, None, session.phase_started);
                }
            }
        }
        let path = event["path"].as_str().unwrap_or_default();
        let message = event["message"].as_str().unwrap_or_default();
        if session
            .task_store
            .finish(&session.task_id, status, path, message)
            .is_err()
        {
            session.emit(json!({"type": "error", "message": "无法更新本地任务记录"}));
        } else {
            event["type"] = json!(match status {
                TaskEnd::Success => "success",
                TaskEnd::Failed => "error",
                TaskEnd::Cancelled => "cancelled",
                TaskEnd::Interrupted => "interrupted",
            });
            session.emit(event);
        }
        release_active_task(&session.task_id);
        let window = session.window.clone();
        let should_capture =
            session.keep_login && matches!(status, TaskEnd::Success) && session.vault.can_persist(session.vault_epoch);
        let vault = session.vault.clone();
        let vault_epoch = session.vault_epoch;
        let Session {
            view,
            #[cfg(target_os = "macos")]
            navigation,
            temp,
            ..
        } = session;
        #[cfg(target_os = "macos")]
        navigation.cancel_download(temp);
        #[cfg(not(target_os = "macos"))]
        drop(temp);
        if should_capture {
            // 先隐藏窗口再触发异步 Cookie 回采；回调一律经 run_on_main_thread 延迟销毁，避免持 RefCell 期间同步重入 panic。
            let _ = window.hide();
            let drop_id = Uuid::new_v4();
            let app_for_cb = window.app_handle().clone();
            let app_for_timeout = window.app_handle().clone();
            let finish_drop = move || {
                let _ = app_for_cb.run_on_main_thread(move || drop_pending_by_id(drop_id));
            };
            #[cfg(target_os = "macos")]
            macos::capture_cookies(&view, vault, vault_epoch, finish_drop);
            #[cfg(target_os = "windows")]
            windows::capture_cookies(&view, vault, vault_epoch, finish_drop);
            PENDING_DROP_COUNT.fetch_add(1, Ordering::AcqRel);
            PENDING_DROP.with(|slot| slot.borrow_mut().push((drop_id, view, window)));
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let _ = app_for_timeout.run_on_main_thread(move || drop_pending_by_id(drop_id));
            });
            return;
        }
        drop(view);
        let _ = window.destroy();
    }
}

pub fn command(app: &AppHandle, event: &str, command: &str) -> Result<bool, String> {
    enum PendingCancel {
        Api {
            task_id: String,
            event_name: &'static str,
            cancel: CancelHandle,
            analysis_started: Option<Instant>,
            task_store: TaskStore,
        },
        PendingWebView {
            task_id: String,
            event_name: &'static str,
            module: Module,
            task_store: TaskStore,
        },
    }
    let pending_cancel = active_task().lock().ok().and_then(|mut slot| {
        match slot.as_ref() {
            Some(ActiveTask::Api {
                task_id,
                event_name,
                cancel,
                analysis_started,
                task_store,
                ..
            }) if *event_name == event && command == "cancel" => {
                let res = PendingCancel::Api {
                    task_id: task_id.clone(),
                    event_name: *event_name,
                    cancel: cancel.clone(),
                    analysis_started: *analysis_started,
                    task_store: task_store.clone(),
                };
                if analysis_started.is_some() {
                    slot.take();
                }
                Some(res)
            }
            Some(ActiveTask::WebView {
                task_id,
                event_name,
                module,
                task_store,
            }) if *event_name == event && command == "cancel" => {
                let session_exists = SESSION.with(|s| s.borrow().is_some());
                if !session_exists {
                    let res = PendingCancel::PendingWebView {
                        task_id: task_id.clone(),
                        event_name: *event_name,
                        module: *module,
                        task_store: task_store.clone(),
                    };
                    slot.take();
                    Some(res)
                } else {
                    None
                }
            }
            _ => None,
        }
    });
    if let Some(action) = pending_cancel {
        match action {
            PendingCancel::Api {
                task_id,
                event_name,
                cancel,
                analysis_started,
                task_store,
            } => {
                cancel.cancel();
                if let Some(started) = analysis_started {
                    record_api_analysis(app, &task_id, started, TaskEnd::Cancelled, None);
                    let _ = task_store.finish(&task_id, TaskEnd::Cancelled, "", "操作已取消");
                    emit_task_event(
                        app,
                        event_name,
                        &task_id,
                        json!({"type": "cancelled", "channel": "api", "message": "操作已取消"}),
                    );
                }
            }
            PendingCancel::PendingWebView {
                task_id,
                event_name,
                module,
                task_store,
            } => {
                if let Some(op) = Operation::in_app(app, &task_id, module) {
                    op.event(Stage::Authentication, DiagnosticOutcome::Cancelled, DiagnosticChannel::Webview, None, None, None);
                }
                let _ = task_store.finish(&task_id, TaskEnd::Cancelled, "", "操作已取消");
                emit_task_event(
                    app,
                    event_name,
                    &task_id,
                    json!({"type": "cancelled", "channel": "webview", "message": "操作已取消"}),
                );
            }
        }
        return Ok(true);
    }

    let id = SESSION.with(|slot| {
        let slot = slot.borrow();
        let session = slot
            .as_ref()
            .filter(|session| session.request.metadata().2 == event)?;
        Some(session.session_id)
    });
    let Some(id) = id else { return Ok(false) };
    match command {
        "cancel" => finish_current(id, TaskEnd::Cancelled, json!({"message": "操作已取消"}), None),
        "continue" => {
            SESSION.with(|slot| {
                let mut slot = slot.borrow_mut();
                let session = slot.as_mut().expect("当前任务存在");
                if let Some(url) = session.last_page.clone() {
                    session.page(url.as_str()).map_err(|error| error.message)?;
                }
                session
                    .window
                    .set_focus()
                    .map_err(|error| error.to_string())
            })?;
        }
        _ => return Err("不支持的任务命令".into()),
    }
    Ok(true)
}

pub fn credit_analysis_finished(app: &AppHandle, task_id: &str, success: bool) -> Result<bool, String> {
    let api_finished = active_task().lock().ok().and_then(|mut slot| {
        let hit = matches!(
            slot.as_ref(),
            Some(ActiveTask::Api {
                task_id: id,
                analysis_started: Some(_),
                ..
            }) if id == task_id
        );
        if !hit {
            return None;
        }
        match slot.take() {
            Some(ActiveTask::Api {
                task_id,
                event_name,
                task_store,
                credit_dir,
                analysis_started: Some(started),
                ..
            }) => Some((task_id, event_name, task_store, credit_dir, started)),
            _ => None,
        }
    });
    if let Some((tid, event_name, task_store, credit_dir, started)) = api_finished {
        let (status, event) = if success {
            (
                TaskEnd::Success,
                json!({"type": "success", "channel": "api", "path": credit_dir}),
            )
        } else {
            (
                TaskEnd::Failed,
                json!({"type": "error", "channel": "api", "message": "未能完成学分统计"}),
            )
        };
        let path = event["path"].as_str().unwrap_or_default();
        let message = event["message"].as_str().unwrap_or_default();
        record_api_analysis(app, &tid, started, status, (!success).then_some(ErrorCode::ParseFailed));
        let _ = task_store.finish(&tid, status, path, message);
        emit_task_event(app, event_name, &tid, event);
        return Ok(true);
    }

    let id = SESSION.with(|slot| {
        let slot = slot.borrow();
        slot.as_ref()
            .filter(|session| session.task_id == task_id && session.awaiting_credit_analysis)
            .map(|session| session.session_id)
    });
    let Some(id) = id else { return Ok(false) };
    let status = if success {
        TaskEnd::Success
    } else {
        TaskEnd::Failed
    };
    let event = SESSION.with(|slot| {
        let slot = slot.borrow();
        match slot.as_ref() {
            Some(session) if success => json!({"path": session.credit_store.directory}),
            _ => json!({"message": "未能完成学分统计"}),
        }
    });
    finish_current(id, status, event, (!success).then_some((Stage::Calculate, ErrorCode::ParseFailed)));
    Ok(true)
}

fn navigation_allowed(url: &Url) -> bool {
    school_origin(url)
        || (url.origin().ascii_serialization() == SSO_ORIGIN
            && url.username().is_empty()
            && url.password().is_none())
}

pub async fn clear_login(
    app: AppHandle,
    legacy_profiles: PathBuf,
    vault_path: PathBuf,
) -> Result<(), String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        flush_pending_drops();
        let busy = active_task().lock().is_ok_and(|slot| slot.is_some());
        if busy || handle.get_window(LABEL).is_some() {
            let _ = send.send(Err("请等待或关闭教务任务后再清除登录状态".into()));
            return;
        }
        if let Err(error) = crate::session_vault::clear_vault_file(&vault_path) {
            let _ = send.send(Err(error.to_string()));
            return;
        }
        if let Err(error) = crate::commands::clear_directory(&legacy_profiles) {
            let _ = send.send(Err(error.to_string()));
            return;
        }
        #[cfg(target_os = "windows")]
        let _ = send.send(Ok(()));
        #[cfg(target_os = "macos")]
        {
            use objc2::MainThreadMarker;
            use objc2_foundation::{NSDate, NSUUID};
            use objc2_web_kit::WKWebsiteDataStore;
            let Some(main) = MainThreadMarker::new() else {
                let _ = send.send(Err("无法初始化 WebKit 存储".into()));
                return;
            };
            let named = mac_named_web_stores();
            let send = std::cell::Cell::new(Some(send));
            let complete = block2::RcBlock::new(move || {
                if let Some(send) = send.take() {
                    let _ = send.send(Ok(()));
                }
            });
            // 低版本只将默认 WebKit 存储用于学校，主 WebView 使用非持久存储。
            unsafe {
                let store = if named {
                    let id = NSUUID::from_bytes(mac_school_store(&handle.config().identifier));
                    WKWebsiteDataStore::dataStoreForIdentifier(&id, main)
                } else {
                    WKWebsiteDataStore::defaultDataStore(main)
                };
                store.removeDataOfTypes_modifiedSince_completionHandler(
                    &WKWebsiteDataStore::allWebsiteDataTypes(main),
                    &NSDate::distantPast(),
                    &complete,
                );
            }
        }
    })
    .map_err(|err| err.to_string())?;
    tokio::time::timeout(Duration::from_secs(10), receive)
        .await
        .map_err(|_| "清除登录状态超时")?
        .map_err(|_| "未收到清理结果")?
}

#[cfg(target_os = "macos")]
pub fn mac_named_web_stores() -> bool {
    use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: 14,
        minorVersion: 0,
        patchVersion: 0,
    })
}

#[cfg(target_os = "macos")]
fn mac_school_store(identifier: &str) -> [u8; 16] {
    let channel = match identifier {
        "student.qlu.toolbox" => 1,
        "student.qlu.toolbox.alpha" => 2,
        _ => 3,
    };
    [
        0x6c, 0x75, 0x6d, 0x61, 0x74, 0x69, 0x6c, 0x65, 0x83, 0x30, 0x73, 0x63, 0x68, 0x6f, 0x6f,
        channel,
    ]
}

impl Session {
    fn current_stage(&self) -> Stage {
        match self.phase {
            Phase::Login => Stage::Authentication,
            Phase::Credit if self.awaiting_credit_analysis => Stage::Calculate,
            Phase::Grade => Stage::Export,
            Phase::Schedule | Phase::Credit => Stage::Collect,
        }
    }

    fn diagnostics(&self) -> Option<Operation> {
        Operation::in_app(self.window.app_handle(), &self.task_id, self.request.diagnostic_module())
    }

    fn page(&mut self, raw: &str) -> Outcome {
        let Ok(url) = Url::parse(raw) else {
            return Ok(None);
        };
        self.last_page = Some(url.clone());
        if self.keep_login && navigation_allowed(&url) {
            self.capture_cookies_snapshot();
        }
        if !school_origin(&url) {
            return Ok(None);
        }
        let Some((path, _, workflow)) = self.phase.page() else {
            self.inject("login", url.path(), "", Value::Null)?;
            return Ok(None);
        };
        if url.path() != path {
            return Ok(None);
        }
        let (script, config) = match &self.request {
            Request::Grade(options) => (
                GRADE_SCRIPT.to_string(),
                json!({
                    "taskId": self.task_id, "academicYear": &options.academic_year[..4], "semester": options.semester,
                    "exportUrl": GRADE_EXPORT_PATH, "columns": EXPORT_COLUMNS, "maxFileSize": MAX_WORKBOOK_BYTES,
                "exportSemester": match self.grade_attempt {
                    1 => Some(options.semester.as_str()),
                    2 if options.semester == "3" => Some("1"),
                    2 => Some("2"),
                    _ => None,
                },
                }),
            ),
            Request::Schedule(_) => (
                format!("{SCHEDULE_EXPORT};\n{SCHEDULE_SCRIPT};"),
                Value::Null,
            ),
            Request::Credit => (CREDIT_SCRIPT.to_string(), Value::Null),
        };
        self.inject(workflow, path, &script, config)?;
        Ok(None)
    }

    fn capture_cookies_snapshot(&self) {
        if !self.vault.can_persist(self.vault_epoch) {
            return;
        }
        #[cfg(target_os = "macos")]
        macos::capture_cookies(&self.view, self.vault.clone(), self.vault_epoch, || {});
        #[cfg(target_os = "windows")]
        windows::capture_cookies(&self.view, self.vault.clone(), self.vault_epoch, || {});
    }

    fn inject(
        &self,
        workflow: &str,
        page: &str,
        script: &str,
        config: Value,
    ) -> Result<(), CaptureError> {
        let args = json!({"taskToken": self.gate.token, "page": page, "workflow": workflow, "config": config});
        let script = format!("{TRANSPORT}({args}, () => {{\n{script}\n}});");
        #[cfg(target_os = "macos")]
        {
            self.navigation
                .evaluate(&self.view, self.gate.token, &script);
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            self.view
                .evaluate_script(&script)
                .map_err(|_| CaptureError::new(self.current_stage(), ErrorCode::Unexpected, "无法初始化教务采集脚本"))
        }
    }

    fn receive(&mut self, uri: &str, raw: &str) -> Outcome {
        let Some((source, message)) = self.gate.accept(uri, raw) else {
            return Ok(None);
        };
        if self
            .last_page
            .as_ref()
            .is_none_or(|page| source.origin() != page.origin() || source.path() != page.path())
        {
            return Ok(None);
        }
        if let Some((expected, _, _)) = self.phase.page() {
            if source.path() != expected {
                return Ok(None);
            }
        }
        match message {
            Message::LoggedIn if self.phase == Phase::Login => {
                if self.mode == WebViewMode::LoginForApi {
                    return Ok(Some(DispatchAction::HandoffLoginToApi));
                }
                if let Some(op) = self.diagnostics() {
                    op.event(Stage::Authentication, DiagnosticOutcome::Succeeded, DiagnosticChannel::Webview, None, None, Some(self.phase_started));
                }
                if self.keep_login {
                    self.capture_cookies_snapshot();
                }
                self.navigate(match self.request {
                    Request::Schedule(_) => Phase::Schedule,
                    Request::Grade(_) => Phase::Grade,
                    Request::Credit => Phase::Credit,
                })?;
            }
            Message::Ready if self.phase == Phase::Schedule => self.status(
                "query",
                "查询课表后，点击教务窗口内的导入按钮或使用“输出EXCEL”",
            ),
            Message::DirectUnavailable if self.phase == Phase::Schedule => {
                self.status("query", "网页读取未完成，请使用教务页面的“输出EXCEL”");
            }
            Message::CaptureFailed => return Err(CaptureError::new(
                self.current_stage(), ErrorCode::InvalidResponse, "未能读取完整教务数据，请重新登录后再试",
            )),
            Message::Begin { kind, size, sha256 } if self.phase.accepts(kind) => {
                if self.native_download.is_some() {
                    return Ok(None);
                }
                self.gate.begin(kind, size, sha256).map_err(CaptureError::invalid)?;
            }
            Message::Chunk { offset, data } if self.gate.transferring() => {
                self.gate.chunk(offset, data).map_err(CaptureError::invalid)?
            }
            Message::End if self.gate.transferring() => {
                let (kind, bytes) = self.gate.end().map_err(|message| {
                    CaptureError::new(Stage::Collect, ErrorCode::IntegrityFailed, message)
                })?;
                return self.complete(kind, &bytes);
            }
            _ => {}
        }
        Ok(None)
    }

    fn navigate(&mut self, phase: Phase) -> Result<(), CaptureError> {
        let (path, module, _) = phase.page().expect("采集阶段应具有页面");
        self.phase_started = Instant::now();
        if let Some(op) = self.diagnostics() {
            op.event(Stage::Query, DiagnosticOutcome::Started, DiagnosticChannel::Webview, None, None, None);
        }
        self.phase = phase;
        self.last_page = None;
        self.gate = Gate::new(Instant::now() + Duration::from_secs(15 * 60));
        self.arm_timeout();
        let (stage, status) = match phase {
            Phase::Schedule => ("query", "正在打开个人课表"),
            Phase::Grade => ("query", "正在查询所选学期的成绩"),
            Phase::Credit => ("courses", "正在读取学业情况与培养方案"),
            Phase::Login => unreachable!(),
        };
        self.status(stage, status);
        self.view
            .load_url(&format!(
                "{}{path}?gnmkdm={module}&layout=default",
                transfer::ACADEMIC_ORIGIN
            ))
            .map_err(|_| CaptureError::new(Stage::Query, ErrorCode::NetworkUnavailable, NETWORK_ERROR))
    }

    fn arm_timeout(&self) {
        let app = self.window.app_handle().clone();
        let id = self.session_id;
        let token = self.gate.token;
        let duration = self.gate.deadline.saturating_duration_since(Instant::now());
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(duration).await;
            let _ = app.run_on_main_thread(move || dispatch(id, NativeEvent::Timeout(token)));
        });
    }

    fn emit(&self, mut event: Value) {
        if event.get("channel").is_none() {
            event["channel"] = json!("webview");
        }
        let _ = self.window.emit_to(
            tauri::EventTarget::webview_window("main"),
            self.request.metadata().2,
            json!({"taskId": self.task_id, "event": event}),
        );
        #[cfg(debug_assertions)]
        if std::env::args().any(|arg| arg == "--school-rehearsal") {
            if let Some(task_type) = event["type"].as_str() {
                eprintln!(
                    "{}：{} {}",
                    self.request.metadata().1,
                    task_type,
                    event["message"].as_str().unwrap_or_default()
                );
            }
        }
    }

    fn status(&self, stage: &str, message: &str) {
        let _ = self.window.set_title(&format!("学校教务系统 · {message}"));
        self.emit(json!({"type": "status", "stage": stage, "message": message}));
    }

    fn download_kind(&self, raw: &str) -> Option<PayloadKind> {
        let url = Url::parse(raw).ok()?;
        let page = self.last_page.as_ref()?;
        if !school_origin(&url) || !school_origin(page) || Instant::now() >= self.gate.deadline {
            return None;
        }
        match (self.phase, page.path(), url.path()) {
            (Phase::Schedule, SCHEDULE_PATH, SCHEDULE_EXPORT_PATH) => {
                Some(PayloadKind::ScheduleFile)
            }
            (Phase::Grade, SCORE_PATH, GRADE_EXPORT_PATH) => Some(PayloadKind::GradeFile),
            _ => None,
        }
    }

    fn begin_download(&mut self, raw: &str) -> Option<PathBuf> {
        let kind = self.download_kind(raw)?;
        if self.gate.transferring() || self.native_download.is_some() {
            return None;
        }
        let path = self
            .temp
            .path()
            .join(format!("{}-{}", self.gate.token, Uuid::new_v4()));
        self.native_download = Some((self.gate.token, path.clone(), kind));
        Some(path)
    }

    fn finish_native_download(&mut self, result: Result<(), DownloadError>) -> Outcome {
        let Some((token, path, kind)) = self.native_download.take() else {
            return Ok(None);
        };
        if token != self.gate.token {
            return Ok(None);
        }
        result.map_err(|(code, message)| CaptureError::new(Stage::Download, code, message))?;
        // 原生下载的数据来自 WebView 校验过的 HTTPS 响应，只允许读取本任务私有路径。
        // SHA-256 由跨 WebView 消息传输通道提供并校验。
        let bytes = read_download(&path).map_err(|(code, message)| CaptureError::new(Stage::Download, code, message))?;
        self.gate.deadline = Instant::now();
        self.complete(kind, &bytes)
    }

    fn complete(&mut self, kind: PayloadKind, bytes: &[u8]) -> Outcome {
        let event = match kind {
            PayloadKind::ScheduleDom => {
                let dom: Value = serde_json::from_slice(bytes)
                    .map_err(|_| CaptureError::new(Stage::Parse, ErrorCode::ParseFailed, "网页课表格式无效"))?;
                if !dom["records"]
                    .as_array()
                    .is_some_and(|records| !records.is_empty())
                {
                    let code = if dom["records"].is_array() { ErrorCode::EmptyResult } else { ErrorCode::InvalidResponse };
                    return Err(CaptureError::new(Stage::Collect, code, "没有找到完整的网页课表"));
                }
                json!({"kind": "qlu-dom", "fileName": "教务网页课表", "dom": dom})
            }
            PayloadKind::ScheduleFile => {
                let extension = workbook::export_extension(bytes).map_err(CaptureError::invalid)?;
                serde_json::to_value(
                    workbook::read_schedule_bytes(format!("教务课表.{extension}"), bytes)
                        .map_err(|error| CaptureError::new(Stage::Parse, ErrorCode::ParseFailed, error))?,
                )
                .map_err(|_| CaptureError::invalid("课表数据无效"))?
            }
            PayloadKind::GradeFile => {
                let Request::Grade(options) = &self.request else {
                    return Ok(None);
                };
                self.status("validate", "正在校验成绩文件");
                let extension = workbook::export_extension(bytes).map_err(CaptureError::invalid)?;
                let stamp = Local::now().format("%Y%m%d_%H%M%S_%3f");
                let term = if options.semester == "3" { 1 } else { 2 };
                let file = options.output_dir.join(format!(
                    "齐鲁工业大学分项成绩_{}_第{term}学期_{stamp}.{extension}",
                    options.academic_year
                ));
                let diagnostics = self.diagnostics();
                let log = diagnostics.as_ref().map(|op| (op, DiagnosticChannel::Webview));
                match workbook::save_grade_export(&file, bytes, term, self.grade_attempt < 2, log) {
                    Ok(()) => {}
                    Err(workbook::GradeExportError::SemesterMismatch) if self.grade_attempt < 2 => {
                        if let Some(op) = &diagnostics {
                            op.event(Stage::Query, DiagnosticOutcome::Retry, DiagnosticChannel::Webview, Some(ErrorCode::InvalidData), None, Some(self.phase_started));
                        }
                        self.grade_attempt += 1;
                        self.navigate(Phase::Grade)?;
                        return Ok(None);
                    }
                    Err(error) => return Err(CaptureError::new(Stage::Export, error.code(), error)),
                }
                json!({"path": file})
            }
            PayloadKind::AcademicProgress => {
                let raw: Value = serde_json::from_slice(bytes)
                    .map_err(|_| CaptureError::new(Stage::Parse, ErrorCode::ParseFailed, "学业进度数据格式无效"))?;
                let capture = self
                    .credit_store
                    .save_progress_snapshot(&raw)
                    .map_err(|error| CaptureError::new(Stage::Save, write_error(&error), error))?;
                if let Some(op) = self.diagnostics() {
                    op.credit_capture(DiagnosticChannel::Webview, &capture, self.phase_started);
                }
                let directory = &self.credit_store.directory;
                #[cfg(debug_assertions)]
                if std::env::args().any(|arg| arg == "--school-rehearsal") {
                    return Ok(Some(DispatchAction::Finish(
                        TaskEnd::Success,
                        json!({"message": "已接收并校验 N105515 学业进度数据"}),
                    )));
                }
                self.awaiting_credit_analysis = true;
                self.phase_started = Instant::now();
                self.gate = Gate::new(Instant::now() + Duration::from_secs(60));
                self.arm_timeout();
                self.emit(json!({"type": "captured", "capture": capture, "path": directory}));
                return Ok(None);
            }
        };
        Ok(Some(DispatchAction::Finish(TaskEnd::Success, event)))
    }
}

fn valid_download_length(length: i64) -> bool {
    // 两个原生 WebView 都用 -1 表示响应没有声明长度。
    length == -1 || (1..=MAX_WORKBOOK_BYTES as i64).contains(&length)
}

fn read_download(path: &Path) -> Result<Vec<u8>, DownloadError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| (ErrorCode::ReadFailed, "教务下载文件不可用"))?;
    if !metadata.is_file() {
        return Err((ErrorCode::InvalidData, "教务下载文件格式无效"));
    }
    if metadata.len() == 0 || metadata.len() > MAX_WORKBOOK_BYTES as u64 {
        return Err(DOWNLOAD_SIZE_ERROR);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| (ErrorCode::ReadFailed, "无法打开教务下载文件"))?
        .take(MAX_WORKBOOK_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| (ErrorCode::ReadFailed, "无法读取教务下载文件"))?;
    if bytes.is_empty() || bytes.len() > MAX_WORKBOOK_BYTES {
        return Err(DOWNLOAD_SIZE_ERROR);
    }
    Ok(bytes)
}

#[cfg(test)]
mod download_tests {
    use super::*;

    #[test]
    fn accepts_unknown_length_but_rejects_empty_and_oversized_responses() {
        for length in [-1, 1, MAX_WORKBOOK_BYTES as i64] {
            assert!(valid_download_length(length));
        }
        for length in [-2, 0, MAX_WORKBOOK_BYTES as i64 + 1] {
            assert!(!valid_download_length(length));
        }
    }

    #[test]
    fn validates_actual_bytes_when_response_length_was_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic-download");
        assert_eq!(read_download(&path).unwrap_err().0, ErrorCode::ReadFailed);
        assert_eq!(read_download(dir.path()).unwrap_err().0, ErrorCode::InvalidData);
        fs::write(&path, b"synthetic workbook").unwrap();
        assert_eq!(read_download(&path).unwrap(), b"synthetic workbook");

        let file = File::create(&path).unwrap();
        assert_eq!(read_download(&path).unwrap_err(), DOWNLOAD_SIZE_ERROR);
        file.set_len(MAX_WORKBOOK_BYTES as u64 + 1).unwrap();
        assert_eq!(read_download(&path).unwrap_err(), DOWNLOAD_SIZE_ERROR);
    }
}
