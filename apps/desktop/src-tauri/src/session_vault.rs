use crate::{crypto::CryptoBox, identity::AppPaths, storage};
use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};
use tauri::Url;

pub const ACADEMIC_DOMAIN: &str = "jw.qlu.edu.cn";
pub const SSO_DOMAIN: &str = "sso.qlu.edu.cn";
const VAULT_FILE: &str = "school-session.vault";
const VAULT_PURPOSE: &str = "school-session-vault";
const VAULT_SCHEMA_VERSION: u32 = 1;

pub fn normalize_allowed_domain(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let bare = trimmed.strip_prefix('.').unwrap_or(&trimmed);
    if bare == ACADEMIC_DOMAIN {
        Some(ACADEMIC_DOMAIN)
    } else if bare == SSO_DOMAIN {
        Some(SSO_DOMAIN)
    } else {
        None
    }
}

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoredCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub http_only: bool,
    pub secure: bool,
    #[serde(default)]
    pub same_site: Option<String>,
    pub is_session: bool,
    #[serde(default)]
    pub expires_at: Option<i64>,
    pub captured_at: i64,
}

impl fmt::Debug for StoredCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredCookie")
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .field("domain", &self.domain)
            .field("path", &self.path)
            .field("http_only", &self.http_only)
            .field("secure", &self.secure)
            .field("same_site", &self.same_site)
            .field("is_session", &self.is_session)
            .field("expires_at", &self.expires_at)
            .field("captured_at", &self.captured_at)
            .finish()
    }
}

impl StoredCookie {
    pub fn key(&self) -> (String, String, String) {
        (
            self.domain.to_ascii_lowercase(),
            self.path.clone(),
            self.name.clone(),
        )
    }

    pub fn is_expired(&self, now: i64) -> bool {
        !self.is_session && self.expires_at.is_some_and(|exp| exp <= now)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CookieJar {
    schema_version: u32,
    cookies: Vec<StoredCookie>,
}

impl fmt::Debug for CookieJar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CookieJar")
            .field("schema_version", &self.schema_version)
            .field("cookies", &self.cookies)
            .finish()
    }
}

impl CookieJar {
    pub fn new() -> Self {
        Self {
            schema_version: VAULT_SCHEMA_VERSION,
            cookies: Vec::new(),
        }
    }

