use super::{valid_download_length, NativeEvent, DOWNLOAD_FAILED, DOWNLOAD_SIZE_ERROR, SESSION};
use crate::workbook::MAX_WORKBOOK_BYTES;
use ::windows::core::{Interface, HSTRING, PWSTR};
use std::sync::mpsc::SyncSender;
use uuid::Uuid;
use webview2_com::{
    take_pwstr, BytesReceivedChangedEventHandler, DownloadStartingEventHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_4, COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
        COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS, COREWEBVIEW2_PROCESS_FAILED_KIND,
        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    },
    ProcessFailedEventHandler, StateChangedEventHandler,
};
use wry::WebViewExtWindows;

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
