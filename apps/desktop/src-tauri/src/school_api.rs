use crate::{
    diagnostics::{write_error, Channel, ErrorCode, Operation, Outcome, Stage},
    school_window::{GradeOptions, Request, ScheduleOptions, EXPORT_COLUMNS, GRADE_EXPORT_PATH},
    session_vault::{CookieJar, SessionVault, ACADEMIC_DOMAIN, SSO_DOMAIN},
    storage::CreditRulesStore,
    workbook::{self, GradeExportError, MAX_WORKBOOK_BYTES},
};
use chrono::Local;
use regex::Regex;
use reqwest::{
    header::{self, HeaderMap, HeaderValue},
    redirect, Client, Method,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashSet},
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::OnceLock,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tauri::Url;
use tokio::sync::watch;

const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
const MAX_REDIRECT_HOPS: usize = 10;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const SCHEDULE_API_PATH: &str = "/jwglxt/kbcx/xskbcx_cxXsgrkb.html?gnmkdm=N253508";
const SCHEDULE_PROBE_PATH: &str = "/jwglxt/kbcx/xskbcx_cxXsKb.html?gnmkdm=index";
const ACADEMIC_PROGRESS_INDEX_PATH: &str =
    "/jwglxt/xsxy/xsxyqk_cxXsxyqkIndex.html?gnmkdm=N105515&layout=default";
const ACADEMIC_PROGRESS_KCXX_PATH: &str =
    "/jwglxt/xsxy/xsxyqk_cxJxzxjhxfyqKcxx.html?gnmkdm=N105515";
const ACADEMIC_PROGRESS_FKCXX_PATH: &str =
    "/jwglxt/xsxy/xsxyqk_cxJxzxjhxfyqFKcxx.html?gnmkdm=N105515";
const SESSION_CHECK_POST_PATH: &str = "/jwglxt/xtgl/index_cxWdyy.html?localeKey=zh_CN&gnmkdm=index";
const SESSION_CHECK_GET_PATH: &str = "/jwglxt/xtgl/index_initMenu.html";

#[derive(Clone)]
pub struct CancelToken {
    rx: watch::Receiver<bool>,
    pub diagnostics: Option<Operation>,
}

#[derive(Clone)]
pub struct CancelHandle {
    tx: watch::Sender<bool>,
}

impl CancelHandle {
    pub fn pair() -> (Self, CancelToken) {
        let (tx, rx) = watch::channel(false);
        (Self { tx }, CancelToken { rx, diagnostics: None })
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }
}

impl CancelToken {
    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        while !*rx.borrow() {
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    async fn race<F: Future>(&self, future: F) -> Result<F::Output, RequestError> {
        if self.is_cancelled() {
            return Err(RequestError::Cancelled);
        }
        let cancelled = self.cancelled();
        struct RaceFuture<A, B> {
            cancel: A,
            work: B,
        }
        impl<A: Future<Output = ()>, B: Future> Future for RaceFuture<A, B> {
            type Output = Option<B::Output>;
            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
                // SAFETY: neither field is moved out after being pinned.
                let this = unsafe { self.get_unchecked_mut() };
                if let Poll::Ready(()) = unsafe { Pin::new_unchecked(&mut this.cancel) }.poll(cx) {
                    return Poll::Ready(None);
                }
                match unsafe { Pin::new_unchecked(&mut this.work) }.poll(cx) {
                    Poll::Ready(out) => Poll::Ready(Some(out)),
                    Poll::Pending => Poll::Pending,
                }
            }
        }
        match (RaceFuture { cancel: cancelled, work: future }).await {
            Some(out) => Ok(out),
            None => Err(RequestError::Cancelled),
        }
    }
}

#[derive(Clone)]
pub struct ApiOrigins {
    pub academic: String,
    pub sso: String,
    #[cfg(test)]
    pub allow_http_loopback: bool,
}

impl ApiOrigins {
    pub fn production() -> Self {
        Self {
            academic: format!("https://{ACADEMIC_DOMAIN}"),
            sso: format!("https://{SSO_DOMAIN}"),
            #[cfg(test)]
            allow_http_loopback: false,
        }
    }

    fn is_allowed_url(&self, url: &Url) -> bool {
        if !url.username().is_empty() || url.password().is_some() {
            return false;
        }
        let origin = url.origin().ascii_serialization();
        if origin == self.academic || origin == self.sso {
            #[cfg(test)]
            if self.allow_http_loopback {
                return matches!(url.scheme(), "http" | "https");
            }
            return url.scheme() == "https" && url.port_or_known_default() == Some(443);
        }
        false
    }

    fn is_sso_url(&self, url: &Url) -> bool {
        url.origin().ascii_serialization() == self.sso
    }

    fn is_academic_url(&self, url: &Url) -> bool {
        url.origin().ascii_serialization() == self.academic
    }

    #[cfg(test)]
    fn test_domain_override(&self, url: &Url) -> Option<&'static str> {
        if !self.allow_http_loopback {
            return None;
        }
        let origin = url.origin().ascii_serialization();
        if origin == self.academic {
            Some(ACADEMIC_DOMAIN)
        } else if origin == self.sso {
            Some(SSO_DOMAIN)
        } else {
            None
        }
    }

    #[cfg(not(test))]
    fn test_domain_override(&self, _url: &Url) -> Option<&'static str> {
        None
    }

    #[cfg(test)]
    fn allow_insecure_cookie(&self) -> bool {
        self.allow_http_loopback
    }

    #[cfg(not(test))]
    fn allow_insecure_cookie(&self) -> bool {
        false
    }

    fn cookie_header_for_url(&self, jar: &CookieJar, url: &Url, now: i64) -> Option<String> {
        #[cfg(test)]
        if self.allow_http_loopback {
            let domain = self.test_domain_override(url)?;
            return jar.cookie_header_for_domain_path(url.path(), true, now, Some(domain));
        }
        jar.cookie_header_for_url(url, now, self.allow_insecure_cookie())
    }
}

pub struct ProgressUpdate {
    pub stage: &'static str,
    pub message: String,
    pub step: u32,
    pub total_steps: u32,
}

pub enum ApiOutcome {
    Success(Value),
    CreditCaptured {
        capture: Value,
        directory: PathBuf,
    },
    NeedsLogin {
        reason: String,
    },
    FallbackToWebView {
        reason: String,
    },
    Cancelled,
    Failed(String),
}

enum RequestError {
    SessionExpired(Option<u16>),
    RateLimited,
    DisallowedRedirect,
    Cancelled,
    Transport(String, ErrorCode),
    Http(u16),
    Parse(String),
    Grade(String, ErrorCode),
    Snapshot(std::io::Error),
    AllLeavesFailed(Option<ErrorCode>, Option<u16>),
    Protocol(String),
}

impl RequestError {
    fn transport(error: reqwest::Error, message: &str) -> Self {
        let code = if error.is_timeout() { ErrorCode::Timeout } else { ErrorCode::NetworkUnavailable };
        Self::Transport(message.into(), code)
    }

    fn status(&self) -> Option<u16> {
        match self {
            Self::RateLimited => Some(904),
            Self::Http(status) => Some(*status),
            Self::SessionExpired(status) | Self::AllLeavesFailed(_, status) => *status,
            _ => None,
        }
    }

    fn diagnostic_code(&self) -> Option<ErrorCode> {
        Some(match self {
            Self::SessionExpired(Some(429 | 904)) => ErrorCode::RateLimited,
            Self::SessionExpired(Some(400..=599)) => ErrorCode::HttpError,
            Self::SessionExpired(_) => ErrorCode::SessionExpired,
            Self::AllLeavesFailed(code, _) => return *code,
            Self::RateLimited => ErrorCode::RateLimited,
            Self::DisallowedRedirect => ErrorCode::PermissionDenied,
            Self::Transport(_, code) | Self::Grade(_, code) => *code,
            Self::Http(429) => ErrorCode::RateLimited,
            Self::Http(_) => ErrorCode::HttpError,
            Self::Parse(_) => ErrorCode::ParseFailed,
            Self::Snapshot(error) => write_error(error),
            Self::Protocol(_) => ErrorCode::InvalidResponse,
            Self::Cancelled => return None,
        })
    }
}

struct ApiResponse {
    status: u16,
    url: Url,
    headers: HeaderMap,
    body: Vec<u8>,
}

struct ApiSession {
    client: Client,
    origins: ApiOrigins,
    vault: SessionVault,
    vault_epoch: u64,
    jar: CookieJar,
    keep_login: bool,
    renew_attempted: bool,
    cancel: CancelToken,
}

impl ApiSession {
    fn new(
        origins: ApiOrigins,
        vault: SessionVault,
        vault_epoch: u64,
        initial_jar: Option<CookieJar>,
        keep_login: bool,
        cancel: CancelToken,
    ) -> Result<Self, String> {
        let jar = initial_jar.unwrap_or_else(|| vault.load().unwrap_or_else(|_| CookieJar::new()));
        let mut builder = Client::builder()
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15")
            .timeout(REQUEST_TIMEOUT)
            .redirect(redirect::Policy::none());
        #[cfg(not(test))]
        {
            builder = builder.https_only(true);
        }
        #[cfg(test)]
        if !origins.allow_http_loopback {
            builder = builder.https_only(true);
        }
        let client = builder
            .build()
            .map_err(|_| "无法初始化教务接口客户端".to_string())?;
        Ok(Self {
            client,
            origins,
            vault,
            vault_epoch,
            jar,
            keep_login,
            renew_attempted: false,
            cancel,
        })
    }

    fn persist_jar(&self) {
        if self.keep_login {
            let _ = self.vault.save_if_epoch(&self.jar, self.vault_epoch);
        }
    }

    async fn send_once(
        &mut self,
        method: Method,
        url: &Url,
        form_body: Option<&str>,
        ajax: bool,
        max_bytes: usize,
    ) -> Result<ApiResponse, RequestError> {
        if self.cancel.is_cancelled() {
            return Err(RequestError::Cancelled);
        }
        if !self.origins.is_allowed_url(url) {
            return Err(RequestError::DisallowedRedirect);
        }
        let mut req = self.client.request(method, url.as_str());
        if ajax {
            req = req.header("X-Requested-With", "XMLHttpRequest");
        }
        if let Some(body) = form_body {
            req = req
                .header(
                    header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded;charset=UTF-8",
                )
                .body(body.to_string());
        }
        let now = chrono::Utc::now().timestamp();
        if let Some(cookie_header) = self.origins.cookie_header_for_url(&self.jar, url, now) {
            if let Ok(value) = HeaderValue::from_str(&cookie_header) {
                req = req.header(header::COOKIE, value);
            }
        }
        let response = self
            .cancel
            .race(req.send())
            .await?
            .map_err(|error| RequestError::transport(error, "访问教务接口失败或超时，请检查校园网或 VPN"))?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let set_cookies: Vec<&str> = headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        if !set_cookies.is_empty() {
            self.jar.apply_set_cookie_headers(
                url,
                set_cookies,
                now,
                self.origins.test_domain_override(url),
            );
        }

        if response
            .content_length()
            .is_some_and(|len| len > max_bytes as u64)
        {
            return Err(RequestError::Protocol("教务响应超过安全大小限制".into()));
        }
        let mut body = Vec::new();
        let mut response = response;
        loop {
            let chunk = self
                .cancel
                .race(response.chunk())
                .await?
                .map_err(|error| RequestError::transport(error, "读取教务响应中断"))?;
            let Some(chunk) = chunk else {
                break;
            };
            if chunk.len() > max_bytes.saturating_sub(body.len()) {
                return Err(RequestError::Protocol("教务响应超过安全大小限制".into()));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(ApiResponse {
            status,
            url: url.clone(),
            headers,
            body,
        })
    }

    async fn request_with_renew(
        &mut self,
        method: Method,
        url: &Url,
        form_body: Option<&str>,
        ajax: bool,
        max_bytes: usize,
        on_progress: &mut impl FnMut(ProgressUpdate),
        step: u32,
        total_steps: u32,
    ) -> Result<ApiResponse, RequestError> {
        loop {
            let resp = self
                .send_once(method.clone(), url, form_body, ajax, max_bytes)
                .await?;
            match self.classify_response(&resp) {
                Ok(()) => return Ok(resp),
                Err(RequestError::SessionExpired(_)) if !self.renew_attempted => {
                    self.renew_attempted = true;
                    on_progress(ProgressUpdate {
                        stage: "login",
                        message: "教务会话已过期，正在通过统一身份认证静默续签…".into(),
                        step,
                        total_steps,
                    });
                    if let Some(op) = &self.cancel.diagnostics {
                        op.event(Stage::Renewal, Outcome::Retry, Channel::Api, Some(ErrorCode::SessionExpired), Some(resp.status), None);
                    }
                    let started = Instant::now();
                    let renewed = self.silent_sso_renew().await;
                    if let Some(op) = &self.cancel.diagnostics {
                        let (outcome, error) = match &renewed {
                            Ok(()) => (Outcome::Succeeded, None),
                            Err(RequestError::Cancelled) => (Outcome::Cancelled, None),
                            Err(error) => (Outcome::Failed, error.diagnostic_code()),
                        };
                        let status = renewed.as_ref().err().and_then(RequestError::status);
                        op.event(Stage::Renewal, outcome, Channel::Api, error, status, Some(started));
                    }
                    renewed?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn classify_response(&self, resp: &ApiResponse) -> Result<(), RequestError> {
        if resp.status == 901 {
            return Err(RequestError::SessionExpired(Some(resp.status)));
        }
        if resp.status == 904 {
            return Err(RequestError::RateLimited);
        }
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            let location = resp
                .headers
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if let Ok(target) = resp.url.join(location) {
                if !self.origins.is_allowed_url(&target) {
                    return Err(RequestError::DisallowedRedirect);
                }
                if self.origins.is_sso_url(&target)
                    || target.path().contains("login_slogin.html")
                    || target.path().contains("/login")
                {
                    return Err(RequestError::SessionExpired(Some(resp.status)));
                }
            }
            return Err(RequestError::Protocol("教务接口返回了意外的重定向".into()));
        }
        if resp.status == 200 && looks_like_login_html(&resp.body, &resp.headers) {
            return Err(RequestError::SessionExpired(Some(resp.status)));
        }
        if !(200..300).contains(&resp.status) {
            return Err(RequestError::Http(resp.status));
        }
        Ok(())
    }

    async fn silent_sso_renew(&mut self) -> Result<(), RequestError> {
        let mut current = Url::parse(&format!("{}/", self.origins.academic))
            .map_err(|_| RequestError::Protocol("教务入口地址无效".into()))?;
        let mut returned_to_academic = false;

        for _ in 0..MAX_REDIRECT_HOPS {
            let resp = self
                .send_once(Method::GET, &current, None, false, MAX_JSON_BYTES)
                .await?;
            if resp.status == 904 {
                return Err(RequestError::RateLimited);
            }
            if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                let Some(location) = resp
                    .headers
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                else {
                    return Err(RequestError::Protocol("续签重定向缺少目标地址".into()));
                };
                let next = resp
                    .url
                    .join(location)
                    .map_err(|_| RequestError::DisallowedRedirect)?;
                if !self.origins.is_allowed_url(&next) {
                    return Err(RequestError::DisallowedRedirect);
                }
                current = next;
                continue;
            }
            if self.origins.is_sso_url(&resp.url) {
                return Err(RequestError::SessionExpired(Some(resp.status)));
            }
            if self.origins.is_academic_url(&resp.url)
                && resp.status == 200
                && !looks_like_login_html(&resp.body, &resp.headers)
            {
                returned_to_academic = true;
                break;
            }
            return Err(RequestError::SessionExpired(Some(resp.status)));
        }

        if !returned_to_academic {
            return Err(RequestError::SessionExpired(None));
        }

        // 用轻量业务接口确认会话已经可用。
        let check_post = self.url(SESSION_CHECK_POST_PATH)?;
        let post_resp = self
            .send_once(Method::POST, &check_post, Some(""), true, MAX_JSON_BYTES)
            .await?;
        if post_resp.status != 200 || looks_like_login_html(&post_resp.body, &post_resp.headers) {
            let check_get = self.url(SESSION_CHECK_GET_PATH)?;
            let get_resp = self
                .send_once(Method::GET, &check_get, None, false, MAX_JSON_BYTES)
                .await?;
            if get_resp.status != 200 || looks_like_login_html(&get_resp.body, &get_resp.headers) {
                return Err(RequestError::SessionExpired(Some(get_resp.status)));
            }
        }
        self.persist_jar();
        Ok(())
    }

    fn url(&self, path_and_query: &str) -> Result<Url, RequestError> {
        Url::parse(&format!("{}{path_and_query}", self.origins.academic))
            .map_err(|_| RequestError::Protocol("教务接口地址无效".into()))
    }
}

fn looks_like_login_html(body: &[u8], headers: &HeaderMap) -> bool {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let sample_end = utf8_floor(body, 16_384);
    let text = String::from_utf8_lossy(&body[..sample_end]).to_ascii_lowercase();
    if ct.contains("json") && !text.trim_start().starts_with('<') {
        return false;
    }
    let looks_html = ct.contains("html") || text.contains("<html") || text.contains("<!doctype html");
    if !looks_html {
        return false;
    }
    let has_form_field = text.contains("id=\"yhm\"")
        || text.contains("name=\"yhm\"")
        || text.contains("id=\"mm\"")
        || text.contains("name=\"mm\"")
        || text.contains("type=\"password\"")
        || text.contains("type='password'");
    let has_login_form = text.contains("<form")
        && (text.contains("login_slogin.html") || text.contains("sso.qlu.edu.cn"));
    has_form_field
        || has_login_form
        || text.contains("unified authentication")
        || text.contains("cas/login")
}

fn utf8_floor(bytes: &[u8], max_len: usize) -> usize {
    let mut end = bytes.len().min(max_len);
    while end > 0 && (bytes[end - 1] & 0b1100_0000) == 0b1000_0000 {
        end -= 1;
    }
    if end > 0 && end < bytes.len() {
        let lead = bytes[end - 1];
        if lead >= 0b1100_0000 {
            end -= 1;
        }
    }
    end
}

fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut end = index.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn ceil_char_boundary(text: &str, index: usize) -> usize {
    let mut start = index.min(text.len());
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    start
}

fn encode_form_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{byte:02X}");
            }
        }
    }
    out
}

