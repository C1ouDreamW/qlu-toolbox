use objc2::runtime::AnyObject;
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::WKWebView;

pub(super) fn evaluate(view: &WKWebView, script: &str, completion: impl Fn(bool) + 'static) {
    // The school window owns its navigation delegate. Wry's evaluator would queue
    // scripts waiting for a commit callback on the delegate we replaced.
    let handler = block2::RcBlock::new(move |_: *mut AnyObject, error: *mut NSError| {
        completion(error.is_null());
    });
    // The WKWebView is used on its owning main thread. WebKit retains the block until completion.
    unsafe {
        view.evaluateJavaScript_completionHandler(&NSString::from_str(script), Some(&handler));
    }
}
