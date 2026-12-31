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
    (fields.len() == 2 && result["expiresIn"] == 120 && is_lower_hex(ticket, 64)).then_some(ticket)
}

fn request_failure(response: &Response, upload: bool, diagnostics: &Diagnostics) -> Value {
    match response.status().as_u16() {
        413 => failure("tooLarge"),
        429 => {
            let seconds = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|header| header.to_str().ok())
                .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|text| text.parse::<u32>().ok())
                .filter(|seconds| *seconds != 0)
                .unwrap_or(60);
            let _ = diagnostics.set_cooldown(seconds);
            json!({ "ok": false, "code": "rateLimited", "retryAfter": seconds })
        }
        409 => failure("conflict"),
        404 | 405 | 501 => failure("unavailable"),
        408 | 500..=599 if upload => failure("unknownReceipt"),
        300..=399 | 503 => failure("unavailable"),
        _ => failure("invalid"),
    }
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
        return request_failure(&response, false, diagnostics);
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
        return request_failure(&response, true, diagnostics);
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