fn encode_form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode_form_component(k), encode_form_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn edge_trim(value: &str) -> &str {
    value.trim_start_matches('\u{feff}').trim()
}

fn parse_json_bytes(bytes: &[u8]) -> serde_json::Result<Value> {
    let stripped = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    serde_json::from_slice(stripped)
}

fn value_as_trimmed_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => edge_trim(s).to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run_task(
    request: &Request,
    vault: SessionVault,
    vault_epoch: u64,
    initial_jar: Option<CookieJar>,
    credit_store: CreditRulesStore,
    keep_login: bool,
    cancel: CancelToken,
    mut on_progress: impl FnMut(ProgressUpdate),
) -> ApiOutcome {
    run_task_with_origins(
        ApiOrigins::production(),
        request,
        vault,
        vault_epoch,
        initial_jar,
        credit_store,
        keep_login,
        cancel,
        &mut on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_task_with_origins(
    origins: ApiOrigins,
    request: &Request,
    vault: SessionVault,
    vault_epoch: u64,
    initial_jar: Option<CookieJar>,
    credit_store: CreditRulesStore,
    keep_login: bool,
    cancel: CancelToken,
    on_progress: &mut impl FnMut(ProgressUpdate),
) -> ApiOutcome {
    let diagnostics = cancel.diagnostics.clone();
    let started = Instant::now();
    if let Some(op) = &diagnostics {
        op.event(Stage::Query, Outcome::Started, Channel::Api, None, None, None);
    }
    let mut session = match ApiSession::new(origins, vault, vault_epoch, initial_jar, keep_login, cancel) {
        Ok(session) => session,
        Err(reason) => {
            if let Some(op) = &diagnostics {
                op.event(Stage::Query, Outcome::Fallback, Channel::Api, Some(ErrorCode::Unexpected), None, Some(started));
            }
            return ApiOutcome::FallbackToWebView { reason };
        }
    };
    let result = match request {
        Request::Schedule(options) => fetch_schedule(&mut session, options, on_progress).await,
        Request::Grade(options) => fetch_grade_export(&mut session, options, on_progress).await,
        Request::Credit => fetch_credit_report(&mut session, &credit_store, on_progress).await,
    };
    if let Some(op) = &diagnostics {
        let record = |stage, event, error, status| {
            op.finish_query(stage, event, Channel::Api, error, status, started);
        };
        match &result {
            Ok(ApiOutcome::CreditCaptured { capture, .. }) => op.credit_capture(Channel::Api, capture, started),
            Ok(ApiOutcome::Success(_)) => {
                let stage = if matches!(request, Request::Grade(_)) { Stage::Export } else { Stage::Collect };
                record(stage, Outcome::Succeeded, None, None);
            }
            Ok(ApiOutcome::FallbackToWebView { .. }) => {
                record(Stage::Query, Outcome::Fallback, Some(ErrorCode::InvalidResponse), None);
            }
            Ok(ApiOutcome::Failed(_)) => {
                record(Stage::Query, Outcome::Failed, Some(ErrorCode::EmptyResult), None);
            }
            Ok(ApiOutcome::NeedsLogin { .. }) => {
                record(Stage::Authentication, Outcome::Fallback, Some(ErrorCode::SessionExpired), None);
            }
            Ok(ApiOutcome::Cancelled) | Err(RequestError::Cancelled) => {
                record(Stage::Query, Outcome::Cancelled, None, None);
            }
            Err(error) => {
                let (stage, outcome) = match error {
                    RequestError::Transport(..) | RequestError::DisallowedRedirect => (Stage::Query, Outcome::Failed),
                    RequestError::Snapshot(_) => (Stage::Save, Outcome::Failed),
                    RequestError::Grade(..) => (Stage::Export, Outcome::Fallback),
                    RequestError::Parse(_) => (Stage::Parse, Outcome::Fallback),
                    _ => (Stage::Query, Outcome::Fallback),
                };
                record(stage, outcome, error.diagnostic_code(), error.status());
            }
        }
    }
    match result {
        Ok(outcome) => {
            session.persist_jar();
            outcome
        }
        Err(RequestError::Cancelled) => ApiOutcome::Cancelled,
        Err(RequestError::SessionExpired(_)) => ApiOutcome::NeedsLogin {
            reason: "本地登录态已失效，请在教务窗口登录后自动继续快速接口".into(),
        },
        Err(RequestError::AllLeavesFailed(..)) => ApiOutcome::FallbackToWebView {
            reason: "所有培养方案课程节点均读取失败，正在切换浏览器通道".into(),
        },
        Err(RequestError::RateLimited) => ApiOutcome::FallbackToWebView {
            reason: "教务系统触发限流（HTTP 904），正在切换浏览器通道".into(),
        },
        Err(RequestError::DisallowedRedirect) => ApiOutcome::Failed("检测到未授权的重定向，已拒绝发送登录凭据".into()),
        Err(RequestError::Transport(message, _)) => ApiOutcome::Failed(message),
        Err(RequestError::Snapshot(error)) => ApiOutcome::Failed(error.to_string()),
        Err(RequestError::Http(status)) => ApiOutcome::FallbackToWebView {
            reason: format!("教务接口返回 HTTP {status}，正在切换浏览器通道"),
        },
        Err(RequestError::Protocol(message) | RequestError::Parse(message) | RequestError::Grade(message, _)) => ApiOutcome::FallbackToWebView {
            reason: format!("{message}，正在切换浏览器通道"),
        },
    }
}

async fn fetch_schedule(
    session: &mut ApiSession,
    options: &ScheduleOptions,
    on_progress: &mut impl FnMut(ProgressUpdate),
) -> Result<ApiOutcome, RequestError> {
    let total_steps = 3;
    on_progress(ProgressUpdate {
        stage: "environment",
        message: "正在检查本地教务会话…".into(),
        step: 1,
        total_steps,
    });
    let (mut xnm, mut xqm) = resolve_schedule_term_codes(options);
    if xnm.is_none() || xqm.is_none() {
        let probe_url = session.url(SCHEDULE_PROBE_PATH)?;
        match session
            .request_with_renew(Method::POST, &probe_url, Some(""), true, MAX_JSON_BYTES, on_progress, 1, total_steps)
            .await
        {
            Ok(resp) => {
                if let Ok(json_val) = parse_json_bytes(&resp.body) {
                    let probe_xnm = value_as_trimmed_string(json_val.get("xnm"));
                    let probe_xqm = value_as_trimmed_string(json_val.get("xqm"));
                    if xnm.is_none() && probe_xnm.len() == 4 && probe_xnm.bytes().all(|b| b.is_ascii_digit()) {
                        xnm = Some(probe_xnm);
                    }
                    if xqm.is_none() && matches!(probe_xqm.as_str(), "3" | "12") {
                        xqm = Some(probe_xqm);
                    }
                }
            }
            Err(
                error @ (RequestError::Cancelled
                | RequestError::DisallowedRedirect
                | RequestError::SessionExpired(_)
                | RequestError::RateLimited),
            ) => return Err(error),
            Err(_) => {}
        }
    }
    let now = chrono::Local::now();
    let default_year = if now.format("%m").to_string().parse::<u32>().unwrap_or(1) >= 8 {
        now.format("%Y").to_string()
    } else {
        (now.format("%Y").to_string().parse::<i32>().unwrap_or(2026) - 1).to_string()
    };
    let xnm = xnm.unwrap_or(default_year);
    let xqm = xqm.unwrap_or_else(|| {
        if now.format("%m").to_string().parse::<u32>().unwrap_or(1) >= 8 {
            "3".into()
        } else {
            "12".into()
        }
    });

    on_progress(ProgressUpdate {
        stage: "query",
        message: format!(
            "正在拉取 {}-{} 学年第 {} 学期课表…",
            xnm,
            xnm.parse::<u32>().unwrap_or(0) + 1,
            if xqm == "12" { 2 } else { 1 }
        ),
        step: 2,
        total_steps,
    });
    let url = session.url(SCHEDULE_API_PATH)?;
    let form = encode_form(&[
        ("xnm", &xnm),
        ("xqm", &xqm),
        ("kzlx", "ck"),
        ("xsdm", ""),
        ("kclbdm", ""),
        ("kclxdm", ""),
    ]);
    let resp = session
        .request_with_renew(Method::POST, &url, Some(&form), true, MAX_JSON_BYTES, on_progress, 2, total_steps)
        .await?;

    on_progress(ProgressUpdate {
        stage: "validate",
        message: "正在校验课表数据…".into(),
        step: 3,
        total_steps,
    });
    let raw: Value = parse_json_bytes(&resp.body)
        .map_err(|_| RequestError::Parse("课表接口返回非 JSON 数据".into()))?;
    let kb_list = raw
        .get("kbList")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| RequestError::Protocol("课表接口响应缺少 kbList".into()))?;
    let sjk_list = raw
        .get("sjkList")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if kb_list.is_empty() && sjk_list.is_empty() {
        return Ok(ApiOutcome::Failed("所选学期暂无课程安排".into()));
    }

    // 仅保留学年与学期元数据，绝不向前端/本地透传 xsxx 中的学号、姓名等个人信息。
    let mut xsxx_clean = Map::new();
    if let Some(xsxx) = raw.get("xsxx").and_then(Value::as_object) {
        for key in ["XNM", "XQM", "XNMC", "XQMMC"] {
            if let Some(val) = xsxx.get(key) {
                xsxx_clean.insert(key.to_string(), val.clone());
            }
        }
    }
    let academic_year = format!("{}-{}", xnm, xnm.parse::<u32>().unwrap_or(0) + 1);
    let semester = if xqm == "12" { "2" } else { "1" };
    let api_payload = json!({
        "academicYear": academic_year,
        "semester": semester,
        "xsxx": xsxx_clean,
        "zs": raw.get("zs").cloned().unwrap_or(Value::Null),
        "kbList": kb_list,
        "sjkList": sjk_list,
    });
    Ok(ApiOutcome::Success(json!({
        "kind": "qlu-api",
        "fileName": format!("教务接口课表_{academic_year}_第{semester}学期"),
        "api": api_payload,
    })))
}

fn resolve_schedule_term_codes(options: &ScheduleOptions) -> (Option<String>, Option<String>) {
    let xnm = options.academic_year.as_deref().and_then(|raw| {
        let trimmed = raw.trim();
        let start = trimmed.split('-').next().unwrap_or(trimmed);
        (start.len() == 4 && start.bytes().all(|b| b.is_ascii_digit())).then(|| start.to_string())
    });
    let xqm = options.semester.as_deref().and_then(|raw| match raw.trim() {
        "3" | "1" => Some("3".to_string()),
        "12" | "2" => Some("12".to_string()),
        _ => None,
    });
    (xnm, xqm)
}

async fn fetch_grade_export(
    session: &mut ApiSession,
    options: &GradeOptions,
    on_progress: &mut impl FnMut(ProgressUpdate),
) -> Result<ApiOutcome, RequestError> {
    let total_steps = 3;
    let xnm = &options.academic_year[..4];
    let term_num: u8 = if matches!(options.semester.as_str(), "3" | "1") { 1 } else { 2 };
    let attempts = [
        options.semester.as_str(),
        if term_num == 1 { "1" } else { "2" },
    ];
    let url = session.url(GRADE_EXPORT_PATH)?;

    for (idx, xqm) in attempts.into_iter().enumerate() {
        on_progress(ProgressUpdate {
            stage: "query",
            message: if idx == 0 {
                format!("正在直接导出 {} 第 {} 学期分项成绩…", options.academic_year, term_num)
            } else {
                "正在使用兼容学期代码重试导出…".into()
            },
            step: 1,
            total_steps,
        });
        let mut fields: Vec<(&str, &str)> = vec![
            ("gnmkdmKey", "N305005"),
            ("xnm", xnm),
            ("xqm", xqm),
            ("dcclbh", "JW_N305005_GLY"),
        ];
        for col in EXPORT_COLUMNS {
            fields.push(("exportModel.selectCol", col));
        }
        fields.push(("exportModel.exportWjgs", "xls"));
        fields.push(("fileName", "成绩单"));
        let form = encode_form(&fields);

        let resp = session
            .request_with_renew(Method::POST, &url, Some(&form), true, MAX_WORKBOOK_BYTES, on_progress, 2, total_steps)
            .await?;

        on_progress(ProgressUpdate {
            stage: "validate",
            message: "正在校验导出的 Excel 文件…".into(),
            step: 2,
            total_steps,
        });
        let extension = workbook::export_extension(&resp.body)
            .map_err(|_| RequestError::Grade("导出接口未返回有效的 Excel 文件".into(), ErrorCode::InvalidData))?;
        let stamp = Local::now().format("%Y%m%d_%H%M%S_%3f");
        let file = options.output_dir.join(format!(
            "齐鲁工业大学分项成绩_{}_第{term_num}学期_{stamp}.{extension}",
            options.academic_year
        ));
        let diagnostics = session.cancel.diagnostics.as_ref().map(|op| (op, Channel::Api));
        match workbook::save_grade_export(&file, &resp.body, term_num, idx == 0, diagnostics) {
            Ok(()) => {
                on_progress(ProgressUpdate {
                    stage: "save",
                    message: "成绩文件已保存".into(),
                    step: 3,
                    total_steps,
                });
                return Ok(ApiOutcome::Success(json!({ "path": file })));
            }
            Err(GradeExportError::SemesterMismatch) if idx == 0 => continue,
            Err(GradeExportError::SemesterMismatch) => {
                return Err(RequestError::Grade("导出的成绩文件学期与所选学期不一致".into(), ErrorCode::InvalidData));
            }
            Err(error) => return Err(RequestError::Grade(error.to_string(), error.code())),
        }
    }
    Err(RequestError::Protocol("未能完成分项成绩导出".into()))
}

struct AcademicHiddenParams {
    xh_id: String,
    cjlrxn: String,
    cjlrxq: String,
    bkcjlrxn: String,
    bkcjlrxq: String,
    xscjcxkz: String,
    cjcxkzzt: String,
    cjztkz: String,
    cjzt: String,
}

impl AcademicHiddenParams {
    fn extra_pairs(&self) -> [(&'static str, &str); 8] {
        [
            ("cjlrxn", &self.cjlrxn),
            ("cjlrxq", &self.cjlrxq),
            ("bkcjlrxn", &self.bkcjlrxn),
            ("bkcjlrxq", &self.bkcjlrxq),
            ("xscjcxkz", &self.xscjcxkz),
            ("cjcxkzzt", &self.cjcxkzzt),
            ("cjztkz", &self.cjztkz),
            ("cjzt", &self.cjzt),
        ]
    }
}

struct ParsedAcademicNode {
    id: String,
    parent_id: Option<String>,
    label: String,
    relation_code: String,
    course_attr: String,
    is_leaf: bool,
    required_credits: Option<f64>,
    earned_credits: Option<f64>,
    passed_flag: Option<bool>,
    course_groups: Vec<String>,
}

struct ParsedAcademicIndex {
    generated_at: String,
    summary_counts: Map<String, Value>,
    nodes: Vec<ParsedAcademicNode>,
    has_outside: bool,
    has_innovation: bool,
    hidden: AcademicHiddenParams,
}

async fn fetch_credit_report(
    session: &mut ApiSession,
    credit_store: &CreditRulesStore,
    on_progress: &mut impl FnMut(ProgressUpdate),
) -> Result<ApiOutcome, RequestError> {
    let total_steps = 4;
    let mut warnings = Vec::<String>::new();

    // ① 拉取学业情况主页 HTML
    on_progress(ProgressUpdate {
        stage: "index",
        message: "正在获取学业情况查询页面…".into(),
        step: 1,
        total_steps,
    });
    let index_url = session.url(ACADEMIC_PROGRESS_INDEX_PATH)?;
    let index_resp = session
        .request_with_renew(
            Method::GET,
            &index_url,
            None,
            false,
            MAX_JSON_BYTES,
            on_progress,
            1,
            total_steps,
        )
        .await?;

    // ② 内存解析培养方案树（原始 HTML 与隐藏学号仅停留内存，绝不落盘或透传）
    on_progress(ProgressUpdate {
        stage: "tree",
        message: "正在解析培养方案树…".into(),
        step: 2,
        total_steps,
    });
    let html = String::from_utf8_lossy(&index_resp.body);
    let parsed = parse_academic_progress_index_html(&html);
    drop(html);
    drop(index_resp);
    if parsed.nodes.is_empty() {
        return Err(RequestError::Parse("未解析到培养方案节点".into()));
    }

    let ParsedAcademicIndex {
        generated_at,
        summary_counts,
        nodes: parsed_nodes,
        has_outside,
        has_innovation,
        hidden,
    } = parsed;

    let has_child: HashSet<String> = parsed_nodes
        .iter()
        .filter_map(|node| node.parent_id.clone())
        .collect();
    let leaf_indices: Vec<usize> = parsed_nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| {
            node.is_leaf || (!has_child.contains(&node.id) && !node.course_attr.is_empty())
        })
        .map(|(index, _)| index)
        .collect();

    // ③ 逐叶子节点拉取课程明细及计划外/创新创业区块
    let mut node_courses: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut leaf_failed = 0usize;
    let mut first_failure = None;
    let kcxx_url = session.url(ACADEMIC_PROGRESS_KCXX_PATH)?;
    let fkcxx_url = session.url(ACADEMIC_PROGRESS_FKCXX_PATH)?;

    for (pos, &node_idx) in leaf_indices.iter().enumerate() {
        let node = &parsed_nodes[node_idx];
        on_progress(ProgressUpdate {
            stage: "courses",
            message: format!(
                "正在读取培养方案课程（{}/{}）：{}",
                pos + 1,
                leaf_indices.len(),
                node.label
            ),
            step: 3,
            total_steps,
        });
        let target_url = if node.course_attr == "1" {
            &kcxx_url
        } else {
            &fkcxx_url
        };
        let body = encode_form(&[
            ("fromXh_id", ""),
            ("xfyqjd_id", &node.id),
            ("xh_id", &hidden.xh_id),
        ]);
        match fetch_academic_json_array(
            session,
            target_url,
            &body,
            on_progress,
            3,
            total_steps,
        )
        .await
        {
            Ok(list) => {
                let courses = list.iter().filter_map(map_raw_academic_course).collect();
                node_courses.insert(node.id.clone(), courses);
            }
            Err(
                error @ (RequestError::Cancelled
                | RequestError::SessionExpired(_)
                | RequestError::RateLimited
                | RequestError::DisallowedRedirect),
            ) => return Err(error),
            Err(error) => {
                first_failure.get_or_insert_with(|| RequestError::AllLeavesFailed(error.diagnostic_code(), error.status()));
                leaf_failed += 1;
            }
        }
    }

    if leaf_failed == leaf_indices.len() {
        if let Some(error) = first_failure {
            return Err(error);
        }
    }
    if leaf_failed > 0 {
        warnings.push(format!(
            "部分培养方案节点的课程明细读取失败（共 {leaf_failed} 个），结果可能不完整。"
        ));
    }

    let mut outside_courses = Vec::new();
    if has_outside {
        on_progress(ProgressUpdate {
            stage: "courses",
            message: "正在读取计划外课程…".into(),
            step: 3,
            total_steps,
        });
        let mut pairs: Vec<(&str, &str)> = vec![
            ("fromXh_id", ""),
            ("xfyqjd_id", "qtkcxfyq"),
            ("xh_id", &hidden.xh_id),
        ];
        pairs.extend_from_slice(&hidden.extra_pairs());
        let body = encode_form(&pairs);
        match fetch_academic_json_array(session, &kcxx_url, &body, on_progress, 3, total_steps)
            .await
        {
            Ok(list) => {
                outside_courses = list.iter().filter_map(map_raw_academic_course).collect();
            }
            Err(
                error @ (RequestError::Cancelled
                | RequestError::SessionExpired(_)
                | RequestError::RateLimited
                | RequestError::DisallowedRedirect),
            ) => return Err(error),
            Err(_) => {
                warnings.push("计划外「其他课程」读取失败，结果可能不完整。".into());
            }
        }
    }

    let mut innovation_items = Vec::new();
    if has_innovation {
        on_progress(ProgressUpdate {
            stage: "courses",
            message: "正在读取创新创业情况…".into(),
            step: 3,
            total_steps,
        });
        let mut pairs: Vec<(&str, &str)> = vec![
            ("fromXh_id", ""),
            ("xfyqjd_id", "cxcyqkxfyq"),
            ("xh_id", &hidden.xh_id),
        ];
        pairs.extend_from_slice(&hidden.extra_pairs());
        let body = encode_form(&pairs);
        match fetch_academic_json_array(session, &kcxx_url, &body, on_progress, 3, total_steps)
            .await
        {
            Ok(list) => {
                innovation_items = list.iter().filter_map(map_raw_innovation_item).collect();
            }
            Err(
                error @ (RequestError::Cancelled
                | RequestError::SessionExpired(_)
                | RequestError::RateLimited
                | RequestError::DisallowedRedirect),
            ) => return Err(error),
            Err(_) => {
                warnings.push("「创新创业情况」读取失败，结果可能不完整。".into());
            }
        }
    }

    drop(hidden);
    if session.cancel.is_cancelled() {
        return Err(RequestError::Cancelled);
    }

    // ④ 脱敏校验并加密保存本地快照
    on_progress(ProgressUpdate {
        stage: "save",
        message: "正在校验并加密保存学业进度快照…".into(),
        step: 4,
        total_steps,
    });
    let mut nodes_json = Vec::with_capacity(parsed_nodes.len());
    for node in parsed_nodes {
        let courses = node_courses.remove(&node.id).unwrap_or_default();
        nodes_json.push(json!({
            "id": node.id,
            "parentId": node.parent_id,
            "label": node.label,
            "relationCode": node.relation_code,
            "courseAttr": node.course_attr,
            "isLeaf": node.is_leaf,
            "requiredCredits": node.required_credits,
            "earnedCredits": node.earned_credits,
            "passedFlag": node.passed_flag,
            "courseGroups": node.course_groups,
            "courses": courses,
        }));
    }

    let mut raw_capture = Map::new();
    raw_capture.insert("schemaVersion".into(), Value::Number(2.into()));
    raw_capture.insert("generatedAt".into(), Value::String(generated_at));
    raw_capture.insert(
        "capturedAt".into(),
        Value::String(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    );
    if !summary_counts.is_empty() {
        raw_capture.insert("summaryCounts".into(), Value::Object(summary_counts));
    }
    raw_capture.insert("nodes".into(), Value::Array(nodes_json));
    raw_capture.insert("outsideCourses".into(), Value::Array(outside_courses));
    raw_capture.insert("innovationItems".into(), Value::Array(innovation_items));
    raw_capture.insert(
        "warnings".into(),
        Value::Array(warnings.into_iter().map(Value::String).collect()),
    );

    let capture = credit_store
        .save_progress_snapshot(&Value::Object(raw_capture))
        .map_err(RequestError::Snapshot)?;
    Ok(ApiOutcome::CreditCaptured {
        capture,
        directory: credit_store.directory.clone(),
    })
}

async fn fetch_academic_json_array(
    session: &mut ApiSession,
    url: &Url,
    form_body: &str,
    on_progress: &mut impl FnMut(ProgressUpdate),
    step: u32,
    total_steps: u32,
) -> Result<Vec<Value>, RequestError> {
    let resp = session
        .request_with_renew(
            Method::POST,
            url,
            Some(form_body),
            true,
            MAX_JSON_BYTES,
            on_progress,
            step,
            total_steps,
        )
        .await?;
    let value: Value = parse_json_bytes(&resp.body)
        .map_err(|_| RequestError::Parse("教务课程列表返回非 JSON 数据".into()))?;
    match value {
        Value::Array(list) => Ok(list),
        _ => Err(RequestError::Protocol("教务课程列表响应格式异常".into())),
    }
}

fn first_non_empty_field(obj: &Map<String, Value>, keys: &[&str]) -> String {
    for &key in keys {
        let val = value_as_trimmed_string(obj.get(key));
        if !val.is_empty() {
            return val;
        }
    }
    String::new()
}

fn parse_non_neg_number(raw: &str) -> Option<f64> {
    let trimmed = edge_trim(raw);
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| (v * 100.0).round() / 100.0)
}

fn map_raw_academic_course(entry: &Value) -> Option<Value> {
    let obj = entry.as_object()?;
    let code = value_as_trimmed_string(obj.get("KCH"));
    let name = value_as_trimmed_string(obj.get("KCMC"));
    if code.is_empty() && name.is_empty() {
        return None;
    }
    let credit = parse_non_neg_number(&first_non_empty_field(obj, &["XF", "JHXF"])).unwrap_or(0.0);
    Some(json!({
        "code": code,
        "name": if name.is_empty() { code } else { name },
        "credit": credit,
        "hours": value_as_trimmed_string(obj.get("XSXXXX")),
        "statusCode": value_as_trimmed_string(obj.get("XDZT")),
        "score": value_as_trimmed_string(obj.get("CJ")),
        "maxScore": value_as_trimmed_string(obj.get("MAXCJ")),
        "makeupScore": value_as_trimmed_string(obj.get("MBKCJ")),
        "retakeScore": value_as_trimmed_string(obj.get("MCXCJ")),
        "gradePoint": value_as_trimmed_string(obj.get("JD")),
        "termYear": first_non_empty_field(obj, &["CJXNMC", "XNMC", "XNM"]),
        "termSemester": first_non_empty_field(obj, &["CJXQMC", "XQMMC", "XQM"]),
        "nature": value_as_trimmed_string(obj.get("KCXZMC")),
        "category": value_as_trimmed_string(obj.get("KCLBMC")),
        "groupName": value_as_trimmed_string(obj.get("KCGSMC")),
        "inPlan": value_as_trimmed_string(obj.get("SFJHKC")),
        "suggestedYear": first_non_empty_field(obj, &["JYXDXNMC", "JYXDXNM"]),
        "suggestedSemester": first_non_empty_field(obj, &["JYXDXQMC", "JYXDXQM"]),
    }))
}

fn map_raw_innovation_item(entry: &Value) -> Option<Value> {
    let obj = entry.as_object()?;
    let code = first_non_empty_field(obj, &["KCH", "XMBH", "DM"]);
    let name = first_non_empty_field(obj, &["KCMC", "XMMC", "MC"]);
    if code.is_empty() && name.is_empty() {
        return None;
    }
    let credit =
        parse_non_neg_number(&first_non_empty_field(obj, &["XF", "JHXF", "HDXF"])).unwrap_or(0.0);
    Some(json!({
        "code": code,
        "name": if name.is_empty() { code } else { name },
        "credit": credit,
        "statusCode": value_as_trimmed_string(obj.get("XDZT")),
        "score": first_non_empty_field(obj, &["CJ", "MAXCJ"]),
        "termYear": first_non_empty_field(obj, &["CJXNMC", "XNMC", "XNM"]),
        "termSemester": first_non_empty_field(obj, &["CJXQMC", "XQMMC", "XQM"]),
        "category": first_non_empty_field(obj, &["KCLBMC", "XMLBMC", "LB"]),
        "note": first_non_empty_field(obj, &["BZ", "SM"]),
    }))
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ").replace('\u{a0}', " ")
}

/// 在标签/HTML 片段内按属性名提取值，严格校验前置边界（避免 `xfyqjd_id` 误匹配 `fxfyqjd_id`），
/// 兼容单引号、双引号及内联脚本中的 `\'` / `\"` 转义引号。
fn extract_html_attr(snippet: &str, name: &str) -> Option<String> {
    let bytes = snippet.as_bytes();
    let needle = name.as_bytes();
    let mut pos = 0usize;
    while pos + needle.len() <= bytes.len() {
        let matched = bytes[pos..pos + needle.len()].eq_ignore_ascii_case(needle);
        let boundary_ok = pos == 0
            || matches!(
                bytes[pos - 1],
                b' ' | b'\t' | b'\r' | b'\n' | b'<' | b'"' | b'\'' | b';'
            );
        if matched && boundary_ok {
            let mut cursor = pos + needle.len();
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor >= bytes.len() {
                    return None;
                }
                let mut escaped = false;
                if bytes[cursor] == b'\\' && cursor + 1 < bytes.len() {
                    escaped = true;
                    cursor += 1;
                }
                let quote = bytes[cursor];
                if quote == b'\'' || quote == b'"' {
                    cursor += 1;
                    let start = cursor;
                    while cursor < bytes.len() {
                        if escaped
                            && bytes[cursor] == b'\\'
                            && cursor + 1 < bytes.len()
                            && bytes[cursor + 1] == quote
                        {
                            let end = floor_char_boundary(snippet, cursor);
                            let begin = ceil_char_boundary(snippet, start);
                            if end >= begin {
                                return Some(edge_trim(&snippet[begin..end]).to_string());
                            }
                            return None;
                        }
                        if !escaped && bytes[cursor] == quote {
                            let end = floor_char_boundary(snippet, cursor);
                            let begin = ceil_char_boundary(snippet, start);
                            if end >= begin {
                                return Some(edge_trim(&snippet[begin..end]).to_string());
                            }
                            return None;
                        }
                        cursor += 1;
                    }
                    return None;
                }
            }
        }
        pos += 1;
    }
    None
}

