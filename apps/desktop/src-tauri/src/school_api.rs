use crate::{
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
    time::Duration,
};
use tauri::Url;
use tokio::sync::watch;

const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
const MAX_REDIRECT_HOPS: usize = 10;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const SCHEDULE_API_PATH: &str = "/jwglxt/kbcx/xskbcx_cxXsgrkb.html?gnmkdm=N253508";
const SCHEDULE_PROBE_PATH: &str = "/jwglxt/kbcx/xskbcx_cxXsKb.html?gnmkdm=index";
const CREDIT_GRADES_PATH: &str = "/jwglxt/cjcx/cjcx_cxXsgrcj.html?doType=query&gnmkdm=N305005";
const PLAN_QUERY_PATH: &str = "/jwglxt/jxzxjhgl/jxzxjhck_cxJxzxjhckIndex.html?doType=query&gnmkdm=N153540";
const PLAN_PAGE_PATH: &str = "/jwglxt/jxzxjhgl/jxzxjhck_cxJxzxjhckIndex.html?gnmkdm=N153540&layout=default";
const PLAN_REQ_PATH: &str = "/jwglxt/jxzxjhgl/jxzxjhck_cxJxzxjhxdyqIndex.html";
const PLAN_NODE_COURSES_PATH: &str = "/jwglxt/jxzxjhgl/jxzxjhxfyq_cxJxzxjhxfyqKcxx.html?gnmkdm=N153540";
const ENROLLED_COURSES_PATH: &str = "/jwglxt/xkcx/xkmdcx_cxXkmdcxIndex.html?doType=query&gnmkdm=N255010";
const SESSION_CHECK_POST_PATH: &str = "/jwglxt/xtgl/index_cxWdyy.html?localeKey=zh_CN&gnmkdm=index";
const SESSION_CHECK_GET_PATH: &str = "/jwglxt/xtgl/index_initMenu.html";

#[derive(Clone)]
pub struct CancelToken {
    rx: watch::Receiver<bool>,
}

#[derive(Clone)]
pub struct CancelHandle {
    tx: watch::Sender<bool>,
}

impl CancelHandle {
    pub fn pair() -> (Self, CancelToken) {
        let (tx, rx) = watch::channel(false);
        (Self { tx }, CancelToken { rx })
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
    SessionExpired,
    RateLimited,
    DisallowedRedirect,
    Cancelled,
    Transport(String),
    Protocol(String),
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
            .map_err(|_| RequestError::Transport("访问教务接口失败或超时，请检查校园网或 VPN".into()))?;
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
                .map_err(|_| RequestError::Transport("读取教务响应中断".into()))?;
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
                Err(RequestError::SessionExpired) if !self.renew_attempted => {
                    self.renew_attempted = true;
                    on_progress(ProgressUpdate {
                        stage: "login",
                        message: "教务会话已过期，正在通过统一身份认证静默续签…".into(),
                        step,
                        total_steps,
                    });
                    self.silent_sso_renew().await?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn classify_response(&self, resp: &ApiResponse) -> Result<(), RequestError> {
        if resp.status == 901 {
            return Err(RequestError::SessionExpired);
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
                    return Err(RequestError::SessionExpired);
                }
            }
            return Err(RequestError::Protocol("教务接口返回了意外的重定向".into()));
        }
        if resp.status == 200 && looks_like_login_html(&resp.body, &resp.headers) {
            return Err(RequestError::SessionExpired);
        }
        if !(200..300).contains(&resp.status) {
            return Err(RequestError::Protocol(format!(
                "教务接口返回 HTTP {}",
                resp.status
            )));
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
                return Err(RequestError::SessionExpired);
            }
            if self.origins.is_academic_url(&resp.url)
                && resp.status == 200
                && !looks_like_login_html(&resp.body, &resp.headers)
            {
                returned_to_academic = true;
                break;
            }
            return Err(RequestError::SessionExpired);
        }

        if !returned_to_academic {
            return Err(RequestError::SessionExpired);
        }