    pub fn cookies(&self) -> &[StoredCookie] {
        &self.cookies
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    pub fn has_usable_cookies(&self, now: i64) -> bool {
        self.cookies
            .iter()
            .any(|cookie| normalize_allowed_domain(&cookie.domain).is_some() && !cookie.is_expired(now))
    }

    pub fn upsert(&mut self, mut cookie: StoredCookie) -> bool {
        let Some(domain) = normalize_allowed_domain(&cookie.domain) else {
            return false;
        };
        if cookie.name.is_empty() {
            return false;
        }
        cookie.domain = domain.to_string();
        if cookie.path.is_empty() || !cookie.path.starts_with('/') {
            cookie.path = "/".into();
        }
        let target_key = cookie.key();
        if let Some(existing) = self.cookies.iter_mut().find(|item| item.key() == target_key) {
            *existing = cookie;
        } else {
            self.cookies.push(cookie);
        }
        self.schema_version = VAULT_SCHEMA_VERSION;
        true
    }

    pub fn remove(&mut self, domain: &str, path: &str, name: &str) {
        let key = (domain.to_ascii_lowercase(), path.to_string(), name.to_string());
        self.cookies.retain(|item| item.key() != key);
    }

    pub fn merge(&mut self, incoming: impl IntoIterator<Item = StoredCookie>, now: i64) {
        self.prune_expired(now);
        let mut map: BTreeMap<(String, String, String), StoredCookie> = BTreeMap::new();
        for existing in self.cookies.drain(..) {
            if normalize_allowed_domain(&existing.domain).is_some() && !existing.is_expired(now) {
                map.insert(existing.key(), existing);
            }
        }
        for mut cookie in incoming {
            let Some(domain) = normalize_allowed_domain(&cookie.domain) else {
                continue;
            };
            if cookie.name.is_empty() {
                continue;
            }
            cookie.domain = domain.to_string();
            if cookie.path.is_empty() || !cookie.path.starts_with('/') {
                cookie.path = "/".into();
            }
            let key = cookie.key();
            if cookie.is_expired(now) {
                map.remove(&key);
            } else {
                map.insert(key, cookie);
            }
        }
        self.cookies = map.into_values().collect();
        self.schema_version = VAULT_SCHEMA_VERSION;
    }

    pub fn prune_expired(&mut self, now: i64) {
        self.cookies
            .retain(|cookie| normalize_allowed_domain(&cookie.domain).is_some() && !cookie.is_expired(now));
    }

    /// 构造请求 URL 对应的 Cookie 请求头值；按 path 长度降序排列以确保 `/jwglxt` 的 JSESSIONID 位于 `/` 之前。
    pub fn cookie_header_for_url(
        &self,
        url: &Url,
        now: i64,
        allow_insecure_test: bool,
    ) -> Option<String> {
        let host = url.host_str()?.to_ascii_lowercase();
        let effective_domain = if allow_insecure_test && host == "127.0.0.1" {
            return self.cookie_header_for_domain_path(url.path(), true, now, None);
        } else {
            normalize_allowed_domain(&host)?
        };
        let is_https = url.scheme() == "https";
        self.cookie_header_for_domain_path(url.path(), is_https, now, Some(effective_domain))
    }

    pub fn cookie_header_for_domain_path(
        &self,
        request_path: &str,
        is_https: bool,
        now: i64,
        domain_filter: Option<&str>,
    ) -> Option<String> {
        let mut matched: Vec<&StoredCookie> = self
            .cookies
            .iter()
            .filter(|cookie| {
                if cookie.is_expired(now) {
                    return false;
                }
                if cookie.secure && !is_https {
                    return false;
                }
                if let Some(target_domain) = domain_filter {
                    if cookie.domain != target_domain {
                        return false;
                    }
                }
                path_matches(request_path, &cookie.path)
            })
            .collect();
        if matched.is_empty() {
            return None;
        }
        matched.sort_by(|a, b| {
            b.path
                .len()
                .cmp(&a.path.len())
                .then_with(|| a.name.cmp(&b.name))
        });
        let joined = matched
            .into_iter()
            .map(|cookie| format!("{}={}", cookie.name, cookie.value))
            .collect::<Vec<_>>()
            .join("; ");
        Some(joined)
    }

    /// 解析响应中的多条 `Set-Cookie` 头并更新内存 Cookie 仓库。
    /// 仅接受精确白名单域（`jw.qlu.edu.cn` / `sso.qlu.edu.cn`），测试环境下允许传入映射域。
    pub fn apply_set_cookie_headers<'a>(
        &mut self,
        request_url: &Url,
        headers: impl IntoIterator<Item = &'a str>,
        now: i64,
        domain_override_for_test: Option<&str>,
    ) {
        let Some(request_domain) = domain_override_for_test
            .and_then(normalize_allowed_domain)
            .or_else(|| request_url.host_str().and_then(normalize_allowed_domain))
        else {
            return;
        };
        for raw in headers {
            if let Some(parsed) = parse_set_cookie(raw, request_domain, request_url.path(), now, domain_override_for_test.is_some()) {
                match parsed {
                    SetCookieAction::Set(cookie) => {
                        self.upsert(cookie);
                    }
                    SetCookieAction::Delete { domain, path, name } => {
                        self.remove(&domain, &path, &name);
                    }
                }
            }
        }
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn clear_domain(&mut self, domain: &str) {
        if let Some(allowed) = normalize_allowed_domain(domain) {
            self.cookies.retain(|cookie| cookie.domain != allowed);
        }
    }
}

enum SetCookieAction {
    Set(StoredCookie),
    Delete {
        domain: String,
        path: String,
        name: String,
    },
}

fn parse_set_cookie(
    raw: &str,
    request_domain: &'static str,
    request_path: &str,
    now: i64,
    allow_test_domain_override: bool,
) -> Option<SetCookieAction> {
    let mut parts = raw.split(';');
    let first = parts.next()?.trim();
    let (name, value) = first.split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let value = value.trim();

    let mut domain = request_domain;
    let mut path = default_cookie_path(request_path);
    let mut http_only = false;
    let mut secure = false;
    let mut same_site = None;
    let mut expires_at = None;
    let mut max_age: Option<i64> = None;

    for attr in parts {
        let attr = attr.trim();
        if attr.is_empty() {
            continue;
        }
        let (k, v) = attr
            .split_once('=')
            .map(|(k, v)| (k.trim(), Some(v.trim())))
            .unwrap_or((attr, None));
        match k.to_ascii_lowercase().as_str() {
            "domain" => {
                if let Some(raw_domain) = v.filter(|s| !s.is_empty()) {
                    let Some(allowed) = normalize_allowed_domain(raw_domain) else {
                        return None;
                    };
                    if !allow_test_domain_override && allowed != request_domain {
                        return None;
                    }
                    domain = allowed;
                }
            }
            "path" => {
                if let Some(raw_path) = v.filter(|s| s.starts_with('/')) {
                    path = raw_path.to_string();
                }
            }
            "httponly" => http_only = true,
            "secure" => secure = true,
            "samesite" => {
                if let Some(raw_ss) = v.filter(|s| !s.is_empty()) {
                    same_site = Some(raw_ss.to_ascii_lowercase());
                }
            }
            "max-age" => {
                if let Some(raw_age) = v.and_then(|s| s.parse::<i64>().ok()) {
                    max_age = Some(raw_age);
                }
            }
            "expires" => {
                if let Some(ts) = v.and_then(parse_cookie_expires) {
                    expires_at = Some(ts);
                }
            }
            _ => {}
        }
    }

    // RFC 6265：Max-Age 优先级高于 Expires。
    let (is_session, final_expires) = if let Some(age) = max_age {
        if age <= 0 {
            return Some(SetCookieAction::Delete {
                domain: domain.to_string(),
                path,
                name: name.to_string(),
            });
        }
        (false, Some(now.saturating_add(age)))
    } else if let Some(exp) = expires_at {
        if exp <= now {
            return Some(SetCookieAction::Delete {
                domain: domain.to_string(),
                path,
                name: name.to_string(),
            });
        }
        (false, Some(exp))
    } else {
        (true, None)
    };

    Some(SetCookieAction::Set(StoredCookie {
        name: name.to_string(),
        value: value.to_string(),
        domain: domain.to_string(),
        path,
        http_only,
        secure,
        same_site,
        is_session,
        expires_at: final_expires,
        captured_at: now,
    }))
}

fn parse_cookie_expires(raw: &str) -> Option<i64> {
    if let Ok(dt) = DateTime::parse_from_rfc2822(raw) {
        return Some(dt.timestamp());
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.timestamp());
    }
    // Tomcat / 正方教务常见格式：Wed, 30-Dec-2026 04:00:00 GMT 或 30-Dec-2026 04:00:00 GMT
    let stripped = raw.split_once(',').map(|(_, rest)| rest.trim()).unwrap_or(raw.trim());
    for fmt in ["%d-%b-%Y %H:%M:%S GMT", "%d %b %Y %H:%M:%S GMT", "%d-%b-%y %H:%M:%S GMT"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(stripped, fmt) {
            return Some(Utc.from_utc_datetime(&naive).timestamp());
        }
    }
    None
}