fn extract_hidden_input(html: &str, name: &str) -> String {
    static INPUT_RE: OnceLock<Regex> = OnceLock::new();
    let input_re = INPUT_RE.get_or_init(|| Regex::new(r"(?is)<input\b[^>]*>").expect("valid regex"));
    for m in input_re.find_iter(html) {
        let tag = m.as_str();
        let id_hit = extract_html_attr(tag, "id").is_some_and(|v| v == name);
        let name_hit = extract_html_attr(tag, "name").is_some_and(|v| v == name);
        if id_hit || name_hit {
            if let Some(val) = extract_html_attr(tag, "value") {
                return val;
            }
        }
    }
    String::new()
}

fn extract_summary_from_alert_box(html: &str) -> (String, Map<String, Value>) {
    static ALERT_RE: OnceLock<Regex> = OnceLock::new();
    static TIME_RE: OnceLock<Regex> = OnceLock::new();
    static PLAN_TOTAL_RE: OnceLock<Regex> = OnceLock::new();
    static PASSED_RE: OnceLock<Regex> = OnceLock::new();
    static FAILED_RE: OnceLock<Regex> = OnceLock::new();
    static UNTAKEN_RE: OnceLock<Regex> = OnceLock::new();
    static IN_PROG_RE: OnceLock<Regex> = OnceLock::new();

    let alert_re = ALERT_RE.get_or_init(|| {
        Regex::new(r#"(?is)<div\b[^>]*\bid\s*=\s*['"]alertBox['"][^>]*>(.*?)</div>"#)
            .expect("valid regex")
    });
    let mut counts = Map::new();
    let Some(cap) = alert_re.captures(html) else {
        return (String::new(), counts);
    };
    let text = strip_html_tags(cap.get(1).map(|m| m.as_str()).unwrap_or_default());
    let time_re = TIME_RE.get_or_init(|| {
        Regex::new(r"统计时间\s*([^<）)\r\n]+?)\s*之前有效").expect("valid regex")
    });
    let generated_at = time_re
        .captures(&text)
        .and_then(|c| c.get(1))
        .map(|m| edge_trim(m.as_str()).to_string())
        .unwrap_or_default();

    let (plan_text, outside_text) = match text.find("计划外") {
        Some(idx) => {
            let cut = floor_char_boundary(&text, idx);
            let after = ceil_char_boundary(&text, idx);
            (&text[..cut], &text[after..])
        }
        None => (text.as_str(), ""),
    };
    let grab = |hay: &str, re: &Regex| -> Option<u64> {
        re.captures(hay)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<u64>().ok())
    };
    if let Some(n) = grab(
        plan_text,
        PLAN_TOTAL_RE.get_or_init(|| {
            Regex::new(r"(?:计划内)?(?:总课程|课程总数|共|总计)\s*[:：]?\s*(\d+)\s*门?")
                .expect("valid regex")
        }),
    ) {
        counts.insert("planTotal".into(), Value::Number(n.into()));
    }
    let passed_re = PASSED_RE.get_or_init(|| Regex::new(r"通过\s*[:：]?\s*(\d+)").expect("valid regex"));
    let failed_re = FAILED_RE.get_or_init(|| Regex::new(r"未通过\s*[:：]?\s*(\d+)").expect("valid regex"));
    let untaken_re = UNTAKEN_RE.get_or_init(|| Regex::new(r"未修\s*[:：]?\s*(\d+)").expect("valid regex"));
    let in_prog_re =
        IN_PROG_RE.get_or_init(|| Regex::new(r"(?:在读|在修)\s*[:：]?\s*(\d+)").expect("valid regex"));
    if let Some(n) = grab(plan_text, passed_re) {
        counts.insert("planPassed".into(), Value::Number(n.into()));
    }
    if let Some(n) = grab(plan_text, failed_re) {
        counts.insert("planFailed".into(), Value::Number(n.into()));
    }
    if let Some(n) = grab(plan_text, untaken_re) {
        counts.insert("planUntaken".into(), Value::Number(n.into()));
    }
    if let Some(n) = grab(plan_text, in_prog_re) {
        counts.insert("planInProgress".into(), Value::Number(n.into()));
    }
    if !outside_text.is_empty() {
        if let Some(n) = grab(outside_text, passed_re) {
            counts.insert("outsidePassed".into(), Value::Number(n.into()));
        }
        if let Some(n) = grab(outside_text, failed_re) {
            counts.insert("outsideFailed".into(), Value::Number(n.into()));
        }
    }
    (generated_at, counts)
}