        // 用轻量业务接口确认会话已经可用。
        let check_post = self.url(SESSION_CHECK_POST_PATH)?;
        let post_resp = self
            .send_once(Method::POST, &check_post, Some(""), true, MAX_JSON_BYTES)
            .await?;
        let valid = if post_resp.status == 200 && !looks_like_login_html(&post_resp.body, &post_resp.headers) {
            true
        } else {
            let check_get = self.url(SESSION_CHECK_GET_PATH)?;
            let get_resp = self
                .send_once(Method::GET, &check_get, None, false, MAX_JSON_BYTES)
                .await?;
            get_resp.status == 200 && !looks_like_login_html(&get_resp.body, &get_resp.headers)
        };
        if !valid {
            return Err(RequestError::SessionExpired);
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
    let mut session = match ApiSession::new(origins, vault, vault_epoch, initial_jar, keep_login, cancel) {
        Ok(session) => session,
        Err(reason) => return ApiOutcome::FallbackToWebView { reason },
    };
    let result = match request {
        Request::Schedule(options) => fetch_schedule(&mut session, options, on_progress).await,
        Request::Grade(options) => fetch_grade_export(&mut session, options, on_progress).await,
        Request::Credit => fetch_credit_report(&mut session, &credit_store, on_progress).await,
    };
    match result {
        Ok(outcome) => {
            session.persist_jar();
            outcome
        }
        Err(RequestError::Cancelled) => ApiOutcome::Cancelled,
        Err(RequestError::SessionExpired) => ApiOutcome::NeedsLogin {
            reason: "本地登录态已失效，请在教务窗口登录后自动继续快速接口".into(),
        },
        Err(RequestError::RateLimited) => ApiOutcome::FallbackToWebView {
            reason: "教务系统触发限流（HTTP 904），正在切换浏览器通道".into(),
        },
        Err(RequestError::DisallowedRedirect) => ApiOutcome::Failed("检测到未授权的重定向，已拒绝发送登录凭据".into()),
        Err(RequestError::Transport(message)) => ApiOutcome::Failed(message),
        Err(RequestError::Protocol(message)) => ApiOutcome::FallbackToWebView {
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
                | RequestError::SessionExpired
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
        .map_err(|_| RequestError::Protocol("课表接口返回非 JSON 数据".into()))?;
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
            .map_err(|_| RequestError::Protocol("导出接口未返回有效的 Excel 文件".into()))?;
        let stamp = Local::now().format("%Y%m%d_%H%M%S_%3f");
        let file = options.output_dir.join(format!(
            "齐鲁工业大学分项成绩_{}_第{term_num}学期_{stamp}.{extension}",
            options.academic_year
        ));
        match workbook::save_grade_export(&file, &resp.body, term_num) {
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
                return Err(RequestError::Protocol("导出的成绩文件学期与所选学期不一致".into()));
            }
            Err(GradeExportError::Workbook(error)) => {
                return Err(RequestError::Protocol(error.to_string()));
            }
        }
    }
    Err(RequestError::Protocol("未能完成分项成绩导出".into()))
}

async fn fetch_credit_report(
    session: &mut ApiSession,
    credit_store: &CreditRulesStore,
    on_progress: &mut impl FnMut(ProgressUpdate),
) -> Result<ApiOutcome, RequestError> {
    let total_steps = 5;
    let mut warnings = Vec::<String>::new();

    // ① 全量成绩
    on_progress(ProgressUpdate {
        stage: "grades",
        message: "正在拉取全部学期成绩…".into(),
        step: 1,
        total_steps,
    });
    let grades_url = session.url(CREDIT_GRADES_PATH)?;
    let nd = chrono::Utc::now().timestamp_millis().to_string();
    let grades_base_form = encode_form(&[
        ("xnm", ""),
        ("xqm", ""),
        ("sfzgcj", ""),
        ("kcbj", ""),
        ("pkey", ""),
        ("_search", "false"),
        ("nd", &nd),
        // application/x-www-form-urlencoded 中 '+' 表示空格，不能传字面 "+" 以免被编码成 %2B。
        ("queryModel.sortName", " "),
        ("queryModel.sortOrder", "asc"),
        ("time", "0"),
    ]);
    let raw_grades = query_paginated(session, &grades_url, &grades_base_form, on_progress, 1, total_steps).await?;

    let mut jg_id = String::new();
    let mut njdm_id = String::new();
    let mut zyh_id = String::new();
    let mut latest_xnm = String::new();
    let mut items: Vec<Map<String, Value>> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for item in &raw_grades {
        if jg_id.is_empty() {
            jg_id = value_as_trimmed_string(item.get("jg_id"));
        }
        if njdm_id.is_empty() {
            njdm_id = value_as_trimmed_string(item.get("njdm_id"));
        }
        if zyh_id.is_empty() {
            zyh_id = value_as_trimmed_string(item.get("zyh_id"));
        }
        let xnm_val = value_as_trimmed_string(item.get("xnm"));
        if xnm_val.len() == 4 && xnm_val.bytes().all(|b| b.is_ascii_digit()) && xnm_val > latest_xnm {
            latest_xnm = xnm_val;
        }
        if value_as_trimmed_string(item.get("cjsfzf")) == "是" {
            continue;
        }
        let key = json!([
            value_as_trimmed_string(item.get("kch").or_else(|| item.get("kcmc"))),
            value_as_trimmed_string(item.get("xnm")),
            value_as_trimmed_string(item.get("xqm")),
        ])
        .to_string();
        if seen.insert(key) {
            items.push(item.clone());
        }
    }

    // ② 本人培养方案列表
    on_progress(ProgressUpdate {
        stage: "plan",
        message: "正在读取培养方案…".into(),
        step: 2,
        total_steps,
    });
    let mut plan_html = String::new();
    let mut course_map: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let plan_id = resolve_student_plan_id(session, &jg_id, &njdm_id, &zyh_id, on_progress, 2, total_steps).await?;

    // ③ 修读要求树 HTML + ④ 节点课程映射
    if let Some(id) = plan_id {
        on_progress(ProgressUpdate {
            stage: "plan",
            message: "正在解析修读要求与官方课程映射…".into(),
            step: 3,
            total_steps,
        });
        let req_url = session.url(&format!(
            "{PLAN_REQ_PATH}?jxzxjhxx_id={}&gnmkdm=N153540&layout=default",
            encode_form_component(&id)
        ))?;
        match session
            .request_with_renew(Method::GET, &req_url, None, true, MAX_JSON_BYTES, on_progress, 3, total_steps)
            .await
        {
            Ok(resp) => {
                plan_html = edge_trim(&String::from_utf8_lossy(&resp.body)).to_string();
                let nodes = extract_requirement_nodes(&plan_html);
                on_progress(ProgressUpdate {
                    stage: "plan",
                    message: format!("正在读取官方课程映射（{} 个模块）…", nodes.len()),
                    step: 4,
                    total_steps,
                });
                let map_url = session.url(PLAN_NODE_COURSES_PATH)?;
                for (node_id, jdkcsx) in nodes {
                    let body = encode_form(&[("xfyqjd_id", &node_id), ("jdkcsx", &jdkcsx)]);
                    match session
                        .request_with_renew(Method::POST, &map_url, Some(&body), true, MAX_JSON_BYTES, on_progress, 4, total_steps)
                        .await
                    {
                        Ok(course_resp) => {
                            if let Ok(Value::Array(list)) = parse_json_bytes(&course_resp.body) {
                                let mapped: Vec<Value> = list
                                    .into_iter()
                                    .filter_map(|entry| {
                                        let obj = entry.as_object()?;
                                        Some(json!({
                                            "code": value_as_trimmed_string(obj.get("KCH")),
                                            "name": value_as_trimmed_string(obj.get("KCMC")),
                                        }))
                                    })
                                    .collect();
                                course_map.insert(node_id, mapped);
                            } else {
                                warnings.push("部分官方课程映射未读取到，对应课程使用关键词归类，请核对结果。".into());
                            }
                        }
                        Err(RequestError::Cancelled) => return Err(RequestError::Cancelled),
                        Err(RequestError::SessionExpired) => return Err(RequestError::SessionExpired),
                        Err(RequestError::DisallowedRedirect) => return Err(RequestError::DisallowedRedirect),
                        Err(_) => {
                            warnings.push("部分官方课程映射未读取到，对应课程使用关键词归类，请核对结果。".into());
                        }
                    }
                }
            }
            Err(RequestError::Cancelled) => return Err(RequestError::Cancelled),
            Err(RequestError::SessionExpired) => return Err(RequestError::SessionExpired),
            Err(RequestError::DisallowedRedirect) => return Err(RequestError::DisallowedRedirect),
            Err(_) => {
                warnings.push("培养方案读取失败，使用内置 24/25 级要求与已保存的调整值。".into());
            }
        }
    } else {
        warnings.push("未定位到本人唯一培养方案，使用内置 24/25 级要求与已保存的调整值。".into());
    }

    // ⑤ 最新学年在修课程（xqm 留空一次拉全年）
    if !latest_xnm.is_empty() {
        on_progress(ProgressUpdate {
            stage: "grades",
            message: format!("正在读取 {latest_xnm} 学年在修课程…"),
            step: 5,
            total_steps,
        });
        let enrolled_url = session.url(ENROLLED_COURSES_PATH)?;
        let nd_enrolled = chrono::Utc::now().timestamp_millis().to_string();
        let enrolled_form = encode_form(&[
            ("xnm", &latest_xnm),
            ("xqm", ""),
            ("kkxy_id", ""),
            ("kclbdm", ""),
            ("kcxzmc", ""),
            ("kch", ""),
            ("kklxdm", ""),
            ("kkzt", "1"),
            ("jxbmc", ""),
            ("jsxx", ""),
            ("kcgsdm", ""),
            ("xdbj", ""),
            ("fxbj", ""),
            ("cxbj", ""),
            ("zxbj", ""),
            ("sfzbh_kcflsj", ""),
            ("cxlx", ""),
            ("zyfx_id", ""),
            ("xklc", ""),
            ("xkly", ""),
            ("_search", "false"),
            ("nd", &nd_enrolled),
            ("queryModel.sortName", "xkbjmc,xnmc,xqmc,kkxymc,kch,jxbmc,xh "),
            ("queryModel.sortOrder", "asc"),
            ("time", "0"),
        ]);
        match query_paginated(session, &enrolled_url, &enrolled_form, on_progress, 5, total_steps).await {
            Ok(enrolled) => {
                for item in enrolled {
                    let key = json!([
                        value_as_trimmed_string(item.get("kch")),
                        if value_as_trimmed_string(item.get("xnm")).is_empty() {
                            latest_xnm.clone()
                        } else {
                            value_as_trimmed_string(item.get("xnm"))
                        },
                        value_as_trimmed_string(item.get("xqm")),
                    ])
                    .to_string();
                    if seen.insert(key) {
                        let mut row = Map::new();
                        for field in ["kch", "kcmc", "xf", "kclbmc", "kcxzmc", "xqm"] {
                            if let Some(val) = item.get(field) {
                                row.insert(field.to_string(), val.clone());
                            }
                        }
                        row.insert("cj".into(), Value::String(String::new()));
                        row.insert(
                            "xnm".into(),
                            item.get("xnm")
                                .cloned()
                                .unwrap_or_else(|| Value::String(latest_xnm.clone())),
                        );
                        items.push(row);
                    }
                }
            }
            Err(RequestError::Cancelled) => return Err(RequestError::Cancelled),
            Err(RequestError::SessionExpired) => return Err(RequestError::SessionExpired),
            Err(RequestError::DisallowedRedirect) => return Err(RequestError::DisallowedRedirect),
            Err(_) => {
                warnings.push("部分在修课程读取失败，在修学分与选课建议可能不完整，请核对学校选课名单。".into());
            }
        }
    }

    if items.is_empty() {
        return Err(RequestError::Protocol("没有读取到任何成绩记录".into()));
    }

    if session.cancel.is_cancelled() {
        return Err(RequestError::Cancelled);
    }
    let mut deduped_warnings = Vec::new();
    for w in warnings {
        if !deduped_warnings.contains(&w) {
            deduped_warnings.push(w);
        }
    }
    let plan_snapshot = json!({ "html": plan_html, "course_map": course_map, "items": [] });
    credit_store
        .save_plan_snapshot(&plan_snapshot)
        .map_err(|err| RequestError::Transport(err.to_string()))?;
    let sanitized_items = credit_store
        .save_grades_snapshot(&items)
        .map_err(|err| RequestError::Transport(err.to_string()))?;
    let capture = json!({
        "html": plan_html,
        "course_map": course_map,
        "items": sanitized_items,
        "warnings": deduped_warnings,
    });
    Ok(ApiOutcome::CreditCaptured {
        capture,
        directory: credit_store.directory.clone(),
    })
}

async fn resolve_student_plan_id(
    session: &mut ApiSession,
    jg_id: &str,
    njdm_id: &str,
    zyh_id: &str,
    on_progress: &mut impl FnMut(ProgressUpdate),
    step: u32,
    total_steps: u32,
) -> Result<Option<String>, RequestError> {
    if jg_id.is_empty() || njdm_id.is_empty() || zyh_id.is_empty() {
        // 新生无成绩时仅做轻量探测，无法唯一定位则回退默认规则；致命错误仍须向上传递。
        let page_url = session.url(PLAN_PAGE_PATH)?;
        match session
            .request_with_renew(Method::GET, &page_url, None, false, MAX_JSON_BYTES, on_progress, step, total_steps)
            .await
        {
            Ok(_) => return Ok(None),
            Err(
                error @ (RequestError::Cancelled
                | RequestError::DisallowedRedirect
                | RequestError::SessionExpired
                | RequestError::RateLimited),
            ) => return Err(error),
            Err(_) => return Ok(None),
        }
    }
    let plan_url = session.url(PLAN_QUERY_PATH)?;
    let nd = chrono::Utc::now().timestamp_millis().to_string();
    let form = encode_form(&[
        ("jg_id", jg_id),
        ("njdm_id", njdm_id),
        ("zyh_id", zyh_id),
        ("dlbs", ""),
        ("currentPage_cx", "1"),
        ("_search", "false"),
        ("nd", &nd),
        ("queryModel.showCount", "15"),
        ("queryModel.currentPage", "1"),
        ("queryModel.sortName", ""),
        ("queryModel.sortOrder", "asc"),
        ("time", "0"),
    ]);
    let resp = session
        .request_with_renew(Method::POST, &plan_url, Some(&form), true, MAX_JSON_BYTES, on_progress, step, total_steps)
        .await?;
    let Ok(data) = parse_json_bytes(&resp.body) else {
        return Ok(None);
    };
    let Some(list) = data.get("items").and_then(Value::as_array) else {
        return Ok(None);
    };
    if list.is_empty() {
        return Ok(None);
    }
    // 校验返回列表是否匹配本人（避免服务端忽略过滤返回全校方案）。
    let matching: Vec<&Map<String, Value>> = list
        .iter()
        .filter_map(Value::as_object)
        .filter(|item| {
            let item_jg = value_as_trimmed_string(item.get("jg_id"));
            let item_nj = value_as_trimmed_string(item.get("njdm_id"));
            let item_zy = value_as_trimmed_string(item.get("zyh_id"));
            (item_jg.is_empty() || item_jg == jg_id)
                && (item_nj.is_empty() || item_nj == njdm_id)
                && (item_zy.is_empty() || item_zy == zyh_id)
        })
        .collect();
    if matching.len() != 1 {
        return Ok(None);
    }
    let id = Some(value_as_trimmed_string(matching[0].get("jxzxjhxx_id")))
        .filter(|id| !id.is_empty());
    Ok(id)
}

async fn query_paginated(
    session: &mut ApiSession,
    url: &Url,
    base_form: &str,
    on_progress: &mut impl FnMut(ProgressUpdate),
    step: u32,
    total_steps: u32,
) -> Result<Vec<Map<String, Value>>, RequestError> {
    let mut items = Vec::new();
    for page in 1..=20 {
        let body = format!("{base_form}&queryModel.showCount=1000&queryModel.currentPage={page}");
        let resp = session
            .request_with_renew(Method::POST, url, Some(&body), true, MAX_JSON_BYTES, on_progress, step, total_steps)
            .await?;
        let data: Value = parse_json_bytes(&resp.body)
            .map_err(|_| RequestError::Protocol("教务查询返回非 JSON 数据".into()))?;
        let total_result = data.get("totalResult");
        let total_page = data.get("totalPage");
        if page == 1
            && data.get("items").is_none_or(Value::is_null)
            && matches!(total_result.and_then(|v| value_as_trimmed_string(Some(v)).parse::<u64>().ok()), Some(0))
            && matches!(total_page.and_then(|v| value_as_trimmed_string(Some(v)).parse::<u64>().ok()), Some(0))
        {
            return Ok(items);
        }
        let Some(page_items) = data.get("items").and_then(Value::as_array) else {
            return Err(RequestError::Protocol("教务分页响应缺少 items 列表".into()));
        };
        for entry in page_items {
            if let Some(obj) = entry.as_object() {
                items.push(obj.clone());
            }
        }
        let max_page = total_page
            .and_then(|v| value_as_trimmed_string(Some(v)).parse::<u32>().ok())
            .unwrap_or(0);
        if page_items.len() < 1000 && !(max_page > page) {
            return Ok(items);
        }
        if max_page > 0 && page >= max_page {
            return Ok(items);
        }
    }
    Err(RequestError::Protocol("教务记录分页过多，未生成不完整统计".into()))
}

fn extract_requirement_nodes(html: &str) -> Vec<(String, String)> {
    static LI_RE: OnceLock<Regex> = OnceLock::new();
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static JDKCSX_RE: OnceLock<Regex> = OnceLock::new();

    let li_re = LI_RE.get_or_init(|| Regex::new(r"li id='li([0-9A-Fa-f]{32})'").expect("valid regex"));
    let title_re = TITLE_RE
        .get_or_init(|| Regex::new(r"id='p[0-9A-Fa-f]{32}'\s+yqzdxf='[\d.]+'\s*>([^<]*)").expect("valid regex"));
    let jdkcsx_re = JDKCSX_RE.get_or_init(|| Regex::new(r"class='more' jdkcsx='([^']*)'").expect("valid regex"));

    let matches: Vec<_> = li_re.captures_iter(html).collect();
    let mut seen = HashSet::new();
    let mut nodes = Vec::new();
    for (index, cap) in matches.iter().enumerate() {
        let Some(whole) = cap.get(0) else { continue };
        let node_id = cap.get(1).map(|m| m.as_str()).unwrap_or_default();
        if node_id.is_empty() || !seen.insert(node_id.to_string()) {
            continue;
        }
        let start = ceil_char_boundary(html, whole.start());
        let raw_end = matches
            .get(index + 1)
            .and_then(|next| next.get(0))
            .map(|m| m.start())
            .unwrap_or_else(|| whole.start().saturating_add(6000));
        let end = floor_char_boundary(html, raw_end);
        if end <= start {
            continue;
        }
        let chunk = &html[start..end];
        let title = title_re
            .captures(chunk)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or_default();
        if !(title.contains("思想政治理论")
            || title.contains("安全教育")
            || title.contains("艺术体育")
            || title.contains("四史")
            || title.contains("文化"))
        {
            continue;
        }
        let jdkcsx = jdkcsx_re
            .captures(chunk)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or("1");
        nodes.push((node_id.to_string(), jdkcsx.to_string()));
    }
    nodes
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

        let (_, cancel) = CancelHandle::pair();
        let epoch = vault.current_epoch();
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
        let (_, cancel) = CancelHandle::pair();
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
        let (_guard, cancel) = CancelHandle::pair();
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
    }