fn default_cookie_path(request_path: &str) -> String {
    if request_path.is_empty() || !request_path.starts_with('/') {
        return "/".into();
    }
    if request_path == "/" {
        return "/".into();
    }
    match request_path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(idx) => request_path[..idx].to_string(),
    }
}

fn path_matches(request_path: &str, cookie_path: &str) -> bool {
    if cookie_path == "/" {
        return true;
    }
    if request_path == cookie_path {
        return true;
    }
    if let Some(rest) = request_path.strip_prefix(cookie_path) {
        return cookie_path.ends_with('/') || rest.starts_with('/');
    }
    false
}

struct VaultGate {
    enabled: AtomicBool,
    epoch: AtomicU64,
}

impl Default for VaultGate {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            epoch: AtomicU64::new(0),
        }
    }
}

#[derive(Clone)]
pub struct SessionVault {
    pub path: PathBuf,
    crypto: CryptoBox,
    gate: Arc<VaultGate>,
}

impl SessionVault {
    pub fn new(paths: &AppPaths, crypto: CryptoBox) -> Self {
        Self {
            path: paths.data_dir.join(VAULT_FILE),
            crypto,
            gate: Arc::new(VaultGate::default()),
        }
    }

    #[cfg(test)]
    pub fn from_path(path: PathBuf, crypto: CryptoBox) -> Self {
        Self {
            path,
            crypto,
            gate: Arc::new(VaultGate::default()),
        }
    }

    pub fn current_epoch(&self) -> u64 {
        self.gate.epoch.load(Ordering::Acquire)
    }

