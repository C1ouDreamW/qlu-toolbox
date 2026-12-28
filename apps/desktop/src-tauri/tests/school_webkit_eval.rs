#[cfg(target_os = "macos")]
#[path = "../src/school_window/webkit_eval.rs"]
mod webkit_eval;

#[cfg(target_os = "macos")]
fn main() {
    use objc2::{
        define_class, msg_send,
        rc::Retained,
        runtime::{NSObject, ProtocolObject},
        MainThreadMarker, MainThreadOnly,
    };
    use objc2_foundation::{NSDate, NSObjectProtocol, NSRect, NSRunLoop, NSString};
    use objc2_web_kit::{
        WKNavigation, WKNavigationDelegate, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
    };
    use std::{cell::Cell, rc::Rc};

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Rc<Cell<Option<bool>>>]
        struct FixtureNavigation;

        unsafe impl NSObjectProtocol for FixtureNavigation {}

        unsafe impl WKNavigationDelegate for FixtureNavigation {
            #[unsafe(method(webView:didFinishNavigation:))]
            fn loaded(&self, view: &WKWebView, _: Option<&WKNavigation>) {
                let outcome = objc2::DeclaredClass::ivars(self).clone();
                webkit_eval::evaluate(
                    view,
                    "if (!document.querySelector('#synthetic-login-complete')) throw Error('fixture');",
                    move |success| outcome.set(Some(success)),
                );
            }
        }
    );

    let main = MainThreadMarker::new().expect("WebKit tests require the main thread");
    let result = Rc::new(Cell::new(None));
    let view = unsafe {
        let configuration = WKWebViewConfiguration::new(main);
        configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(main));
        WKWebView::initWithFrame_configuration(main.alloc(), NSRect::default(), &configuration)
    };
    let delegate = main.alloc::<FixtureNavigation>().set_ivars(result.clone());
    let delegate: Retained<FixtureNavigation> = unsafe { msg_send![super(delegate), init] };
    unsafe {
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        view.loadHTMLString_baseURL(
            &NSString::from_str("<p id='synthetic-login-complete'>OK</p>"),
            None,
        );
    }
    let run_loop = NSRunLoop::currentRunLoop();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while result.get().is_none() && std::time::Instant::now() < deadline {
        run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05));
    }
    assert_eq!(
        result.get(),
        Some(true),
        "WKWebView did not execute the custom delegate's script"
    );
    println!("WKWebView executed the script after navigation with a custom delegate");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
