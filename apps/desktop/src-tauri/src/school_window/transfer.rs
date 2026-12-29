use crate::{identity::is_lower_hex, workbook::MAX_WORKBOOK_BYTES};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::Instant;
use tauri::Url;
use uuid::Uuid;

pub const ACADEMIC_ORIGIN: &str = "https://jw.qlu.edu.cn";
pub const MAX_MESSAGE_BYTES: usize = 65 * 1024;
const MAX_CHUNK_BYTES: usize = 48 * 1024;
pub const MAX_DOM_BYTES: usize = 2 * 1024 * 1024;

pub fn school_origin(url: &Url) -> bool {
    url.origin().ascii_serialization() == ACADEMIC_ORIGIN
        && url.username().is_empty()
        && url.password().is_none()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope<'a> {
    pub task_token: Uuid,
    #[serde(flatten, borrow)]
    pub message: Message<'a>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Message<'a> {
    LoggedIn,
    Ready,
    DirectUnavailable,
    CaptureFailed,
    Begin {
        kind: PayloadKind,
        size: usize,
        sha256: &'a str,
    },
    Chunk {
        offset: usize,
        data: &'a str,
    },
    End,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PayloadKind {
    ScheduleDom,
    ScheduleFile,
    GradeFile,
    AcademicProgress,
}

pub struct Gate {
    pub token: Uuid,
    pub deadline: Instant,
    pending: Option<Transfer>,
}

struct Transfer {
    kind: PayloadKind,
    size: usize,
    sha256: String,
    bytes: Vec<u8>,
}

impl Gate {
    pub fn new(deadline: Instant) -> Self {
        Self {
            token: Uuid::new_v4(),
            deadline,
            pending: None,
        }
    }

    pub fn accept<'a>(&self, uri: &str, raw: &'a str) -> Option<(Url, Message<'a>)> {
        if raw.len() > MAX_MESSAGE_BYTES || Instant::now() >= self.deadline {
            return None;
        }
        let source = Url::parse(uri).ok()?;
        if !school_origin(&source) {
            return None;
        }
        let envelope: Envelope<'a> = serde_json::from_str(raw).ok()?;
        (self.token == envelope.task_token).then_some((source, envelope.message))
    }

    pub fn transferring(&self) -> bool {
        self.pending.is_some()
    }

    pub fn begin(
        &mut self,
        kind: PayloadKind,
        size: usize,
        sha256: &str,
    ) -> Result<(), &'static str> {
        let limit = if kind == PayloadKind::ScheduleDom {
            MAX_DOM_BYTES
        } else {
            MAX_WORKBOOK_BYTES
        };
        if self.pending.is_some() || size == 0 || size > limit || !is_lower_hex(sha256, 64) {
            return Err("教务返回的文件大小或摘要无效");
        }
        self.pending = Some(Transfer {
            kind,
            size,
            sha256: sha256.into(),
            bytes: Vec::new(),
        });
        Ok(())
    }

    pub fn chunk(&mut self, offset: usize, data: &str) -> Result<(), &'static str> {
        let transfer = self.pending.as_mut().ok_or("教务数据传输尚未开始")?;
        if offset != transfer.bytes.len() || data.len() > MAX_CHUNK_BYTES / 3 * 4 {
            return Err("教务数据分片位置或大小无效");
        }
        let bytes = STANDARD.decode(data).map_err(|_| "教务数据分片编码无效")?;
        if bytes.is_empty() || bytes.len() > transfer.size - offset {
            return Err("教务数据长度与声明不符");
        }
        transfer.bytes.extend(bytes);
        Ok(())
    }

    pub fn end(&mut self) -> Result<(PayloadKind, Vec<u8>), &'static str> {
        let transfer = self.pending.take().ok_or("教务数据传输尚未开始")?;
        if transfer.bytes.len() != transfer.size || digest(&transfer.bytes) != transfer.sha256 {
            return Err("教务数据长度或摘要校验失败");
        }
        // 阶段成功后立即使令牌失效。后续阶段由 Rust 发放新的令牌。
        self.deadline = Instant::now();
        Ok((transfer.kind, transfer.bytes))
    }
}

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn rejects_untrusted_source_forged_tokens_and_replay() {
        let mut gate = Gate::new(Instant::now() + Duration::from_secs(3));
        let raw = json!({"taskToken": gate.token, "type": "ready"}).to_string();
        for url in [
            "http://jw.qlu.edu.cn",
            "https://jw.qlu.edu.cn:8443",
            "https://sso.qlu.edu.cn",
            "https://jw.qlu.edu.cn.evil.test",
            "https://jw.qlu.edu.cn@evil.test",
        ] {
            assert!(gate.accept(url, &raw).is_none(), "{url}");
        }
        let wrong = json!({"taskToken": Uuid::new_v4(), "type": "ready"}).to_string();
        assert!(gate.accept(ACADEMIC_ORIGIN, &wrong).is_none());
        assert!(gate.accept(ACADEMIC_ORIGIN, &raw).is_some());
        gate.begin(PayloadKind::AcademicProgress, 2, &digest(b"{}"))
            .unwrap();
        gate.chunk(0, &STANDARD.encode(b"{}")).unwrap();
        assert_eq!(gate.end().unwrap(), (PayloadKind::AcademicProgress, b"{}".to_vec()));
        assert!(gate.accept(ACADEMIC_ORIGIN, &raw).is_none());
    }

    #[test]
    fn rejects_large_partial_reordered_or_corrupted_transfers() {
        let mut gate = Gate::new(Instant::now() + Duration::from_secs(3));
        assert!(gate
            .begin(PayloadKind::GradeFile, MAX_WORKBOOK_BYTES + 1, &digest(b""))
            .is_err());
        assert!(gate
            .begin(PayloadKind::ScheduleDom, MAX_DOM_BYTES + 1, &digest(b""))
            .is_err());
        for wrong in [b"no".as_slice(), b"bad"] {
            gate.begin(PayloadKind::GradeFile, 3, &digest(b"xls"))
                .unwrap();
            assert!(gate.chunk(1, &STANDARD.encode(wrong)).is_err());
            gate.chunk(0, &STANDARD.encode(wrong)).unwrap();
            assert!(gate.end().is_err());
        }
    }
}