fn extract_course_groups_map(html: &str) -> BTreeMap<String, Vec<String>> {
    static DIV_RE: OnceLock<Regex> = OnceLock::new();
    static TABLE_RE: OnceLock<Regex> = OnceLock::new();
    static BARE_TR_RE: OnceLock<Regex> = OnceLock::new();
    static GROUP_RE: OnceLock<Regex> = OnceLock::new();
    static APPEND_KCXX_RE: OnceLock<Regex> = OnceLock::new();
    static PREV_APPEND_BOUNDARY_RE: OnceLock<Regex> = OnceLock::new();
    static TR_GROUP_RE: OnceLock<Regex> = OnceLock::new();
    static INLINE_GROUP_RE: OnceLock<Regex> = OnceLock::new();
    static HEADER_CUT_RE: OnceLock<Regex> = OnceLock::new();

    let div_re = DIV_RE.get_or_init(|| {
        Regex::new(r#"(?is)<div\b[^>]*\bid\s*=\s*\\?['"]kcxx([0-9A-Za-z_]+)\\?['"][^>]*>(.*?)</div>"#)
            .expect("valid regex")
    });
    let table_re =
        TABLE_RE.get_or_init(|| Regex::new(r"(?is)<table\b.*?</table>").expect("valid regex"));
    let bare_tr_re =
        BARE_TR_RE.get_or_init(|| Regex::new(r"(?is)<tr\b[^>]*>(.*?)</tr>").expect("valid regex"));
    let group_re =
        GROUP_RE.get_or_init(|| Regex::new(r"课程组\s*[:：]\s*([^;\r\n]+)").expect("valid regex"));
    let append_kcxx_re = APPEND_KCXX_RE.get_or_init(|| {
        Regex::new(r#"(?i)appendTo\s*\(\s*\$\s*\(\s*\\?['"]#kcxx([0-9A-Za-z_]+)\\?['"]\s*\)\s*\)"#)
            .expect("valid regex")
    });
    let prev_boundary_re = PREV_APPEND_BOUNDARY_RE
        .get_or_init(|| Regex::new(r"(?i)(?:appendTo|\.(?:append|html))\s*\(").expect("valid regex"));
    let tr_group_re = TR_GROUP_RE.get_or_init(|| {
        Regex::new(r#"(?is)["']<tr>["']\s*\+\s*name\s*\+\s*["']:([^<"']*)</tr>["']"#)
            .expect("valid regex")
    });
    let inline_group_re = INLINE_GROUP_RE.get_or_init(|| {
        Regex::new(r#"课程组\s*[:：]\s*([^<;"'\r\n]+)"#).expect("valid regex")
    });
    let header_cut_re = HEADER_CUT_RE
        .get_or_init(|| Regex::new(r"(?:修读状态|成绩学年|课程号|课程名称)").expect("valid regex"));

    let parse_parts = |raw_groups: &str| -> Vec<String> {
        let cut = header_cut_re
            .find(raw_groups)
            .map(|m| &raw_groups[..floor_char_boundary(raw_groups, m.start())])
            .unwrap_or(raw_groups);
        let mut groups = Vec::new();
        for part in cut.split([',', '，', '、']) {
            let clean = edge_trim(part);
            if !clean.is_empty() && !groups.iter().any(|existing: &String| existing == clean) {
                groups.push(clean.to_string());
            }
        }
        groups
    };

    let mut map = BTreeMap::new();
    for cap in div_re.captures_iter(html) {
        let id = cap.get(1).map(|m| m.as_str()).unwrap_or_default();
        if id == "qtkcxfyq" || id == "cxcyqkxfyq" {
            continue;
        }
        let body = cap.get(2).map(|m| m.as_str()).unwrap_or_default();
        let without_tables = table_re.replace_all(body, " ");
        let text = strip_html_tags(&without_tables);
        let mut found = group_re
            .captures(&text)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string());
        if found.is_none() {
            for tr_cap in bare_tr_re.captures_iter(body) {
                let inner = tr_cap.get(1).map(|m| m.as_str()).unwrap_or_default();
                let lower = inner.to_ascii_lowercase();
                if lower.contains("<th") || lower.contains("<td") {
                    continue;
                }
                let tr_text = strip_html_tags(inner);
                if let Some(m) = group_re.captures(&tr_text).and_then(|c| c.get(1)) {
                    found = Some(m.as_str().to_string());
                    break;
                }
            }
        }
        let Some(raw_groups) = found else {
            continue;
        };
        let groups = parse_parts(&raw_groups);
        if !groups.is_empty() {
            map.insert(id.to_string(), groups);
        }
    }

    for cap in append_kcxx_re.captures_iter(html) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let id = cap.get(1).map(|m| m.as_str()).unwrap_or_default();
        if id.is_empty() || id == "qtkcxfyq" || id == "cxcyqkxfyq" || map.contains_key(id) {
            continue;
        }
        let end = floor_char_boundary(html, full_match.start());
        let raw_start = ceil_char_boundary(html, end.saturating_sub(2500));
        let base_window = if end > raw_start {
            &html[raw_start..end]
        } else {
            continue;
        };
        let window_start = prev_boundary_re
            .find_iter(base_window)
            .last()
            .map(|m| ceil_char_boundary(base_window, m.start()))
            .unwrap_or(0);
        let window = &base_window[window_start..];
        let has_group_context = base_window.contains("getJdsxName") || base_window.contains("课程组");
        let raw_groups = if has_group_context {
            tr_group_re
                .captures_iter(window)
                .filter_map(|c| c.get(1).map(|m| edge_trim(m.as_str())))
                .filter(|s| !s.is_empty())
                .last()
        } else {
            None
        }
        .or_else(|| {
            inline_group_re
                .captures_iter(window)
                .filter_map(|c| c.get(1).map(|m| edge_trim(m.as_str())))
                .filter(|s| !s.is_empty())
                .last()
        });
        if let Some(raw) = raw_groups {
            let groups = parse_parts(raw);
            if !groups.is_empty() {
                map.insert(id.to_string(), groups);
            }
        }
    }
    map
}

fn clean_node_label(chunk: &str, id: &str) -> String {
    static P_RE: OnceLock<Regex> = OnceLock::new();
    static LEAD_JS_CONCAT_RE: OnceLock<Regex> = OnceLock::new();
    static TAIL_SINGLE_QUOTE_CONCAT_RE: OnceLock<Regex> = OnceLock::new();
    static CUT_RE: OnceLock<Regex> = OnceLock::new();
    let p_re = P_RE.get_or_init(|| Regex::new(r"(?is)<p\b[^>]*>(.*?)</p>").expect("valid regex"));
    let lead_re = LEAD_JS_CONCAT_RE.get_or_init(|| {
        Regex::new(r#"(?s)^\s*(?:['"]\s*(?:/\*.*?\*/\s*)?\+\s*(?:/\*.*?\*/\s*)?['"])+"#)
            .expect("valid regex")
    });
    let tail_sq_re = TAIL_SINGLE_QUOTE_CONCAT_RE
        .get_or_init(|| Regex::new(r"'\s*\+").expect("valid regex"));
    let mut raw = String::new();
    for cap in p_re.captures_iter(chunk) {
        let inner = cap.get(1).map(|m| m.as_str()).unwrap_or_default();
        let full = cap.get(0).map(|m| m.as_str()).unwrap_or_default();
        let expected_p_id = format!("p{id}");
        if extract_html_attr(full, "id").is_some_and(|v| v == expected_p_id) || raw.is_empty() {
            raw = strip_html_tags(inner);
            if extract_html_attr(full, "id").is_some_and(|v| v == expected_p_id) {
                break;
            }
        }
    }
    let stripped = lead_re.replace(&raw, "");
    let stripped = stripped.trim_start_matches(['\'', '"']);
    let before_quote = stripped.split('"').next().unwrap_or_default();
    let before_concat = before_quote.split("+$").next().unwrap_or(before_quote);
    let before_sq_concat = tail_sq_re
        .find(before_concat)
        .map(|m| &before_concat[..floor_char_boundary(before_concat, m.start())])
        .unwrap_or(before_concat);
    let trimmed = edge_trim(before_sq_concat);
    let cut_re = CUT_RE.get_or_init(|| {
        Regex::new(r"^(.*?)(?:\s*(?:最低要求|要求学分|要求最低学分|课程总学分|已修学分|获得学分|还差|未修|通过|未通过|[:：])\s*)")
            .expect("valid regex")
    });
    let final_label = cut_re
        .captures(trimmed)
        .and_then(|c| c.get(1))
        .map(|m| edge_trim(m.as_str()))
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    if final_label.is_empty() {
        "未命名模块".into()
    } else {
        final_label.to_string()
    }
}

fn parse_academic_progress_index_html(html: &str) -> ParsedAcademicIndex {
    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    static APPEND_RE: OnceLock<Regex> = OnceLock::new();
    static TITLE_TAG_RE: OnceLock<Regex> = OnceLock::new();
    static P_TAG_RE: OnceLock<Regex> = OnceLock::new();
    static MORE_TAG_RE: OnceLock<Regex> = OnceLock::new();

    let (generated_at, summary_counts) = extract_summary_from_alert_box(html);
    let groups_map = extract_course_groups_map(html);
    let hidden = AcademicHiddenParams {
        xh_id: extract_hidden_input(html, "xh_id"),
        cjlrxn: extract_hidden_input(html, "cjlrxn"),
        cjlrxq: extract_hidden_input(html, "cjlrxq"),
        bkcjlrxn: extract_hidden_input(html, "bkcjlrxn"),
        bkcjlrxq: extract_hidden_input(html, "bkcjlrxq"),
        xscjcxkz: extract_hidden_input(html, "xscjcxkz"),
        cjcxkzzt: extract_hidden_input(html, "cjcxkzzt"),
        cjztkz: extract_hidden_input(html, "cjztkz"),
        cjzt: extract_hidden_input(html, "cjzt"),
    };
    let xxdm = {
        let v = extract_hidden_input(html, "xxdm");
        if v.is_empty() {
            extract_hidden_input(html, "hidxxdm")
        } else {
            v
        }
    };
    static JSP_XXDM_BRANCH_RE: OnceLock<Regex> = OnceLock::new();
    static HAS_OUTSIDE_RE: OnceLock<Regex> = OnceLock::new();
    static HAS_INNOVATION_RE: OnceLock<Regex> = OnceLock::new();
    static HAS_INNOVATION_TBODY_RE: OnceLock<Regex> = OnceLock::new();
    let jsp_xxdm_re = JSP_XXDM_BRANCH_RE.get_or_init(|| {
        Regex::new(r#"(?i)\$\(\s*['"]#xxdm['"]\s*\)\s*\.val\(\s*\)\s*===?\s*['"]10005['"]"#)
            .expect("valid regex")
    });
    let is_jsp_innovation_branch = html.contains("cxcyqkxfyq")
        && (html.contains("swsjxx") || jsp_xxdm_re.is_match(html));
    let mut has_outside = HAS_OUTSIDE_RE
        .get_or_init(|| {
            Regex::new(r#"(?i)\b(?:id|xfyqjd_id)\s*=\s*\\?['"](?:li|ul|kcxx|tab_)?qtkcxfyq\\?['"]"#)
                .expect("valid regex")
        })
        .is_match(html);
    let has_innovation_marker = HAS_INNOVATION_RE
        .get_or_init(|| {
            Regex::new(
                r#"(?i)\b(?:id|xfyqjd_id)\s*=\s*\\?['"](?:li|ul|kcxx|tab_)?cxcyqkxfyq\\?['"]"#,
            )
            .expect("valid regex")
        })
        .is_match(html);
    let has_innovation_tbody = HAS_INNOVATION_TBODY_RE
        .get_or_init(|| {
            Regex::new(r#"(?i)\bid\s*=\s*\\?['"]tbodycxcyqkxfyq\\?['"]"#).expect("valid regex")
        })
        .is_match(html);
    let mut has_innovation = if is_jsp_innovation_branch {
        (has_innovation_marker || has_innovation_tbody)
            && matches!(xxdm.as_str(), "10005" | "10144" | "10346")
    } else {
        has_innovation_tbody || has_innovation_marker
    };

    let token_re = TOKEN_RE.get_or_init(|| Regex::new(r"(?is)<li\b[^>]*>|</li>").expect("valid regex"));
    let append_re = APPEND_RE.get_or_init(|| {
        Regex::new(r#"(?i)appendTo\s*\(\s*\$\s*\(\s*\\?['"]#(?:li|ul)([0-9A-Za-z_]+)\\?['"]\s*\)\s*\)"#)
            .expect("valid regex")
    });
    let title_tag_re = TITLE_TAG_RE
        .get_or_init(|| Regex::new(r"(?is)<div\b[^>]*>").expect("valid regex"));
    let p_tag_re = P_TAG_RE.get_or_init(|| Regex::new(r"(?is)<p\b[^>]*>").expect("valid regex"));
    let more_tag_re = MORE_TAG_RE.get_or_init(|| {
        Regex::new(r"(?is)<a\b[^>]*jdkcsx\s*=[^>]*>").expect("valid regex")
    });

    let tokens: Vec<_> = token_re.find_iter(html).collect();
    let mut nodes: Vec<ParsedAcademicNode> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut stack: Vec<Option<String>> = Vec::new();

    for (idx, tok) in tokens.iter().enumerate() {
        let tag_str = tok.as_str();
        if tag_str.starts_with("</") {
            let _ = stack.pop();
            continue;
        }
        let start = ceil_char_boundary(html, tok.start());
        let raw_end = tokens
            .get(idx + 1)
            .map(|next| next.start())
            .unwrap_or_else(|| html.len().min(start.saturating_add(6000)));
        let end = floor_char_boundary(html, raw_end);
        let chunk = if end > start { &html[start..end] } else { tag_str };

        let title_tag = title_tag_re
            .find_iter(chunk)
            .map(|m| m.as_str())
            .find(|t| {
                extract_html_attr(t, "class").is_some_and(|c| c.contains("title"))
                    || extract_html_attr(t, "xfyqjd_id").is_some()
            })
            .unwrap_or_default();
        let p_tag = p_tag_re.find(chunk).map(|m| m.as_str()).unwrap_or_default();
        let more_tag = more_tag_re.find(chunk).map(|m| m.as_str()).unwrap_or_default();

        let id = extract_html_attr(tag_str, "xfyqjd_id")
            .filter(|s| !s.is_empty())
            .or_else(|| extract_html_attr(title_tag, "xfyqjd_id").filter(|s| !s.is_empty()))
            .or_else(|| {
                extract_html_attr(tag_str, "id").and_then(|dom_id| {
                    dom_id
                        .strip_prefix("li")
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
            })
            .unwrap_or_default();

        if id.is_empty() {
            stack.push(None);
            continue;
        }
        if id == "qtkcxfyq" {
            has_outside = true;
            stack.push(None);
            continue;
        }
        if id == "cxcyqkxfyq" {
            if !is_jsp_innovation_branch {
                has_innovation = true;
            }
            stack.push(None);
            continue;
        }
        if !seen_ids.insert(id.clone()) {
            stack.push(Some(id));
            continue;
        }

        let explicit_parent = extract_html_attr(tag_str, "fxfyqjd_id")
            .filter(|s| !s.is_empty() && s != &id && s != "qtkcxfyq" && s != "cxcyqkxfyq")
            .or_else(|| {
                extract_html_attr(title_tag, "fxfyqjd_id")
                    .filter(|s| !s.is_empty() && s != &id && s != "qtkcxfyq" && s != "cxcyqkxfyq")
            });
        // 仅当下一个 token 是 `</li>` 时，才在其后小窗口查找脚本 `appendTo($("#li..."))`，避免误匹配嵌套子节点的后续语句。
        let append_parent = if tokens.get(idx + 1).is_some_and(|next| next.as_str().starts_with("</")) {
            let after_close = tokens[idx + 1].end();
            let next_after_close = tokens
                .get(idx + 2)
                .map(|next| next.start())
                .unwrap_or_else(|| html.len().min(after_close.saturating_add(240)));
            let append_end = floor_char_boundary(html, next_after_close.min(after_close.saturating_add(240)));
            let append_begin = ceil_char_boundary(html, after_close);
            let append_window = if append_end > append_begin {
                &html[append_begin..append_end]
            } else {
                ""
            };
            append_re
                .captures(append_window)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string())
                .filter(|s| {
                    !s.is_empty()
                        && s != &id
                        && s != "jxdyq"
                        && s != "qtkcxfyq"
                        && s != "cxcyqkxfyq"
                        && !s.to_ascii_lowercase().ends_with("start")
                })
        } else {
            None
        };
        let stack_parent = stack.iter().rev().flatten().next().cloned().filter(|s| s != &id);
        let parent_id = explicit_parent.or(append_parent).or(stack_parent);

        let relation_code = extract_html_attr(title_tag, "xfyqzjdgx")
            .filter(|s| !s.is_empty())
            .or_else(|| extract_html_attr(tag_str, "xfyqzjdgx").filter(|s| !s.is_empty()))
            .or_else(|| extract_html_attr(p_tag, "xfyqzjdgx").filter(|s| !s.is_empty()))
            .unwrap_or_default();
        let course_attr = extract_html_attr(title_tag, "jdkcsx")
            .filter(|s| !s.is_empty())
            .or_else(|| extract_html_attr(tag_str, "jdkcsx").filter(|s| !s.is_empty()))
            .or_else(|| extract_html_attr(more_tag, "jdkcsx").filter(|s| !s.is_empty()))
            .unwrap_or_default();
        let sfmjd = extract_html_attr(title_tag, "sfmjd")
            .filter(|s| !s.is_empty())
            .or_else(|| extract_html_attr(tag_str, "sfmjd").filter(|s| !s.is_empty()))
            .or_else(|| extract_html_attr(p_tag, "sfmjd").filter(|s| !s.is_empty()))
            .unwrap_or_default();
        let leaf_attr = extract_html_attr(title_tag, "leaf")
            .filter(|s| !s.is_empty())
            .or_else(|| extract_html_attr(tag_str, "leaf").filter(|s| !s.is_empty()))
            .unwrap_or_default();
        let is_leaf = if !sfmjd.is_empty() {
            sfmjd == "1"
        } else {
            leaf_attr == "true"
        };
        let required_credits = extract_html_attr(p_tag, "yqzdxf")
            .and_then(|s| parse_non_neg_number(&s))
            .or_else(|| extract_html_attr(title_tag, "yqzdxf").and_then(|s| parse_non_neg_number(&s)))
            .or_else(|| extract_html_attr(tag_str, "yqzdxf").and_then(|s| parse_non_neg_number(&s)));
        let earned_credits = extract_html_attr(p_tag, "yxxf")
            .and_then(|s| parse_non_neg_number(&s))
            .or_else(|| extract_html_attr(title_tag, "yxxf").and_then(|s| parse_non_neg_number(&s)))
            .or_else(|| extract_html_attr(tag_str, "yxxf").and_then(|s| parse_non_neg_number(&s)))
            .or_else(|| extract_html_attr(tag_str, "kcxf").and_then(|s| parse_non_neg_number(&s)));
        let sftg = extract_html_attr(p_tag, "sftg")
            .filter(|s| !s.is_empty())
            .or_else(|| extract_html_attr(title_tag, "sftg").filter(|s| !s.is_empty()))
            .or_else(|| extract_html_attr(tag_str, "sftg").filter(|s| !s.is_empty()))
            .unwrap_or_default();
        let passed_flag = match sftg.as_str() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        };
        let label = clean_node_label(chunk, &id);
        let course_groups = groups_map.get(&id).cloned().unwrap_or_default();

        nodes.push(ParsedAcademicNode {
            id: id.clone(),
            parent_id,
            label,
            relation_code,
            course_attr,
            is_leaf,
            required_credits,
            earned_credits,
            passed_flag,
            course_groups,
        });
        stack.push(Some(id));
    }

    for node in &mut nodes {
        if node
            .parent_id
            .as_deref()
            .is_some_and(|pid| !seen_ids.contains(pid))
        {
            node.parent_id = None;
        }
    }

    ParsedAcademicIndex {
        generated_at,
        summary_counts,
        nodes,
        has_outside,
        has_innovation,
        hidden,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{crypto::CryptoBox, identity::AppPaths, session_vault::StoredCookie};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
        thread,
    };
    use tempfile::TempDir;

    struct MockRequest {
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl MockRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    struct MockResponse {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl MockResponse {
        fn json(body: &str) -> Self {
            Self {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json;charset=UTF-8".into())],
                body: body.as_bytes().to_vec(),
            }
        }
    }

    struct MockServer {
        origin: String,
        recorded: Arc<Mutex<Vec<MockRequest>>>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start(handler: impl Fn(&MockRequest) -> MockResponse + Send + Sync + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let origin = format!("http://{addr}");
            let recorded = Arc::new(Mutex::new(Vec::new()));
            let recorded_clone = Arc::clone(&recorded);
            let handler = Arc::new(handler);
            let handle = thread::spawn(move || {
                while let Ok((mut stream, _)) = listener.accept() {
                    let handler = Arc::clone(&handler);
                    let recorded_clone = Arc::clone(&recorded_clone);
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let Some(req) = read_http_request(&mut stream) else {
                            return;
                        };
                        recorded_clone.lock().unwrap().push(MockRequest {
                            method: req.method.clone(),
                            target: req.target.clone(),
                            headers: req.headers.clone(),
                            body: req.body.clone(),
                        });
                        let resp = handler(&req);
                        let mut out = format!(
                            "HTTP/1.1 {} Test\r\nContent-Length: {}\r\nConnection: close\r\n",
                            resp.status,
                            resp.body.len()
                        );
                        for (k, v) in resp.headers {
                            out.push_str(&format!("{k}: {v}\r\n"));
                        }
                        out.push_str("\r\n");
                        let _ = stream.write_all(out.as_bytes());
                        let _ = stream.write_all(&resp.body);
                        let _ = stream.flush();
                    });
                }
            });
            Self {
                origin,
                recorded,
                handle: Some(handle),
            }
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            let _ = self.handle.take();
        }
    }

    fn read_http_request(stream: &mut std::net::TcpStream) -> Option<MockRequest> {
        let mut buf = Vec::new();
        let mut temp = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut temp).ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&temp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let header_text = String::from_utf8_lossy(&buf[..header_end - 4]);
        let mut lines = header_text.split("\r\n");
        let first = lines.next()?;
        let mut parts = first.split_whitespace();
        let method = parts.next()?.to_string();
        let target = parts.next()?.to_string();
        let mut headers = Vec::new();
        let mut content_len = 0usize;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim().to_string();
                let val = v.trim().to_string();
                if key.eq_ignore_ascii_case("content-length") {
                    content_len = val.parse().unwrap_or(0);
                }
                headers.push((key, val));
            }
        }
        while buf.len() < header_end + content_len {
            let n = stream.read(&mut temp).ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&temp[..n]);
        }
        let body = String::from_utf8_lossy(&buf[header_end..(header_end + content_len).min(buf.len())]).to_string();
        Some(MockRequest {
            method,
            target,
            headers,
            body,
        })
    }

    fn fixture(dir: &TempDir) -> (SessionVault, CreditRulesStore) {
        let paths = AppPaths::from_roots(dir.path().into(), dir.path().into(), "test");
        let crypto = CryptoBox::for_test(&paths.config_dir, "student.qlu.toolbox.debug");
        let vault = SessionVault::new(&paths, crypto.clone());
        let credit = CreditRulesStore::new(&paths, crypto);
        (vault, credit)
    }

    fn seed_cookies(vault: &SessionVault) {
        vault
            .merge_and_save([
                StoredCookie {
                    name: "JSESSIONID".into(),
                    value: "root-sid".into(),
                    domain: ACADEMIC_DOMAIN.into(),
                    path: "/".into(),
                    http_only: true,
                    secure: true,
                    same_site: None,
                    is_session: true,
                    expires_at: None,
                    captured_at: 1_700_000_000,
                },
                StoredCookie {
                    name: "JSESSIONID".into(),
                    value: "app-sid".into(),
                    domain: ACADEMIC_DOMAIN.into(),
                    path: "/jwglxt".into(),
                    http_only: true,
                    secure: true,
                    same_site: None,
                    is_session: true,
                    expires_at: None,
                    captured_at: 1_700_000_000,
                },
                StoredCookie {
                    name: "route".into(),
                    value: "node-a".into(),
                    domain: ACADEMIC_DOMAIN.into(),
                    path: "/".into(),
                    http_only: false,
                    secure: true,
                    same_site: None,
                    is_session: true,
                    expires_at: None,
                    captured_at: 1_700_000_000,
                },
                StoredCookie {
                    name: "CASTGC".into(),
                    value: "sso-ticket".into(),
                    domain: SSO_DOMAIN.into(),
                    path: "/".into(),
                    http_only: true,
                    secure: true,
                    same_site: None,
                    is_session: true,
                    expires_at: None,
                    captured_at: 1_700_000_000,
                },
            ])
            .unwrap();
    }

    fn test_origins(academic: &str, sso: &str) -> ApiOrigins {
        ApiOrigins {
            academic: academic.into(),
            sso: sso.into(),
            allow_http_loopback: true,
        }
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn schedule_api_sends_dual_jsessionid_in_order_and_strips_student_identity() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let server = MockServer::start(|req| {
            if req.target.contains("xskbcx_cxXsgrkb.html") {
                return MockResponse::json(
                    r#"{"xsxx":{"XNM":"2026","XQM":"3","XNMC":"2026-2027","XQMMC":"1","XH":"202400001","XM":"保密姓名"},"zs":"4","kbList":[{"kcmc":"算法","xqj":"1","jcs":"1-2","zcd":"1-16周"}],"sjkList":[]}"#,
                );
            }
            MockResponse::json("{}")
        });
        let (_cancel_guard, cancel) = CancelHandle::pair();
        let epoch = vault.current_epoch();
        let outcome = block_on(run_task_with_origins(
            test_origins(&server.origin, "http://127.0.0.1:9"),
            &Request::Schedule(ScheduleOptions {
                academic_year: Some("2026-2027".into()),
                semester: Some("3".into()),
            }),
            vault,
            epoch,
            None,
            credit,
            true,
            cancel,
            &mut |_| {},
        ));
        let ApiOutcome::Success(event) = outcome else {
            panic!("expected schedule success");
        };
        assert_eq!(event["kind"], json!("qlu-api"));
        assert!(event["api"]["xsxx"].get("XH").is_none());
        assert!(event["api"]["xsxx"].get("XM").is_none());
        assert_eq!(event["api"]["xsxx"]["XNMC"], json!("2026-2027"));

        let reqs = server.recorded.lock().unwrap();
        let kb = reqs.iter().find(|r| r.target.contains("xskbcx_cxXsgrkb.html")).unwrap();
        assert_eq!(kb.header("x-requested-with"), Some("XMLHttpRequest"));
        assert_eq!(
            kb.header("cookie"),
            Some("JSESSIONID=app-sid; JSESSIONID=root-sid; route=node-a")
        );
    }

    #[test]
    fn handles_http_901_with_silent_sso_renew_once_and_updates_vault() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let hits = Arc::new(Mutex::new(0usize));
        let hits_sso = Arc::clone(&hits);
        let sso_origin_slot = Arc::new(Mutex::new(String::new()));
        let sso_holder = Arc::clone(&sso_origin_slot);
        let sso = MockServer::start(move |req| {
            assert_eq!(req.header("cookie"), Some("CASTGC=sso-ticket"));
            MockResponse {
                status: 302,
                headers: vec![(
                    "Location".into(),
                    format!("{}/jwglxt/xtgl/login_slogin.html?ticket=ok", sso_holder.lock().unwrap()),
                )],
                body: Vec::new(),
            }
        });
        let sso_url = sso.origin.clone();
        let jw = MockServer::start(move |req| {
            if req.target.contains("xskbcx_cxXsgrkb.html") {
                let mut count = hits_sso.lock().unwrap();
                *count += 1;
                if *count == 1 {
                    return MockResponse { status: 901, headers: Vec::new(), body: Vec::new() };
                }
                assert!(req.header("cookie").unwrap_or_default().contains("JSESSIONID=renewed-sid"));
                return MockResponse::json(
                    r#"{"xsxx":{"XNM":"2026","XQM":"3"},"kbList":[{"kcmc":"编译原理","xqj":"2","jcs":"3-4","zcd":"1-16周"}],"sjkList":[]}"#,
                );
            }
            if req.target == "/" {
                return MockResponse {
                    status: 302,
                    headers: vec![("Location".into(), format!("{sso_url}/login"))],
                    body: Vec::new(),
                };
            }
            if req.target.contains("ticket=ok") {
                return MockResponse {
                    status: 200,
                    headers: vec![
                        ("Content-Type".into(), "text/html".into()),
                        ("Set-Cookie".into(), "JSESSIONID=renewed-sid; Path=/jwglxt; HttpOnly".into()),
                    ],
                    body: b"<html><body>ok</body></html>".to_vec(),
                };
            }
            MockResponse::json("{}")
        });
        *sso_origin_slot.lock().unwrap() = jw.origin.clone();

        let (_, mut cancel) = CancelHandle::pair();
        let epoch = vault.current_epoch();
        let log = crate::diagnostics::Diagnostics::open(dir.path(), dir.path());
        let trace = uuid::Uuid::new_v4().to_string();
        cancel.diagnostics = Some(Operation::new(log.clone(), &trace, crate::diagnostics::Module::Schedule));
        let outcome = block_on(run_task_with_origins(
            test_origins(&jw.origin, &sso.origin),
            &Request::Schedule(ScheduleOptions {
                academic_year: Some("2026-2027".into()),
                semester: Some("3".into()),
            }),
            vault.clone(),
            epoch,
            None,
            credit,
            true,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::Success(_)));
        assert_eq!(*hits.lock().unwrap(), 2);
        let stored = vault.load().unwrap();
        assert!(stored.cookies().iter().any(|c| c.name == "JSESSIONID" && c.path == "/jwglxt" && c.value == "renewed-sid"));
        let packed = log.freeze(24).unwrap().contents;
        let events: Value = serde_json::from_str(&packed).unwrap();
        let events = events["events"].as_array().unwrap();
        assert!(events.iter().all(|event| event["traceId"] == trace));
        assert!(events.iter().any(|event| event["httpStatus"] == 901 && event["event"] == "retry"));
        for stage in ["renewal", "query", "collect"] {
            assert!(events.iter().any(|event| event["stage"] == stage
                && event["event"] == "succeeded" && event["durationMs"].is_u64()));
        }
        assert!(!packed.contains("renewed-sid") && !packed.contains("编译原理"));
    }

    #[test]
    fn renewal_preserves_http_cause_without_changing_login_handoff() {
        for (failure, code) in [(503, "http_error"), (429, "rate_limited"), (502, "http_error")] {
            let dir = TempDir::new().unwrap();
            let (vault, credit) = fixture(&dir);
            let sso = MockServer::start(|_| MockResponse { status: 429, headers: vec![], body: vec![] });
            let sso_url = sso.origin.clone();
            let jw = MockServer::start(move |req| {
                let mut headers = vec![];
                let status = match req.target.as_str() {
                    SCHEDULE_API_PATH => 901,
                    "/" if failure == 429 => {
                        headers.push(("Location".into(), format!("{sso_url}/login")));
                        302
                    }
                    "/" if failure == 502 => 200,
                    SESSION_CHECK_POST_PATH => 401,
                    _ => failure,
                };
                MockResponse { status, headers, body: vec![] }
            });
            let (_, mut cancel) = CancelHandle::pair();
            let log = crate::diagnostics::Diagnostics::open(dir.path(), dir.path());
            cancel.diagnostics = Some(Operation::new(log.clone(), uuid::Uuid::new_v4().to_string(), crate::diagnostics::Module::Schedule));
            let outcome = block_on(run_task_with_origins(
                test_origins(&jw.origin, &sso.origin),
                &Request::Schedule(ScheduleOptions {
                    academic_year: Some("2026-2027".into()),
                    semester: Some("3".into()),
                }),
                vault.clone(), vault.current_epoch(), None, credit, false, cancel, &mut |_| {},
            ));
            assert!(matches!(outcome, ApiOutcome::NeedsLogin { .. }));
            let snapshot: Value = serde_json::from_str(&log.freeze(24).unwrap().contents).unwrap();
            let events = snapshot["events"].as_array().unwrap();
            for (stage, outcome) in [("renewal", "failed"), ("query", "fallback")] {
                assert!(events.iter().any(|event| event["stage"] == stage && event["event"] == outcome
                    && event["errorCode"] == code && event["httpStatus"] == failure));
            }
        }
    }

    #[test]
    fn rejects_external_redirect_without_leaking_cookies_and_detects_904() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let evil_hit = Arc::new(Mutex::new(false));
        let evil_flag = Arc::clone(&evil_hit);
        let evil = MockServer::start(move |_| {
            *evil_flag.lock().unwrap() = true;
            MockResponse::json("{}")
        });
        let evil_origin = evil.origin.clone();
        let jw = MockServer::start(move |req| {
            if req.target == "/" {
                return MockResponse {
                    status: 302,
                    headers: vec![("Location".into(), format!("{evil_origin}/steal"))],
                    body: Vec::new(),
                };
            }
            MockResponse { status: 901, headers: Vec::new(), body: Vec::new() }
        });
        let (_, cancel) = CancelHandle::pair();
        let epoch = vault.current_epoch();
        let outcome = block_on(run_task_with_origins(
            test_origins(&jw.origin, "http://127.0.0.1:9"),
            &Request::Schedule(ScheduleOptions {
                academic_year: Some("2026-2027".into()),
                semester: Some("3".into()),
            }),
            vault.clone(),
            epoch,
            None,
            credit.clone(),
            true,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::Failed(_)));
        assert!(!*evil_hit.lock().unwrap());

        let limited = MockServer::start(|_| MockResponse { status: 904, headers: Vec::new(), body: Vec::new() });
        let (_, mut cancel) = CancelHandle::pair();
        let log = crate::diagnostics::Diagnostics::open(dir.path(), dir.path());
        let trace = uuid::Uuid::new_v4().to_string();
        cancel.diagnostics = Some(Operation::new(log.clone(), &trace, crate::diagnostics::Module::Schedule));
        let outcome = block_on(run_task_with_origins(
            test_origins(&limited.origin, "http://127.0.0.1:9"),
            &Request::Schedule(ScheduleOptions {
                academic_year: Some("2026-2027".into()),
                semester: Some("3".into()),
            }),
            vault,
            epoch,
            None,
            credit,
            true,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::FallbackToWebView { reason } if reason.contains("904")));
        let packed = log.freeze(24).unwrap().contents;
        let value: Value = serde_json::from_str(&packed).unwrap();
        assert!(value["events"].as_array().unwrap().iter().any(|event|
            event["traceId"] == trace && event["httpStatus"] == 904 && event["event"] == "fallback"));
    }

    #[test]
    fn cancels_slow_request_and_falls_back_when_sso_requires_login_or_export_not_excel() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let slow = MockServer::start(|_| {
            thread::sleep(Duration::from_secs(2));
            MockResponse::json(r#"{"kbList":[]}"#)
        });
        let (handle, cancel) = CancelHandle::pair();
        let cancel_handle = handle.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            cancel_handle.cancel();
        });
        let epoch = vault.current_epoch();
        let outcome = block_on(run_task_with_origins(
            test_origins(&slow.origin, "http://127.0.0.1:9"),
            &Request::Schedule(ScheduleOptions {
                academic_year: Some("2026-2027".into()),
                semester: Some("3".into()),
            }),
            vault.clone(),
            epoch,
            None,
            credit.clone(),
            true,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::Cancelled));

        let sso_login = MockServer::start(|_| MockResponse {
            status: 200,
            headers: vec![("Content-Type".into(), "text/html".into())],
            body: b"<html><input name=\"yhm\" type=\"text\"><input type=\"password\"></html>".to_vec(),
        });
        let sso_origin = sso_login.origin.clone();
        let expired_jw = MockServer::start(move |req| {
            if req.target == "/" {
                return MockResponse {
                    status: 302,
                    headers: vec![("Location".into(), format!("{sso_origin}/login"))],
                    body: Vec::new(),
                };
            }
            MockResponse { status: 901, headers: Vec::new(), body: Vec::new() }
        });
        let (_, cancel) = CancelHandle::pair();
        let outcome = block_on(run_task_with_origins(
            test_origins(&expired_jw.origin, &sso_login.origin),
            &Request::Schedule(ScheduleOptions {
                academic_year: Some("2026-2027".into()),
                semester: Some("3".into()),
            }),
            vault.clone(),
            epoch,
            None,
            credit.clone(),
            true,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::NeedsLogin { .. }));

        let bad_export = MockServer::start(|_| MockResponse::json(r#"{"error":"not excel"}"#));
        let (_, cancel) = CancelHandle::pair();
        let outcome = block_on(run_task_with_origins(
            test_origins(&bad_export.origin, "http://127.0.0.1:9"),
            &Request::Grade(GradeOptions {
                academic_year: "2025-2026".into(),
                semester: "3".into(),
                output_dir: dir.path().into(),
            }),
            vault,
            epoch,
            None,
            credit,
            true,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::FallbackToWebView { .. }));
    }

    #[test]
    fn uses_in_memory_initial_jar_without_persisting_when_keep_login_is_false() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        let mut jar = CookieJar::new();
        jar.upsert(StoredCookie {
            name: "JSESSIONID".into(),
            value: "mem-sid".into(),
            domain: ACADEMIC_DOMAIN.into(),
            path: "/jwglxt".into(),
            http_only: true,
            secure: true,
            same_site: None,
            is_session: true,
            expires_at: None,
            captured_at: 1_700_000_000,
        });
        let server = MockServer::start(|req| {
            if req.target.contains("xskbcx_cxXsgrkb.html") {
                assert_eq!(req.header("cookie"), Some("JSESSIONID=mem-sid"));
                return MockResponse::json(
                    r#"{"xsxx":{"XNM":"2026","XQM":"3"},"kbList":[{"kcmc":"网络原理","xqj":"1","jcs":"1-2","zcd":"1-16周"}],"sjkList":[]}"#,
                );
            }
            MockResponse::json("{}")
        });
        let epoch = vault.current_epoch();
        let (_guard, cancel) = CancelHandle::pair();
        let outcome = block_on(run_task_with_origins(
            test_origins(&server.origin, "http://127.0.0.1:9"),
            &Request::Schedule(ScheduleOptions {
                academic_year: Some("2026-2027".into()),
                semester: Some("3".into()),
            }),
            vault.clone(),
            epoch,
            Some(jar),
            credit,
            false,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::Success(_)));
        assert!(!vault.path.exists());
    }

    #[test]
    fn grade_export_retries_with_compatible_semester_code_on_mismatch() {
        use std::io::Cursor;
        use zip::{write::SimpleFileOptions, ZipWriter};

        fn synthetic_xlsx(term: &str) -> Vec<u8> {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            let sheet = format!(
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row><c r="A1" t="inlineStr"><is><t>课程名称</t></is></c><c r="B1" t="inlineStr"><is><t>学期</t></is></c></row><row><c r="A2" t="inlineStr"><is><t>合成课程</t></is></c><c r="B2" t="inlineStr"><is><t>{term}</t></is></c></row></sheetData></worksheet>"#
            );
            let parts = [
                ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_string()),
                ("xl/workbook.xml", r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="成绩" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_string()),
                ("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_string()),
                ("xl/worksheets/sheet1.xml", sheet),
            ];
            for (name, content) in parts {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap().into_inner()
        }

        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let wrong_xlsx = synthetic_xlsx("2");
        let right_xlsx = synthetic_xlsx("1");
        let server = MockServer::start(move |req| {
            let body = if req.body.contains("xqm=1&") {
                right_xlsx.clone()
            } else {
                wrong_xlsx.clone()
            };
            MockResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into())],
                body,
            }
        });
        let epoch = vault.current_epoch();
        let (_guard, mut cancel) = CancelHandle::pair();
        let log = crate::diagnostics::Diagnostics::open(dir.path(), dir.path());
        cancel.diagnostics = Some(Operation::new(log.clone(), uuid::Uuid::new_v4().to_string(), crate::diagnostics::Module::Grades));
        let outcome = block_on(run_task_with_origins(
            test_origins(&server.origin, "http://127.0.0.1:9"),
            &Request::Grade(GradeOptions {
                academic_year: "2025-2026".into(),
                semester: "3".into(),
                output_dir: dir.path().into(),
            }),
            vault,
            epoch,
            None,
            credit,
            true,
            cancel,
            &mut |_| {},
        ));
        let ApiOutcome::Success(payload) = outcome else {
            panic!("expected grade export success after compatible semester retry");
        };
        let saved_path = std::path::PathBuf::from(payload["path"].as_str().unwrap());
        assert!(saved_path.exists());
        let recorded = server.recorded.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(recorded[0].body.contains("xqm=3&"));
        assert!(recorded[1].body.contains("xqm=1&"));
        let snapshot: Value = serde_json::from_str(&log.freeze(24).unwrap().contents).unwrap();
        let events = snapshot["events"].as_array().unwrap();
        for (stage, outcome) in [("parse", "retry"), ("parse", "succeeded"), ("save", "succeeded")] {
            assert!(events.iter().any(|event| event["stage"] == stage
                && event["event"] == outcome && event["durationMs"].is_u64()));
        }
        assert!(!events.iter().any(|event| event["event"] == "failed"));
    }

    #[test]
    fn credit_api_parses_both_html_variants_splits_kcxx_and_strips_all_pii() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let padding = "中".repeat(2100);
        let index_html = format!(
            r##"
            <html><body>
              <div id="alertBox">保密姓名（202400001） 统计时间2026-12-29 10:00之前有效 计划内总课程10门，通过6，未通过1，未修2，在读1；计划外通过1，未通过0</div>
              <input type="hidden" id="xh_id" name="xh_id" value="SECRET_XH_ID">
              <input type="hidden" name="cjlrxn" value="2026">
              <input type="hidden" name="cjlrxq" value="3">
              <input type="hidden" name="bkcjlrxn" value="2025">
              <input type="hidden" name="bkcjlrxq" value="12">
              <input type="hidden" name="xscjcxkz" value="1">
              <input type="hidden" name="cjcxkzzt" value="0">
              <input type="hidden" name="cjztkz" value="1">
              <input type="hidden" name="cjzt" value="3">
              <ul>
                <li id="liROOT1" fxfyqjd_id="" xfyqjd_id="ROOT1" sfmjd="0">
                  <div class="title" xfyqzjdgx="1" xfyqjd_id="ROOT1" sfmjd="0"><p id="pROOT1" yqzdxf="10" yxxf="8" sftg="0">主修</p></div>
                  <ul>
                    <li id="liLEAF1" xfyqjd_id="LEAF1" fxfyqjd_id="ROOT1" sfmjd="1" jdkcsx="1">
                      <div class="title" jdkcsx="1" leaf="false" sfmjd="1" xfyqjd_id="LEAF1"><p id="pLEAF1" yqzdxf="6" yxxf="6" sftg="1">公共必修课&nbsp;最低要求学分:6</p></div>{padding}
                    </li>
                  </ul>
                </li>
              </ul>
              <script>
                $("<ul id='ulLEAF2'><li id='liLEAF2' fxfyqjd_id='' xfyqjd_id='LEAF2' sfmjd='1'><div class='title' jdkcsx='4' xfyqjd_id='LEAF2' sfmjd='1'><p id='pLEAF2' yqzdxf='4' yxxf='2' sftg='0'>其他模块</p></div></li></ul>").appendTo($("#liROOT1"));
              </script>
              <div id="kcxxLEAF2">课程组: 体育类，自然科学类,人文社科类</div>
              <div id="qtkcxfyq"></div>
              <div id="cxcyqkxfyq"></div>
            </body></html>
            "##
        );
        let index_clone = index_html.clone();
        let server = MockServer::start(move |req| {
            if req.target.contains("xsxyqk_cxXsxyqkIndex.html") {
                return MockResponse {
                    status: 200,
                    headers: vec![("Content-Type".into(), "text/html;charset=UTF-8".into())],
                    body: index_clone.as_bytes().to_vec(),
                };
            }
            if req.target.contains("xsxyqk_cxJxzxjhxfyqKcxx.html") {
                if req.body.contains("xfyqjd_id=LEAF1") {
                    assert!(req.body.contains("xh_id=SECRET_XH_ID"));
                    return MockResponse::json(
                        "\u{feff}[{\"KCH\":\"MATH101\",\"KCMC\":\"高等数学\",\"XF\":\"6\",\"XDZT\":\"4\",\"CJ\":\"90\",\"XH\":\"202400001\",\"XM\":\"保密姓名\",\"BJMC\":\"计科2401\"}]",
                    );
                }
                if req.body.contains("xfyqjd_id=qtkcxfyq") {
                    assert!(req.body.contains("cjlrxn=2026"));
                    assert!(req.body.contains("bkcjlrxq=12"));
                    return MockResponse::json(
                        r#"[{"KCH":"OUT1","KCMC":"计划外课","XF":"1","XDZT":"4","CJ":"85","XM":"保密姓名"}]"#,
                    );
                }
                if req.body.contains("xfyqjd_id=cxcyqkxfyq") {
                    return MockResponse::json(
                        r#"[{"XMBH":"CX1","XMMC":"创新竞赛","HDXF":"2","XDZT":"4","CJ":"通过"}]"#,
                    );
                }
            }
            if req.target.contains("xsxyqk_cxJxzxjhxfyqFKcxx.html") {
                assert!(req.body.contains("xfyqjd_id=LEAF2"));
                return MockResponse::json(
                    r#"[{"KCH":"GE01","KCMC":"现代科学导论","JHXF":"2","XDZT":"4","CJ":"88","KCGSMC":"自然科学类","XH_ID":"SECRET_XH_ID"}]"#,
                );
            }
            MockResponse::json("[]")
        });

        let epoch = vault.current_epoch();
        let (_, cancel) = CancelHandle::pair();
        let outcome = block_on(run_task_with_origins(
            test_origins(&server.origin, "http://127.0.0.1:9"),
            &Request::Credit,
            vault,
            epoch,
            None,
            credit.clone(),
            true,
            cancel,
            &mut |_| {},
        ));
        let ApiOutcome::CreditCaptured { capture, .. } = outcome else {
            panic!("expected v2 credit capture");
        };
        let serialized = capture.to_string();
        for forbidden in ["SECRET_XH_ID", "202400001", "保密姓名", "计科2401", "<html"] {
            assert!(!serialized.contains(forbidden), "{forbidden}");
        }
        assert_eq!(capture["schemaVersion"], json!(2));
        assert_eq!(capture["generatedAt"], json!("2026-12-29 10:00"));
        assert_eq!(capture["summaryCounts"]["planTotal"], json!(10));
        let nodes = capture["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[1]["parentId"], json!("ROOT1"));
        assert_eq!(nodes[1]["isLeaf"], json!(true));
        assert_eq!(nodes[2]["parentId"], json!("ROOT1"));
        assert_eq!(
            nodes[2]["courseGroups"],
            json!(["体育类", "自然科学类", "人文社科类"])
        );
        assert_eq!(nodes[1]["courses"][0]["code"], json!("MATH101"));
        assert_eq!(nodes[2]["courses"][0]["credit"], json!(2.0));
        assert_eq!(capture["outsideCourses"].as_array().unwrap().len(), 1);
        assert_eq!(capture["innovationItems"].as_array().unwrap().len(), 1);

        let disk_bytes = std::fs::read(credit.progress_snapshot_path()).unwrap();
        assert!(crate::crypto::CryptoBox::is_encrypted(&disk_bytes));
        assert!(!String::from_utf8_lossy(&disk_bytes).contains("SECRET_XH_ID"));
    }

    #[test]
    fn credit_api_distinguishes_partial_warning_all_leaf_failure_and_http_904() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let two_leaf_html = r#"
            <li id="liR" xfyqjd_id="R" fxfyqjd_id="" sfmjd="0"><div class="title" xfyqjd_id="R"><p id="pR" yqzdxf="4" yxxf="2">主修</p></div>
              <li id="liA" xfyqjd_id="A" fxfyqjd_id="R" sfmjd="1" jdkcsx="1"><div class="title" xfyqjd_id="A" jdkcsx="1"><p id="pA" yqzdxf="2" yxxf="2">模块A</p></div></li>
              <li id="liB" xfyqjd_id="B" fxfyqjd_id="R" sfmjd="1" jdkcsx="4"><div class="title" xfyqjd_id="B" jdkcsx="4"><p id="pB" yqzdxf="2" yxxf="0">模块B</p></div></li>
            </li>
            <div id="qtkcxfyq"></div>
        "#;

        // 部分节点失败 -> 成功但附带显式 warnings
        let partial_server = MockServer::start(move |req| {
            if req.target.contains("xsxyqk_cxXsxyqkIndex.html") {
                return MockResponse {
                    status: 200,
                    headers: vec![("Content-Type".into(), "text/html;charset=UTF-8".into())],
                    body: two_leaf_html.as_bytes().to_vec(),
                };
            }
            if req.body.contains("xfyqjd_id=A") {
                return MockResponse::json(r#"[{"KCH":"A1","KCMC":"课A","XF":"2","XDZT":"4"}]"#);
            }
            MockResponse { status: 500, headers: Vec::new(), body: Vec::new() }
        });
        let epoch = vault.current_epoch();
        let (_, mut cancel) = CancelHandle::pair();
        let log = crate::diagnostics::Diagnostics::open(dir.path(), dir.path());
        cancel.diagnostics = Some(Operation::new(log.clone(), uuid::Uuid::new_v4().to_string(), crate::diagnostics::Module::Credits));
        let outcome = block_on(run_task_with_origins(
            test_origins(&partial_server.origin, "http://127.0.0.1:9"),
            &Request::Credit,
            vault.clone(),
            epoch,
            None,
            credit.clone(),
            true,
            cancel,
            &mut |_| {},
        ));
        let ApiOutcome::CreditCaptured { capture, .. } = outcome else {
            panic!("expected partial capture with warnings");
        };
        let warnings = capture["warnings"].to_string();
        assert!(warnings.contains("部分培养方案节点的课程明细读取失败"));
        assert!(warnings.contains("其他课程"));
        let packed = log.freeze(24).unwrap().contents;
        let snapshot: Value = serde_json::from_str(&packed).unwrap();
        let collect: Vec<_> = snapshot["events"].as_array().unwrap().iter()
            .filter(|event| event["stage"] == "collect").collect();
        assert_eq!(collect.len(), 1);
        assert_eq!(collect[0]["event"], "partial");
        assert_eq!(collect[0]["errorCode"], "invalid_response");
        assert!(!packed.contains("培养方案") && !packed.contains("课A"));

        let failed_server = MockServer::start(move |req| {
            if req.target.contains("xsxyqk_cxXsxyqkIndex.html") {
                return MockResponse { status: 200, headers: vec![], body: two_leaf_html.as_bytes().to_vec() };
            }
            let status = if req.body.contains("xfyqjd_id=A") { 503 } else { 429 };
            MockResponse { status, headers: vec![], body: vec![] }
        });
        let (_, mut cancel) = CancelHandle::pair();
        let trace = uuid::Uuid::new_v4().to_string();
        cancel.diagnostics = Some(Operation::new(log.clone(), &trace, crate::diagnostics::Module::Credits));
        let outcome = block_on(run_task_with_origins(
            test_origins(&failed_server.origin, "http://127.0.0.1:9"),
            &Request::Credit, vault.clone(), epoch, None, credit.clone(), true, cancel, &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::FallbackToWebView { .. }));
        let snapshot: Value = serde_json::from_str(&log.freeze(24).unwrap().contents).unwrap();
        assert!(snapshot["events"].as_array().unwrap().iter().any(|event| event["traceId"] == trace
            && event["event"] == "fallback" && event["errorCode"] == "http_error" && event["httpStatus"] == 503));

        // 叶子遇到 HTTP 904 -> FallbackToWebView
        let rate_limited_server = MockServer::start(move |req| {
            if req.target.contains("xsxyqk_cxXsxyqkIndex.html") {
                return MockResponse {
                    status: 200,
                    headers: vec![("Content-Type".into(), "text/html;charset=UTF-8".into())],
                    body: two_leaf_html.as_bytes().to_vec(),
                };
            }
            MockResponse { status: 904, headers: Vec::new(), body: Vec::new() }
        });
        let (_, cancel) = CancelHandle::pair();
        let outcome = block_on(run_task_with_origins(
            test_origins(&rate_limited_server.origin, "http://127.0.0.1:9"),
            &Request::Credit,
            vault,
            epoch,
            None,
            credit,
            true,
            cancel,
            &mut |_| {},
        ));
        assert!(matches!(outcome, ApiOutcome::FallbackToWebView { reason } if reason.contains("904")));

        let has_extra_html = r#"
            <li id="liR" xfyqjd_id="R" fxfyqjd_id="" sfmjd="0"><div class="title" xfyqjd_id="R"><p id="pR" yqzdxf="2" yxxf="2">主修</p></div>
              <li id="liA" xfyqjd_id="A" fxfyqjd_id="R" sfmjd="1" jdkcsx="1"><div class="title" xfyqjd_id="A" jdkcsx="1"><p id="pA" yqzdxf="2" yxxf="2">模块A</p></div></li>
            </li>
            <script>if (id === 'qtkcxfyq' || id === 'cxcyqkxfyq') { /* 仅脚本字面量，不得触发请求 */ }</script>
        "#;
        assert!(!parse_academic_progress_index_html(has_extra_html).has_outside);
        assert!(!parse_academic_progress_index_html(has_extra_html).has_innovation);

        // 属性边界校验：xfyqjd_id 不得误匹配 fxfyqjd_id
        let tag = r#"<li id="liCHILD" fxfyqjd_id="PARENT_ID" xfyqjd_id="CHILD_ID">"#;
        assert_eq!(extract_html_attr(tag, "xfyqjd_id").as_deref(), Some("CHILD_ID"));
        assert_eq!(extract_html_attr(tag, "fxfyqjd_id").as_deref(), Some("PARENT_ID"));
        assert_eq!(extract_html_attr(r#"<li fxfyqjd_id="PARENT_ONLY">"#, "xfyqjd_id"), None);

        let mut html_headers = HeaderMap::new();
        html_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
        assert!(!looks_like_login_html(
            b"<html><body><a href='/jwglxt/xtgl/login_slogin.html'>logout</a></body></html>",
            &html_headers,
        ));
        assert!(looks_like_login_html(
            b"<html><body><form action='/jwglxt/xtgl/login_slogin.html'></form></body></html>",
            &html_headers,
        ));
        assert!(looks_like_login_html(
            b"<html><body><input type=\"password\" name=\"mm\"></body></html>",
            &html_headers,
        ));
    }

    #[test]
    fn credit_api_parses_jsp_concat_labels_appendto_groups_school_branches_and_strips_start_id() {
        let jsp_template = |xxdm: &str| {
            format!(
                r##"
            <html><body>
              <input type="hidden" name="xxdm" value="{xxdm}">
              <input type="hidden" id="xh_id" value="SECRET_XH">
              <script>
                $("<ul id='ul'><li id='liROOT1' fxfyqjd_id='' xfyqjd_id='ROOT1' sfmjd='0'><div class='title' xfyqjd_id='ROOT1' sfmjd='0'><p class='title1' id='pROOT1' yxxf='8.0' yqzdxf='10' sftg='0'>" +
                  "主修&nbsp;" + $.i18n.get('yqxf') + ":10.0</p></div><div class='more_con' id='kcxxROOT1'></div></li></ul>").appendTo($("#ul2024000001start"));
                $("<ul id='ulROOT1'><li id='liLEAF1' fxfyqjd_id='ROOT1' xfyqjd_id='LEAF1' sfmjd='1'><div class='title' xfyqjd_id='LEAF1' jdkcsx='1' sfmjd='1'><p class='title1' id='pLEAF1' yxxf='6.0' yqzdxf='6' sftg='1'>" +
                  "公共基础必修课&nbsp;" + $.i18n.get('yqxf') + ":6.0</p></div><div class='more_con' id='kcxxLEAF1'></div></li></ul>").appendTo($("#liROOT1"));
                $("<ul id='ulROOT1'><li id='liLEAF2' fxfyqjd_id='ROOT1' xfyqjd_id='LEAF2' sfmjd='1'><div class='title' xfyqjd_id='LEAF2' jdkcsx='4' sfmjd='1'><p class='title1' id='pLEAF2' yxxf='2.0' yqzdxf='4' sftg='0'>" +
                  "其他模块&nbsp;" + $.i18n.get('yqxf') + ":4.0</p></div><div class='more_con' id='kcxxLEAF2'></div></li></ul>").appendTo($("#liROOT1"));
                var name = getJdsxName('4');
                $("<table class='table'><thead>" +
                  "<tr>" + name + ":体育类,自然科学类,人文社科类 </tr>" +
                  "<tr><th>修读状态</th></tr></thead><tbody id='tbodyLEAF2'></tbody></table>").appendTo($("#kcxxLEAF2"));
                if ($("#xxdm").val() == '10005' || $("#xxdm").val() == '10144') {{
                  $("<li id='licxcyqkxfyq'><div class='title' xfyqjd_id='cxcyqkxfyq'><p id='pcxcyqkxfyq'>创新创业情况</p></div></li>").appendTo($("#ul2024000001start"));
                  $("<table><tbody id='tbodycxcyqkxfyq'></tbody></table>").appendTo($("#kcxxcxcyqkxfyq"));
                }} else {{
                  $("<li id='licxcyqkxfyq'><div class='title' xfyqjd_id='cxcyqkxfyq'><p id='pcxcyqkxfyq'>创新创业情况" + $.i18n.get('swsjxx') + "</p></div></li>").appendTo($("#ul2024000001start"));
                }}
                $("<li id='liqtkcxfyq'><div class='title' xfyqjd_id='qtkcxfyq'><p id='pqtkcxfyq'>其他课程</p></div></li>").appendTo($("#ul2024000001start"));
              </script>
            </body></html>
            "##
            )
        };

        let parsed_qlu = parse_academic_progress_index_html(&jsp_template("10431"));
        assert_eq!(parsed_qlu.nodes.len(), 3);
        assert_eq!(parsed_qlu.nodes[0].label, "主修");
        assert_eq!(parsed_qlu.nodes[0].parent_id, None);
        assert_eq!(parsed_qlu.nodes[1].label, "公共基础必修课");
        assert_eq!(parsed_qlu.nodes[1].parent_id.as_deref(), Some("ROOT1"));
        assert_eq!(parsed_qlu.nodes[2].label, "其他模块");
        assert_eq!(
            parsed_qlu.nodes[2].course_groups,
            vec!["体育类", "自然科学类", "人文社科类"]
        );
        assert!(parsed_qlu.has_outside);
        assert!(!parsed_qlu.has_innovation);

        let parsed_10005 = parse_academic_progress_index_html(&jsp_template("10005"));
        assert!(parsed_10005.has_innovation);

        // 确认单引号拼接胶水、孤立首引号与 ' + 尾部也能正确清洗，同时多字节边界安全
        let single_quote_chunk = format!(
            r#"<li id="liSQ" xfyqjd_id="SQ"><p id="pSQ">' + '安全教育模块&nbsp;' + $.i18n.get('yqxf'){}</p></li>"#,
            "中".repeat(12)
        );
        assert_eq!(clean_node_label(&single_quote_chunk, "SQ"), "安全教育模块");
        assert_eq!(
            clean_node_label(r#"<li id="liSQ2"><p id="pSQ2">'艺术体育模块' + $.i18n.get('yqxf')</p></li>"#, "SQ2"),
            "艺术体育模块"
        );

        // appendTo ( 带空格) 边界隔离：后一节点无课程组不得误吞前一节点；静态裸 <tr> 课程组可识别
        let isolated_html = r##"
            <div id="kcxxN1"></div>
            <div id="kcxxN2"></div>
            <div id="kcxxN3"><table><thead><tr>课程组: 艺术类、自然科学类</tr></thead></table></div>
            <script>
              var name = getJdsxName('4');
              $("<tr>" + name + ":人文社科类</tr>").appendTo ($("#kcxxN1"));
              $("<tr><th>修读状态</th></tr>").appendTo($("#kcxxN2"));
              var name = '其他标题';
              $("<tr>" + name + ":不应捕获</tr>").appendTo($("#kcxxN4"));
            </script>
        "##;
        let groups = extract_course_groups_map(isolated_html);
        assert_eq!(groups.get("N1"), Some(&vec!["人文社科类".to_string()]));
        assert_eq!(groups.get("N2"), None);
        assert_eq!(groups.get("N3"), Some(&vec!["艺术类".to_string(), "自然科学类".to_string()]));

        // tbodycxcyqkxfyq 实际存在时，即使页面含“尚无数据信息”仍判定 has_innovation=true；
        // 10005 下仅脚本字面量出现 cxcyqkxfyq 不得误判为 true。
        let tbody_html = r#"<input type="hidden" name="xxdm" value="10431"><p>尚无数据信息</p><tbody id="tbodycxcyqkxfyq"></tbody>"#;
        assert!(parse_academic_progress_index_html(tbody_html).has_innovation);
        let script_only_10005 = r#"<input type="hidden" name="xxdm" value="10005"><script>var k='cxcyqkxfyq'; var s='swsjxx';</script>"#;
        assert!(!parse_academic_progress_index_html(script_only_10005).has_innovation);
    }
}
