use super::{valid_download_length, NativeEvent, DOWNLOAD_FAILED, DOWNLOAD_SIZE_ERROR, SESSION};
use crate::{
    session_vault::{normalize_allowed_domain, SessionVault, StoredCookie},
    workbook::MAX_WORKBOOK_BYTES,
};
use ::windows::core::{Interface, BOOL, HSTRING, PWSTR};
use chrono::Utc;
use std::sync::mpsc::SyncSender;
use uuid::Uuid;
use webview2_com::{
    take_pwstr, BytesReceivedChangedEventHandler, DownloadStartingEventHandler,
    GetCookiesCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Cookie, ICoreWebView2CookieList, ICoreWebView2_2, ICoreWebView2_4,
        COREWEBVIEW2_COOKIE_SAME_SITE_KIND, COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX,
        COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE, COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT,
        COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
        COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS, COREWEBVIEW2_PROCESS_FAILED_KIND,
        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    },
    ProcessFailedEventHandler, StateChangedEventHandler,
};
use wry::WebViewExtWindows;

pub(super) fn inject_cookies(
    view: &wry::WebView,
    cookies: &[StoredCookie],
) -> Result<(), ::windows::core::Error> {
    let browser = view.webview();
    let manager = unsafe { browser.cast::<ICoreWebView2_2>()?.CookieManager()? };
    for cookie in cookies {
        let Some(domain) = normalize_allowed_domain(&cookie.domain) else {
            continue;
        };
        let path = if cookie.path.starts_with('/') {
            cookie.path.as_str()
        } else {
            "/"
        };
        unsafe {
            let Ok(native) = manager.CreateCookie(
                &HSTRING::from(cookie.name.as_str()),
                &HSTRING::from(cookie.value.as_str()),
                &HSTRING::from(domain),
                &HSTRING::from(path),
            ) else {
                continue;
            };
            let _ = native.SetIsHttpOnly(cookie.http_only);
            let _ = native.SetIsSecure(cookie.secure);
            if let Some(ref same_site) = cookie.same_site {
                let kind = match same_site.as_str() {
                    "strict" => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT,
                    "none" => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE,
                    _ => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX,
                };
                let _ = native.SetSameSite(kind);
            }
            if !cookie.is_session {
                if let Some(expires_at) = cookie.expires_at {
                    let _ = native.SetExpires(expires_at as f64);
                }
            }
            // 单条 Cookie 异常（如 SameSite=None 非 Secure）不应阻断其余 Cookie 回注。
            let _ = manager.AddOrUpdateCookie(&native);
        }
    }
    Ok(())
}

