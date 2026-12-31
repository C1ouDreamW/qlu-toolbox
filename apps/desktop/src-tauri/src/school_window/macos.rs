use super::{
    navigation_allowed, school_origin, transfer::MAX_MESSAGE_BYTES, valid_download_length,
    NativeEvent, DOWNLOAD_FAILED, DOWNLOAD_SIZE_ERROR, SESSION,
};
use crate::{
    session_vault::{normalize_allowed_domain, SessionVault, StoredCookie},
    workbook::MAX_WORKBOOK_BYTES,
};
use chrono::Utc;
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, ProtocolObject},
    DeclaredClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_foundation::{
    ns_string, NSArray, NSDate, NSDictionary, NSError, NSHTTPCookie, NSHTTPCookieDomain,
    NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookiePropertyKey,
    NSHTTPCookieSameSiteLax, NSHTTPCookieSameSitePolicy, NSHTTPCookieSameSiteStrict,
    NSHTTPCookieSecure, NSHTTPCookieValue, NSObjectProtocol, NSProgressReporting, NSRunLoop,
    NSRunLoopCommonModes, NSString, NSTimer, NSData, NSURLResponse, NSURL, NSUUID,
};
use objc2_web_kit::{
    WKDownload, WKDownloadDelegate, WKDownloadRedirectPolicy, WKNavigation,
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKScriptMessage, WKScriptMessageHandler, WKUserContentController,
    WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    ptr::NonNull,
    rc::Rc,
    sync::mpsc::SyncSender,
};
use tauri::Url;
use tempfile::TempDir;
use uuid::Uuid;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SyncSender<NativeEvent>]
    struct CaptureHandler;

    unsafe impl NSObjectProtocol for CaptureHandler {}

    unsafe impl WKScriptMessageHandler for CaptureHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            // WebKit supplies both the frame and its security origin independently of the message.
            let frame = unsafe { message.frameInfo() };
            if !unsafe { frame.isMainFrame() } {
                return;
            }
            let origin = unsafe { frame.securityOrigin() };
            let port = unsafe { origin.port() };
            if unsafe { origin.protocol() }.to_string() != "https"
                || unsafe { origin.host() }.to_string() != "jw.qlu.edu.cn"
                || !matches!(port, 0 | 443)
            {
                return;
            }
            let Ok(body) = (unsafe { message.body() }).downcast::<NSString>() else { return };
            if body.length() > MAX_MESSAGE_BYTES {
                return;
            }
            let body = body.to_string();
            if body.len() > MAX_MESSAGE_BYTES {
                return;
            }
            let url = unsafe { frame.request() }.URL().and_then(|url| url.absoluteString());
            if let Some(url) = url {
                let _ = self.ivars().try_send(NativeEvent::Message(url.to_string(), body));
            }
        }
    }
);

pub(super) fn configuration(
    identifier: &str,
    keep: bool,
    events: SyncSender<NativeEvent>,
) -> Result<Retained<WKWebViewConfiguration>, &'static str> {
    let main = MainThreadMarker::new().ok_or("教务 WebView 必须在主线程初始化")?;
    let handler = main.alloc::<CaptureHandler>().set_ivars(events);
    // The fresh controller retains the handler for the lifetime of its configuration and view.
    unsafe {
        let handler: Retained<CaptureHandler> = msg_send![super(handler), init];
        let controller = WKUserContentController::new(main);
        controller.addScriptMessageHandler_name(
            ProtocolObject::from_ref(&*handler),
            ns_string!("lumatileCapture"),
        );
        let config = WKWebViewConfiguration::new(main);
        config.setUserContentController(&controller);
        let store = if !keep {
            WKWebsiteDataStore::nonPersistentDataStore(main)
        } else if super::mac_named_web_stores() {
            let id = NSUUID::from_bytes(super::mac_school_store(identifier));
            WKWebsiteDataStore::dataStoreForIdentifier(&id, main)
        } else {
            WKWebsiteDataStore::defaultDataStore(main)
        };
        config.setWebsiteDataStore(&store);
        Ok(config)
    }
}

