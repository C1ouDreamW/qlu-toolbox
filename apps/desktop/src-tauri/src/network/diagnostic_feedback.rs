use super::{body_limited, channel_name, native_platform, API_ORIGIN};
use crate::{
    diagnostics::{uuid_v4, Diagnostics, SNAPSHOT_BYTES},
    identity::{is_lower_hex, BuildInfo},
};
use reqwest::{header, redirect, Client, Response, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Duration;

const PREPARE_PATH: &str = "/api/v1/feedback/diagnostics/prepare";
const UPLOAD_PATH: &str = "/api/v1/feedback/with-diagnostics";
const REQUEST_BYTES: usize = 512 * 1024;
const RESPONSE_BYTES: usize = 1024;
const TICKET_SECONDS: u32 = 120;

fn failure(code: &str) -> Value {
    json!({ "ok": false, "code": code })
}

fn feedback_fields(info: &BuildInfo, params: &Value) -> Option<Value> {
    let kind = params["type"].as_str()?;
    let content = params["content"].as_str()?.trim();
    let contact = params["contact"].as_str()?.trim();
    if !matches!(kind, "bug" | "suggestion")
        || !(2..=2000).contains(&content.chars().count())
        || contact.chars().count() > 120
        || !(1..=40).contains(&info.version.chars().count())
    {
        return None;
    }
    let arch = if info.platform == "macos" {
        "arm64"
    } else {
        "x64"
    };
    let system_version: String = format!(
        "{} {} · {arch}",
        native_platform(info),
        os_info::get().version()
    )
    .chars()
    .take(120)
    .collect();
    Some(json!({
        "type": kind, "content": content, "contact": contact, "platform": info.platform,
        "appVersion": info.version, "channel": channel_name(info.channel), "systemVersion": system_version,
    }))
}

fn freeze_request(fields: &Value, snapshot: &str) -> Option<String> {
    if snapshot.len() > SNAPSHOT_BYTES {
        return None;
    }
    // 保留已验证的原生快照字节，不重排、不将表单写入诊断文件。
    let body = format!(r#"{{"feedback":{fields},"diagnostics":{snapshot}}}"#);
    (body.len() <= REQUEST_BYTES).then_some(body)
}

fn receipt(result: &Value) -> Option<Value> {
    let fields = result.as_object()?;
    let id = fields.get("id")?.as_str()?;
    (fields.len() == 2
        && result["diagnosticsAccepted"] == true
        && !id.trim().is_empty()
        && id.len() <= 128)
        .then(|| json!({ "ok": true, "id": id }))
}

fn ticket(result: &Value) -> Option<&str> {
    let fields = result.as_object()?;
    let ticket = fields.get("ticket")?.as_str()?;
    (fields.len() == 2 && result["expiresIn"] == TICKET_SECONDS && is_lower_hex(ticket, 64))
        .then_some(ticket)
}

fn request_failure(
    status: StatusCode,
    after: Option<&str>,
    upload: bool,
    diagnostics: &Diagnostics,
) -> Value {
    let delay = after
        .filter(|text| (1..=10).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse::<u32>().ok())
        .filter(|seconds| *seconds != 0);
    match status.as_u16() {
        413 => failure("tooLarge"),
        429 => {
            // 入口可能在认领前拦截上传，旧票据在服务端仍然有效。
            let seconds = delay
                .unwrap_or(60)
                .max(if upload { TICKET_SECONDS } else { 0 });
            let _ = diagnostics.set_cooldown(seconds);
            json!({ "ok": false, "code": "rateLimited", "retryAfter": seconds })
        }
        409 if !upload => match delay {
            Some(seconds) => json!({ "ok": false, "code": "conflict", "retryAfter": seconds }),
            None => failure("conflict"),
        },
        409 => failure("conflict"),
        404 | 405 | 501 => failure("unavailable"),
        408 | 500..=599 if upload => failure("unknownReceipt"),
        300..=399 | 503 => failure("unavailable"),
        _ => failure("invalid"),
    }
}

fn retry_after(response: &Response) -> Option<&str> {
    response.headers().get(header::RETRY_AFTER)?.to_str().ok()
}

pub async fn submit_feedback_with_diagnostics(
    info: &BuildInfo,
    diagnostics: &Diagnostics,
    params: &Value,
) -> Value {
    let Some(_flight) = diagnostics.start_submission() else {
        return failure("conflict");
    };
    let (Some(snapshot_id), Some(request_id)) =
        (params["snapshotId"].as_str(), params["requestId"].as_str())
    else {
        return failure("invalid");
    };
    if !uuid_v4(snapshot_id) || !uuid_v4(request_id) {
        return failure("invalid");
    }
    let body = diagnostics.freeze_body(snapshot_id, request_id, |contents| {
        let fields = feedback_fields(info, params).ok_or("invalid")?;
        let valid = serde_json::from_str::<Value>(contents).is_ok_and(|value| {
            value["events"]
                .as_array()
                .is_some_and(|events| !events.is_empty())
        });
        if !valid {
            return Err("invalid");
        }
        freeze_request(&fields, contents).ok_or("tooLarge")
    });
    let body = match body {
        Ok(body) => body,
        Err(code) => return failure(code),
    };
    let Ok(cooldown) = diagnostics.cooldown() else {
        return failure("localStorage");
    };
    let wait = cooldown - chrono::Utc::now().timestamp_millis();
    if wait > 0 {
        return json!({ "ok": false, "code": "rateLimited", "retryAfter": (wait + 999) / 1000 });
    }
    let Ok(quota_key) = diagnostics.quota_key(request_id) else {
        return failure("localStorage");
    };
    let Ok(client) = Client::builder()
        .user_agent("LumaTile-Feedback")
        .https_only(true)
        .redirect(redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
    else {
        return failure("network");
    };
    let prepare = json!({
        "quotaKey": quota_key, "requestId": request_id, "bodyBytes": body.len(),
        "bodySha256": Sha256::digest(body.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
    });
    let Ok(response) = client
        .post(format!("{API_ORIGIN}{PREPARE_PATH}"))
        .timeout(Duration::from_secs(10))
        .json(&prepare)
        .send()
        .await
    else {
        return failure("network");
    };
    if response.status() != StatusCode::OK {
        return request_failure(
            response.status(),
            retry_after(&response),
            false,
            diagnostics,
        );
    }
    let Ok(result) = body_limited(response, RESPONSE_BYTES).await else {
        return failure("unknownReceipt");
    };
    if let Some(receipt) = receipt(&result) {
        return receipt;
    }
    let Some(ticket) = ticket(&result) else {
        return failure("unavailable");
    };
    if diagnostics.frozen(snapshot_id).is_none() {
        return failure("expiredSnapshot");
    }
    let Ok(response) = client
        .post(format!("{API_ORIGIN}{UPLOAD_PATH}"))
        .timeout(Duration::from_secs(30))
        .header(header::CONTENT_TYPE, "application/json")
        .header("X-Diagnostics-Ticket", ticket)
        .body(body)
        .send()
        .await
    else {
        return failure("unknownReceipt");
    };
    if response.status() != StatusCode::CREATED {
        return request_failure(response.status(), retry_after(&response), true, diagnostics);
    }
    body_limited(response, RESPONSE_BYTES)
        .await
        .ok()
        .as_ref()
        .and_then(receipt)
        .unwrap_or_else(|| failure("unknownReceipt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_wait_is_request_scoped_but_upload_throttling_covers_the_ticket() {
        let root = tempfile::tempdir().unwrap();
        let log = Diagnostics::open(root.path(), root.path());
        let conflict = |after| request_failure(StatusCode::CONFLICT, after, false, &log);
        assert_eq!(conflict(Some("37"))["retryAfter"], 37);
        assert_eq!(
            request_failure(StatusCode::CONFLICT, Some("37"), true, &log),
            failure("conflict")
        );
        for value in [None, Some("0"), Some("1.5"), Some("invalid")] {
            assert_eq!(conflict(value), failure("conflict"));
        }
        assert_eq!(log.cooldown().unwrap(), 0);
        let limited =
            |after, upload| request_failure(StatusCode::TOO_MANY_REQUESTS, after, upload, &log);
        assert_eq!(limited(Some("60"), false)["retryAfter"], 60);
        let before = chrono::Utc::now().timestamp_millis();
        assert_eq!(limited(Some("60"), true)["retryAfter"], 120);
        assert!(log.cooldown().unwrap() >= before + 120_000);
        assert_eq!(limited(Some("250"), true)["retryAfter"], 250);
    }

    #[test]
    fn preserves_snapshot_bytes_and_counts_utf8() {
        let snapshot = r#"{"schemaVersion":1,"rangeHours":1,"truncated":false,"events":[]}"#;
        let body = freeze_request(&json!({"content": "合成反馈"}), snapshot).unwrap();
        assert!(body.ends_with(&format!(r#","diagnostics":{snapshot}}}"#)));
        assert_eq!(body.len() - body.chars().count(), 8);
        assert!(freeze_request(&json!({}), &"x".repeat(SNAPSHOT_BYTES + 1)).is_none());
        assert!(freeze_request(
            &json!({"content": "课".repeat(6000)}),
            &"x".repeat(SNAPSHOT_BYTES)
        )
        .is_none());
    }

    #[test]
    fn requires_an_explicit_receipt_and_valid_ticket() {
        assert!(receipt(&json!({"id": "foo"})).is_none());
        assert!(receipt(&json!({"id": "foo", "diagnosticsAccepted": true})).is_some());
        assert!(ticket(&json!({"ticket": "a".repeat(64), "expiresIn": 120})).is_some());
        assert!(ticket(&json!({"ticket": "a".repeat(64), "expiresIn": 121})).is_none());
    }
}