    pub fn can_persist(&self, expected_epoch: u64) -> bool {
        self.gate.enabled.load(Ordering::Acquire)
            && self.gate.epoch.load(Ordering::Acquire) == expected_epoch
    }

    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        self.gate.epoch.fetch_add(1, Ordering::AcqRel);
        self.gate.enabled.store(enabled, Ordering::Release);
        if !enabled {
            self.clear()?;
        }
        Ok(())
    }

    pub fn load(&self) -> io::Result<CookieJar> {
        let now = Utc::now().timestamp();
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(CookieJar::new()),
            Err(error) => return Err(error),
        };
        if !CryptoBox::is_encrypted(&bytes) {
            storage::backup_broken(&self.path)?;
            return Ok(CookieJar::new());
        }
        let Ok(plaintext) = self.crypto.decrypt(VAULT_PURPOSE, &bytes) else {
            storage::backup_broken(&self.path)?;
            return Ok(CookieJar::new());
        };
        let Ok(mut jar) = serde_json::from_slice::<CookieJar>(&plaintext) else {
            storage::backup_broken(&self.path)?;
            return Ok(CookieJar::new());
        };
        if jar.schema_version != VAULT_SCHEMA_VERSION {
            storage::backup_broken(&self.path)?;
            return Ok(CookieJar::new());
        }
        jar.prune_expired(now);
        Ok(jar)
    }

    pub fn save_if_epoch(&self, jar: &CookieJar, expected_epoch: u64) -> io::Result<bool> {
        if !self.can_persist(expected_epoch) {
            return Ok(false);
        }
        let now = Utc::now().timestamp();
        let mut clean = jar.clone();
        clean.prune_expired(now);
        clean.schema_version = VAULT_SCHEMA_VERSION;
        if !self.can_persist(expected_epoch) {
            return Ok(false);
        }
        storage::atomic_encrypted_json(&self.crypto, &self.path, VAULT_PURPOSE, &clean)?;
        // 写入期间若恰逢用户关闭保留登录态，立即清除刚落盘的文件。
        if !self.can_persist(expected_epoch) {
            let _ = self.clear();
            return Ok(false);
        }
        Ok(true)
    }

    #[cfg(test)]
    pub fn merge_and_save(&self, incoming: impl IntoIterator<Item = StoredCookie>) -> io::Result<()> {
        let epoch = self.current_epoch();
        self.merge_and_save_if_epoch(incoming, epoch)?;
        Ok(())
    }

    pub fn merge_and_save_if_epoch(
        &self,
        incoming: impl IntoIterator<Item = StoredCookie>,
        expected_epoch: u64,
    ) -> io::Result<bool> {
        if !self.can_persist(expected_epoch) {
            return Ok(false);
        }
        let now = Utc::now().timestamp();
        let mut jar = self.load()?;
        jar.merge(incoming, now);
        self.save_if_epoch(&jar, expected_epoch)
    }

    pub fn has_usable_cookies(&self) -> bool {
        let now = Utc::now().timestamp();
        self.load().is_ok_and(|jar| jar.has_usable_cookies(now))
    }

    pub fn clear(&self) -> io::Result<()> {
        clear_vault_file(&self.path)
    }
}