    #[test]
    fn credit_api_fetches_all_stages_handles_multibyte_html_and_strips_pii() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let node_id = "0123456789abcdef0123456789abcdef";
        let padding = "中".repeat(2100);
        let plan_html = format!(
            "<li id='li{node_id}'><p id='p{node_id}' yqzdxf='2'>思想政治理论课</p><a class='more' jdkcsx='1'>更多</a>{padding}</li>"
        );
        let plan_html_clone = plan_html.clone();
        let server = MockServer::start(move |req| {
            if req.target.contains("cjcx_cxXsgrcj.html") {
                assert!(req.body.contains("queryModel.sortName=+&"));
                assert!(!req.body.contains("queryModel.sortName=%2B"));
                return MockResponse::json(
                    "\u{feff}{\"totalResult\":2,\"totalPage\":1,\"items\":[{\"kch\":\"G001\",\"kcmc\":\"党史学习\",\"xf\":\"1\",\"cj\":\"90\",\"cjsfzf\":\"否\",\"xnm\":\"2025\",\"xqm\":\"3\",\"jg_id\":\"J1\",\"njdm_id\":\"2024\",\"zyh_id\":\"Z1\",\"xh\":\"202400001\",\"xm\":\"保密姓名\"},{\"kch\":\"G002\",\"kcmc\":\"作废课程\",\"xf\":\"1\",\"cj\":\"0\",\"cjsfzf\":\"是\",\"xnm\":\"2025\",\"xqm\":\"3\"}]}",
                );
            }
            if req.target.contains("jxzxjhck_cxJxzxjhckIndex.html") {
                return MockResponse::json(
                    r#"{"items":[{"jxzxjhxx_id":"PLAN1","jg_id":"J1","njdm_id":"2024","zyh_id":"Z1"}]}"#,
                );
            }
            if req.target.contains("jxzxjhck_cxJxzxjhxdyqIndex.html") {
                return MockResponse {
                    status: 200,
                    headers: vec![("Content-Type".into(), "text/html;charset=UTF-8".into())],
                    body: plan_html_clone.as_bytes().to_vec(),
                };
            }
            if req.target.contains("jxzxjhxfyq_cxJxzxjhxfyqKcxx.html") {
                return MockResponse::json(r#"[{"KCH":"G001","KCMC":"党史学习"}]"#);
            }
            if req.target.contains("xkmdcx_cxXkmdcxIndex.html") {
                return MockResponse::json(
                    r#"{"totalResult":1,"totalPage":1,"items":[{"kch":"G003","kcmc":"文化素质","xf":"2","xnm":"2025","xqm":"12"}]}"#,
                );
            }
            MockResponse::json("{}")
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
            panic!("expected credit capture");
        };
        assert_eq!(capture["course_map"][node_id][0]["code"], json!("G001"));
        let items = capture["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item.get("xh").is_none() && item.get("xm").is_none()));
        let saved_disk = std::fs::read(credit.directory.join("grades_snapshot.json")).unwrap();
        assert!(crate::crypto::CryptoBox::is_encrypted(&saved_disk));
        assert!(!String::from_utf8_lossy(&saved_disk).contains("202400001"));
    }

    #[test]
    fn rejects_single_mismatched_plan_item_and_tightens_login_html_detection() {
        let dir = TempDir::new().unwrap();
        let (vault, credit) = fixture(&dir);
        seed_cookies(&vault);
        let server = MockServer::start(|req| {
            if req.target.contains("cjcx_cxXsgrcj.html") {
                return MockResponse::json(
                    r#"{"totalResult":1,"totalPage":1,"items":[{"kch":"G001","kcmc":"合成课","xf":"1","cj":"90","cjsfzf":"否","xnm":"2025","xqm":"3","jg_id":"J1","njdm_id":"2024","zyh_id":"Z1"}]}"#,
                );
            }
            if req.target.contains("jxzxjhck_cxJxzxjhckIndex.html") {
                // Single item, but belongs to another college/grade/major.
                return MockResponse::json(
                    r#"{"items":[{"jxzxjhxx_id":"OTHER","jg_id":"J9","njdm_id":"2021","zyh_id":"Z9"}]}"#,
                );
            }
            if req.target.contains("xkmdcx_cxXkmdcxIndex.html") {
                return MockResponse::json(r#"{"totalResult":0,"totalPage":0,"items":null}"#);
            }
            MockResponse::json("{}")
        });
        let epoch = vault.current_epoch();
        let (_guard, cancel) = CancelHandle::pair();
        let outcome = block_on(run_task_with_origins(
            test_origins(&server.origin, "http://127.0.0.1:9"),
            &Request::Credit,
            vault,
            epoch,
            None,
            credit,
            true,
            cancel,
            &mut |_| {},
        ));
        let ApiOutcome::CreditCaptured { capture, .. } = outcome else {
            panic!("expected fallback credit capture when single plan mismatches");
        };
        assert_eq!(capture["html"], json!(""));
        assert!(capture["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap_or_default().contains("未定位到本人唯一培养方案")));

        let mut html_headers = HeaderMap::new();
        html_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
        // Normal menu page mentioning logout link should NOT be misclassified as a login page.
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
}