pub(super) fn collect_cookies(
    view: &wry::WebView,
    on_done: impl FnOnce(Vec<StoredCookie>) + 'static,
) {
    let browser = view.webview();
    let on_done = std::cell::RefCell::new(Some(on_done));
    let Ok(manager) = (unsafe { browser.cast::<ICoreWebView2_2>().and_then(|v| v.CookieManager()) })
    else {
        if let Some(callback) = on_done.borrow_mut().take() {
            callback(Vec::new());
        }
        return;
    };
    let on_done_cb = std::rc::Rc::new(on_done);
    let on_done_err = std::rc::Rc::clone(&on_done_cb);
    let handler = GetCookiesCompletedHandler::create(Box::new(
        move |status: ::windows::core::Result<()>, list: Option<ICoreWebView2CookieList>| {
            let mut collected = Vec::new();
            if status.is_ok() {
                if let Some(list) = list {
                    let now = Utc::now().timestamp();
                    let mut count = 0u32;
                    if unsafe { list.Count(&mut count) }.is_ok() {
                        for index in 0..count {
                            if let Ok(cookie) = unsafe { list.GetValueAtIndex(index) } {
                                if let Some(item) = webview2_cookie_to_stored(&cookie, now) {
                                    collected.push(item);
                                }
                            }
                        }
                    }
                }
            }
            if let Some(callback) = on_done_cb.borrow_mut().take() {
                callback(collected);
            }
            Ok(())
        },
    ));
    // 传入空 URI 获取全部 Cookie（避免仅按 origin 查询漏掉 Path=/jwglxt 的 JSESSIONID），再由白名单域名严格过滤。
    if unsafe { manager.GetCookies(&HSTRING::from(""), &handler) }.is_err() {
        if let Some(callback) = on_done_err.borrow_mut().take() {
            callback(Vec::new());
        }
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

fn webview2_cookie_to_stored(cookie: &ICoreWebView2Cookie, now: i64) -> Option<StoredCookie> {
    unsafe {
        let mut domain_ptr = PWSTR::null();
        cookie.Domain(&mut domain_ptr).ok()?;
        let domain = normalize_allowed_domain(&take_pwstr(domain_ptr))?;

        let mut name_ptr = PWSTR::null();
        cookie.Name(&mut name_ptr).ok()?;
        let name = take_pwstr(name_ptr);
        if name.is_empty() {
            return None;
        }

        let mut value_ptr = PWSTR::null();
        cookie.Value(&mut value_ptr).ok()?;
        let value = take_pwstr(value_ptr);

        let mut path_ptr = PWSTR::null();
        cookie.Path(&mut path_ptr).ok()?;
        let raw_path = take_pwstr(path_ptr);
        let path = if raw_path.starts_with('/') {
            raw_path
        } else {
            "/".into()
        };

        let mut http_only = BOOL(0);
        let _ = cookie.IsHttpOnly(&mut http_only);
        let mut secure = BOOL(0);
        let _ = cookie.IsSecure(&mut secure);
        let mut is_session = BOOL(0);
        let _ = cookie.IsSession(&mut is_session);
        let mut expires = 0.0f64;
        let _ = cookie.Expires(&mut expires);
        let mut same_site = COREWEBVIEW2_COOKIE_SAME_SITE_KIND::default();
        let _ = cookie.SameSite(&mut same_site);

        let expires_at = if is_session.as_bool() || !expires.is_finite() || expires <= 0.0 {
            None
        } else {
            Some(expires as i64)
        };
        let same_site = match same_site {
            COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT => Some("strict".into()),
            COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX => Some("lax".into()),
            COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE => Some("none".into()),
            _ => None,
        };
        Some(StoredCookie {
            name,
            value,
            domain: domain.to_string(),
            path,
            http_only: http_only.as_bool(),
            secure: secure.as_bool(),
            same_site,
            is_session: is_session.as_bool(),
            expires_at,
            captured_at: now,
        })
    }
}

pub(super) fn install_hooks(
    view: &wry::WebView,
    session_id: Uuid,
    events: SyncSender<NativeEvent>,
) -> Result<(), ::windows::core::Error> {
    let browser = view.webview();
    let failures = events.clone();
    // 注册与回调均由 WebView2 的 UI 线程执行。
    unsafe {
        browser.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                args.ProcessFailedKind(&mut kind)?;
                if matches!(
                    kind,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                        | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                ) {
                    let _ = failures.try_send(NativeEvent::Closed);
                }
                Ok(())
            })),
            &mut 0,
        )?;
        browser.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut pending = false;
                let result = (|| {
                    // Suppress the default download UI for accepted and rejected downloads.
                    args.SetHandled(true)?;
                    let download = args.DownloadOperation()?;
                    let mut uri = PWSTR::null();
                    download.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    let target = SESSION.with(|slot| {
                        let mut slot = slot.try_borrow_mut().ok()?;
                        slot.as_mut()
                            .filter(|session| session.session_id == session_id)?
                            .begin_download(&uri)
                    });
                    let Some(target) = target else {
                        return args.SetCancel(true);
                    };
                    pending = true;
                    let mut length = -1;
                    download.TotalBytesToReceive(&mut length)?;
                    if !valid_download_length(length) {
                        let _ =
                            events.try_send(NativeEvent::NativeDownload(Err(DOWNLOAD_SIZE_ERROR)));
                        return args.SetCancel(true);
                    }
                    args.SetResultFilePath(&HSTRING::from(target.as_os_str()))?;
                    let limited = events.clone();
                    download.add_BytesReceivedChanged(
                        &BytesReceivedChangedEventHandler::create(Box::new(move |download, _| {
                            let Some(download) = download else {
                                return Ok(());
                            };
                            let mut bytes = 0;
                            let error = if download.BytesReceived(&mut bytes).is_err() {
                                Some(DOWNLOAD_FAILED)
                            } else if bytes > MAX_WORKBOOK_BYTES as i64 {
                                Some(DOWNLOAD_SIZE_ERROR)
                            } else {
                                None
                            };
                            if let Some(error) = error {
                                let _ = limited.try_send(NativeEvent::NativeDownload(Err(error)));
                                download.Cancel()?;
                            }
                            Ok(())
                        })),
                        &mut 0,
                    )?;
                    let completed = events.clone();
                    download.add_StateChanged(
                        &StateChangedEventHandler::create(Box::new(move |download, _| {
                            let Some(download) = download else {
                                return Ok(());
                            };
                            let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                            if let Err(error) = download.State(&mut state) {
                                let _ = completed
                                    .try_send(NativeEvent::NativeDownload(Err(DOWNLOAD_FAILED)));
                                let _ = download.Cancel();
                                return Err(error);
                            }
                            if state != COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
                                let result = if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                                    Ok(())
                                } else {
                                    Err(DOWNLOAD_FAILED)
                                };
                                let _ = completed.try_send(NativeEvent::NativeDownload(result));
                            }
                            Ok(())
                        })),
                        &mut 0,
                    )?;
                    Ok(())
                })();
                if result.is_err() {
                    let _ = args.SetHandled(true);
                    let _ = args.SetCancel(true);
                    if pending {
                        let _ = events.try_send(NativeEvent::NativeDownload(Err(DOWNLOAD_FAILED)));
                    }
                }
                result
            })),
            &mut 0,
        )?;
    }
    Ok(())
}