pub fn clear_vault_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_cookie(domain: &str, path: &str, name: &str, value: &str, is_session: bool, expires_at: Option<i64>) -> StoredCookie {
        StoredCookie {
            name: name.into(),
            value: value.into(),
            domain: domain.into(),
            path: path.into(),
            http_only: true,
            secure: true,
            same_site: Some("lax".into()),
            is_session,
            expires_at,
            captured_at: 1_700_000_000,
        }
    }

    #[test]
    fn preserves_dual_jsessionid_and_route_with_longest_path_first() {
        let now = 1_700_000_000;
        let mut jar = CookieJar::new();
        assert!(jar.upsert(sample_cookie("jw.qlu.edu.cn", "/", "JSESSIONID", "root-sid", true, None)));
        assert!(jar.upsert(sample_cookie("jw.qlu.edu.cn", "/jwglxt", "JSESSIONID", "app-sid", true, None)));
        assert!(jar.upsert(sample_cookie("jw.qlu.edu.cn", "/", "route", "node-1", true, None)));
        assert!(jar.upsert(sample_cookie(".sso.qlu.edu.cn", "/", "CASTGC", "tgt-val", true, None)));

        assert_eq!(jar.cookies().len(), 4);
        let jw_url = Url::parse("https://jw.qlu.edu.cn/jwglxt/kbcx/xskbcx_cxXsgrkb.html").unwrap();
        let header = jar.cookie_header_for_url(&jw_url, now, false).unwrap();
        assert_eq!(header, "JSESSIONID=app-sid; JSESSIONID=root-sid; route=node-1");
        assert!(!header.contains("tgt-val"));

        let sso_url = Url::parse("https://sso.qlu.edu.cn/login").unwrap();
        assert_eq!(jar.cookie_header_for_url(&sso_url, now, false).unwrap(), "CASTGC=tgt-val");

        // Debug representation must never leak cookie values.
        let dbg = format!("{jar:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("app-sid"));
        assert!(!dbg.contains("tgt-val"));
    }

    #[test]
    fn rejects_wildcard_and_foreign_domains_and_handles_set_cookie_expiry() {
        assert_eq!(normalize_allowed_domain("jw.qlu.edu.cn"), Some(ACADEMIC_DOMAIN));
        assert_eq!(normalize_allowed_domain(".sso.qlu.edu.cn"), Some(SSO_DOMAIN));
        for bad in [".qlu.edu.cn", "qlu.edu.cn", "evil.jw.qlu.edu.cn", "jw.qlu.edu.cn.evil.com", "example.com"] {
            assert_eq!(normalize_allowed_domain(bad), None, "{bad}");
        }

        let now = 1_700_000_000;
        let url = Url::parse("https://jw.qlu.edu.cn/jwglxt/xtgl/login_slogin.html").unwrap();
        let mut jar = CookieJar::new();
        jar.apply_set_cookie_headers(
            &url,
            [
                "JSESSIONID=first; Path=/jwglxt; HttpOnly; Secure",
                "JSESSIONID=root; Path=/; HttpOnly",
                "route=sticky; Path=/; SameSite=Lax",
                "bad=leak; Domain=.qlu.edu.cn; Path=/",
                "cross=leak; Domain=sso.qlu.edu.cn; Path=/",
            ],
            now,
            None,
        );
        assert_eq!(jar.cookies().len(), 3);

        // Expire one cookie via Max-Age=0 and another via Tomcat Expires date in the past.
        jar.apply_set_cookie_headers(
            &url,
            [
                "route=; Path=/; Max-Age=0",
                "JSESSIONID=deleted; Path=/; Expires=Thu, 01-Jan-1970 00:00:00 GMT",
            ],
            now,
            None,
        );
        assert_eq!(jar.cookies().len(), 1);
        assert_eq!(jar.cookies()[0].path, "/jwglxt");
    }

    #[test]
    fn encrypts_vault_and_clears_or_backs_up_corruption() {
        let dir = TempDir::new().unwrap();
        let crypto = CryptoBox::for_test(dir.path(), "student.qlu.toolbox.debug");
        let vault = SessionVault::from_path(dir.path().join(VAULT_FILE), crypto);
        assert!(!vault.has_usable_cookies());

        vault
            .merge_and_save([
                sample_cookie("jw.qlu.edu.cn", "/jwglxt", "JSESSIONID", "secret-cookie-123", true, None),
                sample_cookie("sso.qlu.edu.cn", "/", "CASTGC", "secret-tgt-456", true, None),
            ])
            .unwrap();
        assert!(vault.has_usable_cookies());

        let disk = fs::read(&vault.path).unwrap();
        assert!(CryptoBox::is_encrypted(&disk));
        let text = String::from_utf8_lossy(&disk);
        assert!(!text.contains("secret-cookie-123"));
        assert!(!text.contains("secret-tgt-456"));

        let loaded = vault.load().unwrap();
        assert_eq!(loaded.cookies().len(), 2);

        // Plaintext corruption triggers .broken backup.
        fs::write(&vault.path, b"not encrypted").unwrap();
        assert!(vault.load().unwrap().is_empty());
        assert!(dir.path().join("school-session.vault.broken").exists());

        vault.clear().unwrap();
        assert!(!vault.path.exists());

        // Stale epoch cannot resurrect vault after keep_login_state is disabled and later re-enabled.
        let stale_epoch = vault.current_epoch();
        vault.set_enabled(false).unwrap();
        assert!(!vault
            .merge_and_save_if_epoch(
                [sample_cookie("jw.qlu.edu.cn", "/", "JSESSIONID", "stale", true, None)],
                stale_epoch,
            )
            .unwrap());
        assert!(!vault.path.exists());
        vault.set_enabled(true).unwrap();
        assert!(!vault
            .merge_and_save_if_epoch(
                [sample_cookie("jw.qlu.edu.cn", "/", "JSESSIONID", "stale", true, None)],
                stale_epoch,
            )
            .unwrap());
        assert!(!vault.path.exists());
        let fresh_epoch = vault.current_epoch();
        assert!(vault
            .merge_and_save_if_epoch(
                [sample_cookie("jw.qlu.edu.cn", "/", "JSESSIONID", "fresh", true, None)],
                fresh_epoch,
            )
            .unwrap());
        assert!(vault.has_usable_cookies());
    }
}