pub(super) struct NavigationState {
    session: Uuid,
    events: SyncSender<NativeEvent>,
    download: RefCell<Option<ActiveDownload>>,
    generation: Cell<u64>,
}

struct ActiveDownload {
    handle: Retained<WKDownload>,
    timer: Retained<NSTimer>,
}

impl Drop for ActiveDownload {
    fn drop(&mut self) {
        self.timer.invalidate();
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = NavigationState]
    pub(super) struct NavigationHandler;

    unsafe impl NSObjectProtocol for NavigationHandler {}

    unsafe impl WKNavigationDelegate for NavigationHandler {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            decide: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = native_url(unsafe { action.request() }.URL());
            let policy = match url {
                Some(url) if url.as_str() == "about:blank" => WKNavigationActionPolicy::Allow,
                Some(url) if navigation_allowed(&url) => WKNavigationActionPolicy::Allow,
                _ => WKNavigationActionPolicy::Cancel,
            };
            decide.call((policy,));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _: &WKWebView,
            nav: &WKNavigationResponse,
            decide: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let response = unsafe { nav.response() };
            let url = native_url(response.URL());
            let policy = match url {
                Some(url) if !navigation_allowed(&url) => WKNavigationResponsePolicy::Cancel,
                Some(url) if self.allowed_download(&url) => WKNavigationResponsePolicy::Download,
                Some(_) if unsafe { nav.canShowMIMEType() } => WKNavigationResponsePolicy::Allow,
                _ => WKNavigationResponsePolicy::Cancel,
            };
            decide.call((policy,));
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn became_download(&self, _: &WKWebView, _: &WKNavigationResponse, download: &WKDownload) {
            unsafe {
                download.setDelegate(Some(ProtocolObject::from_ref(self)));
            }
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn started(&self, _: &WKWebView, _: Option<&WKNavigation>) {
            let generation = &self.ivars().generation;
            generation.set(generation.get().wrapping_add(1));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn loaded(&self, view: &WKWebView, _: Option<&WKNavigation>) {
            if let Some(url) = native_url(unsafe { view.URL() }) {
                let _ = self
                    .ivars()
                    .events
                    .try_send(NativeEvent::MacPage(url.to_string(), self.generation()));
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed(&self, _: &WKWebView, _: Option<&WKNavigation>, error: &NSError) {
            self.load_failed(error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed_after_commit(&self, _: &WKWebView, _: Option<&WKNavigation>, error: &NSError) {
            self.load_failed(error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _: &WKWebView) {
            let _ = self.ivars().events.try_send(NativeEvent::Closed);
        }
    }

    unsafe impl WKDownloadDelegate for NavigationHandler {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_file(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            _: &NSString,
            decide: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            let destination = native_url(response.URL())
                .filter(|_| self.ivars().download.borrow().is_none())
                .and_then(|url| {
                    SESSION.with(|slot| {
                        let mut slot = slot.try_borrow_mut().ok()?;
                        slot.as_mut()
                            .filter(|session| session.session_id == self.ivars().session)?
                            .begin_download(url.as_str())
                    })
                });
            let Some(destination) = destination else {
                decide.call((std::ptr::null_mut(),));
                return;
            };
            if !valid_download_length(response.expectedContentLength()) {
                let _ = self
                    .ivars()
                    .events
                    .try_send(NativeEvent::NativeDownload(Err(DOWNLOAD_SIZE_ERROR)));
                decide.call((std::ptr::null_mut(),));
                return;
            }
            let path = NSURL::fileURLWithPath(&NSString::from_str(&destination.to_string_lossy()));
            self.watch_download(download, destination);
            decide.call((Retained::as_ptr(&path).cast_mut(),));
        }

        #[unsafe(method(download:willPerformHTTPRedirection:newRequest:decisionHandler:))]
        fn download_redirect(
            &self,
            _: &WKDownload,
            _: &objc2_foundation::NSHTTPURLResponse,
            request: &objc2_foundation::NSURLRequest,
            decide: &block2::DynBlock<dyn Fn(WKDownloadRedirectPolicy)>,
        ) {
            let policy = if native_url(request.URL()).is_some_and(|url| self.allowed_download(&url))
            {
                WKDownloadRedirectPolicy::Allow
            } else {
                WKDownloadRedirectPolicy::Cancel
            };
            decide.call((policy,));
        }

        #[unsafe(method(downloadDidFinish:))]
        fn download_finished(&self, download: &WKDownload) {
            self.finish_download(download, Ok(()));
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn download_failed(&self, download: &WKDownload, _: &NSError, _: Option<&NSData>) {
            self.finish_download(download, Err(DOWNLOAD_FAILED));
        }
    }
);

impl NavigationHandler {
    pub(super) fn generation(&self) -> u64 {
        self.ivars().generation.get()
    }

    pub(super) fn evaluate(&self, view: &wry::WebView, token: Uuid, script: &str) {
        use wry::WebViewExtMacOS;

        let events = self.ivars().events.clone();
        let generation = self.generation();
        super::webkit_eval::evaluate(&view.webview(), script, move |success| {
            if !success {
                let _ = events.try_send(NativeEvent::ScriptFailure(token, generation));
            }
        });
    }

    fn allowed_download(&self, url: &Url) -> bool {
        school_origin(url)
            && SESSION.with(|slot| {
                slot.try_borrow().ok().is_some_and(|slot| {
                    slot.as_ref().is_some_and(|session| {
                        session.session_id == self.ivars().session
                            && session.download_kind(url.as_str()).is_some()
                    })
                })
            })
    }

    fn watch_download(&self, download: &WKDownload, destination: PathBuf) {
        let progress = download.progress();
        let events = self.ivars().events.clone();
        let check = block2::RcBlock::new(move |timer: NonNull<NSTimer>| {
            let oversized = progress.completedUnitCount() > MAX_WORKBOOK_BYTES as i64
                || std::fs::metadata(&destination)
                    .is_ok_and(|file| file.len() > MAX_WORKBOOK_BYTES as u64);
            if oversized
                && events
                    .try_send(NativeEvent::NativeDownload(Err(DOWNLOAD_SIZE_ERROR)))
                    .is_ok()
            {
                unsafe { timer.as_ref() }.invalidate();
            }
        });
        // Common modes also cover native event tracking while the window is being dragged.
        let timer = unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(0.2, true, &check);
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            timer
        };
        self.ivars().download.replace(Some(ActiveDownload {
            handle: download.retain(),
            timer,
        }));
    }

    fn finish_download(&self, download: &WKDownload, result: Result<(), super::DownloadError>) {
        let mut active = self.ivars().download.borrow_mut();
        if active
            .as_ref()
            .is_some_and(|active| std::ptr::eq(&*active.handle, download))
        {
            active.take();
            let _ = self
                .ivars()
                .events
                .try_send(NativeEvent::NativeDownload(result));
        }
    }

    pub(super) fn cancel_download(&self, temp: TempDir) {
        let Some(active) = self.ivars().download.borrow_mut().take() else {
            return;
        };
        active.timer.invalidate();
        // Keep the private destination alive until WebKit has stopped writing.
        let temp = RefCell::new(Some(temp));
        let done = block2::RcBlock::new(move |_: *mut NSData| {
            temp.borrow_mut().take();
        });
        unsafe {
            active.handle.setDelegate(None);
            active.handle.cancel(Some(&done));
        }
    }

    fn load_failed(&self, error: &NSError) {
        // WebKit reports these codes for a cancelled navigation or an attachment handled by its download delegate.
        if !matches!(error.code(), -999 | 102) {
            let _ = self.ivars().events.try_send(NativeEvent::NetworkFailure);
        }
    }
}

pub(super) fn install_navigation(
    view: &wry::WebView,
    session: Uuid,
    events: SyncSender<NativeEvent>,
) -> Result<Retained<NavigationHandler>, &'static str> {
    use wry::WebViewExtMacOS;
    let main = MainThreadMarker::new().ok_or("教务 WebView 必须在主线程初始化")?;
    let handler = main
        .alloc::<NavigationHandler>()
        .set_ivars(NavigationState {
            session,
            events,
            download: RefCell::new(None),
            generation: Cell::new(0),
        });
    unsafe {
        let handler: Retained<NavigationHandler> = msg_send![super(handler), init];
        view.webview()
            .setNavigationDelegate(Some(ProtocolObject::from_ref(&*handler)));
        Ok(handler)
    }
}

pub(super) fn inject_cookies_and_notify(
    view: &wry::WebView,
    cookies: &[StoredCookie],
    events: SyncSender<NativeEvent>,
    session_id: Uuid,
) {
    use wry::WebViewExtMacOS;

    let ns_cookies: Vec<Retained<NSHTTPCookie>> = cookies
        .iter()
        .filter_map(stored_to_ns_cookie)
        .collect();
    if ns_cookies.is_empty() {
        let _ = events.try_send(NativeEvent::CookiesReady(session_id));
        return;
    }
    let store = unsafe { view.webview().configuration().websiteDataStore().httpCookieStore() };
    let remaining = Rc::new(Cell::new(ns_cookies.len()));
    for cookie in ns_cookies {
        let remaining = Rc::clone(&remaining);
        let events = events.clone();
        let done = block2::RcBlock::new(move || {
            let left = remaining.get().saturating_sub(1);
            remaining.set(left);
            if left == 0 {
                let _ = events.try_send(NativeEvent::CookiesReady(session_id));
            }
        });
        unsafe {
            store.setCookie_completionHandler(&cookie, Some(&done));
        }
    }
}

pub(super) fn collect_cookies(
    view: &wry::WebView,
    on_done: impl FnOnce(Vec<StoredCookie>) + 'static,
) {
    use wry::WebViewExtMacOS;

    let store = unsafe { view.webview().configuration().websiteDataStore().httpCookieStore() };
    let on_done = RefCell::new(Some(on_done));
    let handler = block2::RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
        let now = Utc::now().timestamp();
        let list = unsafe { cookies.as_ref() };
        let mut collected = Vec::new();
        for index in 0..list.count() {
            let cookie = list.objectAtIndex(index);
            if let Some(stored) = ns_cookie_to_stored(&cookie, now) {
                collected.push(stored);
            }
        }
        if let Some(callback) = on_done.borrow_mut().take() {
            callback(collected);
        }
    });
    unsafe {
        store.getAllCookies(&handler);
    }
}

pub(super) fn capture_cookies(
    view: &wry::WebView,
    vault: SessionVault,
    vault_epoch: u64,
    on_done: impl FnOnce() + 'static,
) {
    collect_cookies(view, move |collected| {
        if !collected.is_empty() {
            let _ = vault.merge_and_save_if_epoch(collected, vault_epoch);
        }
        on_done();
    });
}

fn stored_to_ns_cookie(cookie: &StoredCookie) -> Option<Retained<NSHTTPCookie>> {
    let domain = normalize_allowed_domain(&cookie.domain)?;
    if cookie.name.is_empty()
        || cookie.name.chars().any(|c| matches!(c, '\r' | '\n' | ';' | '='))
        || cookie.value.chars().any(|c| matches!(c, '\r' | '\n'))
        || cookie.path.chars().any(|c| matches!(c, '\r' | '\n' | ';'))
    {
        return None;
    }
    let path = if cookie.path.starts_with('/') {
        cookie.path.as_str()
    } else {
        "/"
    };
    let mut header = format!("{}={}; Domain={}; Path={}", cookie.name, cookie.value, domain, path);
    if cookie.http_only {
        header.push_str("; HttpOnly");
    }
    if cookie.secure {
        header.push_str("; Secure");
    }
    if let Some(ref same_site) = cookie.same_site {
        match same_site.as_str() {
            "strict" => header.push_str("; SameSite=Strict"),
            "lax" => header.push_str("; SameSite=Lax"),
            "none" => header.push_str("; SameSite=None"),
            _ => {}
        }
    }
    if !cookie.is_session {
        if let Some(expires_at) = cookie.expires_at {
            if let Some(dt) = chrono::DateTime::from_timestamp(expires_at, 0) {
                header.push_str(&format!("; Expires={}", dt.format("%a, %d %b %Y %H:%M:%S GMT")));
            }
        }
    }
    let url_str = format!("https://{domain}{path}");
    if let Some(ns_url) = NSURL::URLWithString(&NSString::from_str(&url_str)) {
        let keys = [ns_string!("Set-Cookie")];
        let val = NSString::from_str(&header);
        let vals = [&*val];
        let dict = NSDictionary::from_slices(&keys, &vals);
        let parsed = NSHTTPCookie::cookiesWithResponseHeaderFields_forURL(&dict, &ns_url);
        if parsed.count() > 0 {
            return Some(parsed.objectAtIndex(0));
        }
    }
    // 回退到字典构造路径（不携带 HttpOnly，因为 NSHTTPCookiePropertyKey 未公开对应常量）。
    unsafe {
        let mut keys: Vec<&NSHTTPCookiePropertyKey> = vec![
            NSHTTPCookieDomain,
            NSHTTPCookiePath,
            NSHTTPCookieName,
            NSHTTPCookieValue,
        ];
        let domain_s = NSString::from_str(domain);
        let path_s = NSString::from_str(path);
        let name_s = NSString::from_str(&cookie.name);
        let val_s = NSString::from_str(&cookie.value);
        let mut objs: Vec<Retained<AnyObject>> = vec![
            Retained::cast_unchecked(domain_s),
            Retained::cast_unchecked(path_s),
            Retained::cast_unchecked(name_s),
            Retained::cast_unchecked(val_s),
        ];
        if cookie.secure {
            keys.push(NSHTTPCookieSecure);
            objs.push(Retained::cast_unchecked(NSString::from_str("TRUE")));
        }
        if !cookie.is_session {
            if let Some(expires_at) = cookie.expires_at {
                keys.push(NSHTTPCookieExpires);
                let date = NSDate::dateWithTimeIntervalSince1970(expires_at as f64);
                objs.push(Retained::cast_unchecked(date));
            }
        }
        if let Some(ref same_site) = cookie.same_site {
            if same_site == "strict" {
                keys.push(NSHTTPCookieSameSitePolicy);
                objs.push(Retained::cast_unchecked(NSHTTPCookieSameSiteStrict.retain()));
            } else if same_site == "lax" {
                keys.push(NSHTTPCookieSameSitePolicy);
                objs.push(Retained::cast_unchecked(NSHTTPCookieSameSiteLax.retain()));
            }
        }
        let obj_refs: Vec<&AnyObject> = objs.iter().map(|item| &**item).collect();
        let props = NSDictionary::from_slices(&keys, &obj_refs);
        NSHTTPCookie::cookieWithProperties(&props)
    }
}

fn ns_cookie_to_stored(cookie: &NSHTTPCookie, now: i64) -> Option<StoredCookie> {
    let domain = normalize_allowed_domain(&cookie.domain().to_string())?;
    let name = cookie.name().to_string();
    if name.is_empty() {
        return None;
    }
    let value = cookie.value().to_string();
    let raw_path = cookie.path().to_string();
    let path = if raw_path.starts_with('/') {
        raw_path
    } else {
        "/".into()
    };
    let is_session = cookie.isSessionOnly();
    let expires_at = if is_session {
        None
    } else {
        cookie
            .expiresDate()
            .map(|date| date.timeIntervalSince1970() as i64)
    };
    let same_site = cookie
        .sameSitePolicy()
        .map(|policy| policy.to_string().to_ascii_lowercase());
    Some(StoredCookie {
        name,
        value,
        domain: domain.to_string(),
        path,
        http_only: cookie.isHTTPOnly(),
        secure: cookie.isSecure(),
        same_site,
        is_session,
        expires_at,
        captured_at: now,
    })
}

fn native_url(value: Option<Retained<NSURL>>) -> Option<Url> {
    Url::parse(&value?.absoluteString()?.to_string()).ok()
}
