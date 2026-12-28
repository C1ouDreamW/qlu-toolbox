use super::{navigation_allowed, school_origin, transfer::MAX_MESSAGE_BYTES, NativeEvent, SESSION};
use crate::workbook::MAX_WORKBOOK_BYTES;
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, ProtocolObject},
    DeclaredClass, MainThreadMarker, MainThreadOnly,
};
use objc2_foundation::{ns_string, NSObjectProtocol, NSString, NSUUID};
use objc2_foundation::{NSData, NSError, NSURLResponse, NSURL};
use objc2_web_kit::{
    WKDownload, WKDownloadDelegate, WKDownloadRedirectPolicy, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKWebView,
};
use objc2_web_kit::{
    WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKWebViewConfiguration,
    WKWebsiteDataStore,
};
use std::cell::Cell;
use std::sync::mpsc::SyncSender;
use tauri::Url;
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
    download: Cell<*const WKDownload>,
    generation: Cell<u64>,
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
            let Some(url) = native_url(response.URL()).filter(|url| self.allowed_download(url))
            else {
                decide.call((std::ptr::null_mut(),));
                return;
            };
            let length = response.expectedContentLength();
            if self.ivars().download.get().is_null()
                && (1..=MAX_WORKBOOK_BYTES as i64).contains(&length)
            {
                let destination = SESSION.with(|slot| {
                    let mut slot = slot.try_borrow_mut().ok()?;
                    let session = slot
                        .as_mut()
                        .filter(|session| session.session_id == self.ivars().session)?;
                    let mut path = std::path::PathBuf::new();
                    session
                        .begin_download(url.as_str(), &mut path)
                        .then_some(path)
                });
                if let Some(destination) = destination {
                    self.ivars().download.set(download);
                    let path =
                        NSURL::fileURLWithPath(&NSString::from_str(&destination.to_string_lossy()));
                    decide.call((Retained::as_ptr(&path).cast_mut(),));
                    return;
                }
            }
            decide.call((std::ptr::null_mut(),));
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
            self.finish_download(download, true);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn download_failed(&self, download: &WKDownload, _: &NSError, _: Option<&NSData>) {
            self.finish_download(download, false);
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

    fn finish_download(&self, download: &WKDownload, ok: bool) {
        if std::ptr::eq(self.ivars().download.get(), download) {
            self.ivars().download.set(std::ptr::null());
            let _ = self
                .ivars()
                .events
                .try_send(NativeEvent::NativeDownload(ok));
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
            download: Cell::new(std::ptr::null()),
            generation: Cell::new(0),
        });
    unsafe {
        let handler: Retained<NavigationHandler> = msg_send![super(handler), init];
        view.webview()
            .setNavigationDelegate(Some(ProtocolObject::from_ref(&*handler)));
        Ok(handler)
    }
}

fn native_url(value: Option<Retained<NSURL>>) -> Option<Url> {
    Url::parse(&value?.absoluteString()?.to_string()).ok()
}
