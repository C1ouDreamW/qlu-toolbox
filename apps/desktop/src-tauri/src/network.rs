use crate::{
    identity::{
        bridge_version, channel_version, is_lower_hex, BuildInfo, Channel, MIGRATION_POLICY,
    },
    storage,
};
use chrono::{DateTime, Utc};
use reqwest::{header, redirect, Client, Response};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};
use tauri::Url;

const API_ORIGIN: &str = "https://api.lumatile.cn";
const UPDATE_ORIGIN: &str = "https://lumatile.ishua.cloud";
const GITHUB_API: &str = "https://api.github.com/repos/C1ouDreamW/qlu-toolbox";
const GITHUB_REPOSITORIES: [&str; 2] = ["C1ouDreamW/qlu-toolbox", "C1ouDreamW/lumatile"];
const STATS_URL: &str = "https://lumatile.ishua.cloud/beacon/desktop";
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Target {
    platform: &'static str,
    arch: &'static str,
    id: &'static str,
    primary: &'static str,
}

const MAC: Target = Target {
    platform: "macos",
    arch: "arm64",
    id: "macos-arm64",
    primary: "dmg",
};
const WINDOWS: Target = Target {
    platform: "windows",
    arch: "x64",
    id: "windows-x64",
    primary: "installer",
};

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    name: String,
    notes: String,
    url: &'static str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u8,
    platform: String,
    arch: String,
    channel: Channel,
    version: String,
    tag: String,
    commit: String,
    name: String,
    notes: String,
    published_at: String,
    artifacts: BTreeMap<String, Artifact>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Artifact {
    url: String,
    fallback_url: String,
    sha256: String,
    size: u64,
}

fn client(user_agent: &'static str, seconds: u64) -> Result<Client, String> {
    Client::builder()
        .user_agent(user_agent)
        .timeout(Duration::from_secs(seconds))
        .https_only(true)
        .redirect(redirect::Policy::custom(|attempt| {
            let source = attempt.previous().last().and_then(Url::host_str);
            let target = attempt.url().host_str();
            let github_asset = source == Some("github.com")
                && matches!(
                    target,
                    Some(
                        "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                            | "github-releases.githubusercontent.com"
                    )
                );
            if attempt.previous().len() < 5 && (source == target || github_asset) {
                attempt.follow()
            } else {
                attempt.error("拒绝未授权的重定向")
            }
        }))
        .build()
        .map_err(|_| "无法初始化联网服务".into())
}

async fn body(mut response: Response) -> Result<Value, String> {
    let invalid = "服务响应无效";
    if response
        .content_length()
        .is_some_and(|size| size > MAX_RESPONSE_BYTES as u64)
    {
        return Err(invalid.into());
    }
    let mut content = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| invalid)? {
        if chunk.len() > MAX_RESPONSE_BYTES - content.len() {
            return Err(invalid.into());
        }
        content.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&content).map_err(|_| invalid.into())
}

fn channel_name(channel: Channel) -> &'static str {
    match channel {
        Channel::Stable => "stable",
        Channel::Alpha => "alpha",
        Channel::Debug => "debug",
    }
}

fn native_platform(info: &BuildInfo) -> &'static str {
    if info.platform == "macos" {
        "darwin"
    } else {
        "win32"
    }
}

pub fn download_page(info: &BuildInfo) -> &'static str {
    if info.platform == "macos" {
        "https://lumatile.cn/download/#download-mac"
    } else {
        "https://lumatile.cn/download/#download-windows"
    }
}

fn tag_version(tag: &str, target: Target, channel: Channel) -> Option<Version> {
    let prefix = match (target.platform, channel) {
        ("windows", Channel::Alpha) => "win-alpha-v",
        ("windows", Channel::Stable) => "win-v",
        ("macos", Channel::Alpha) => "mac-alpha-v",
        ("macos", Channel::Stable) => "mac-v",
        _ => return None,
    };
    let version = tag.strip_prefix('v').or_else(|| tag.strip_prefix(prefix))?;
    channel_version(version, channel).ok()
}

fn artifact_name(
    target: Target,
    role: &str,
    version: &str,
    bridge: bool,
    channel: Channel,
) -> Option<String> {
    let product = if channel == Channel::Alpha {
        "LumaTile-Alpha"
    } else {
        "LumaTile"
    };
    match (target.platform, role, bridge) {
        ("windows", "installer", true) => Some(format!("LumaTile_v{version}_x64_Setup.exe")),
        ("windows", "portable", true) => Some(format!("LumaTile_v{version}.zip")),
        ("macos", "dmg", true) => Some(format!("LumaTile_v{version}_arm64.dmg")),
        ("windows", "installer", false) => {
            Some(format!("{product}-Windows-v{version}-x64-Setup.exe"))
        }
        ("windows", "portable", false) => Some(format!("{product}-Windows-v{version}-x64.zip")),
        ("macos", "dmg", false) => Some(format!("{product}-macOS-v{version}-arm64.dmg")),
        _ => None,
    }
}

fn github_url(url: &str, tag: &str, file: &str) -> bool {
    GITHUB_REPOSITORIES
        .iter()
        .any(|repo| url == format!("https://github.com/{repo}/releases/download/{tag}/{file}"))
}

fn publication_date(date: &str) -> bool {
    let Some((seconds, suffix)) = date.split_at_checked(19) else {
        return false;
    };
    if suffix != "Z"
        && !suffix
            .strip_prefix('.')
            .and_then(|s| s.strip_suffix('Z'))
            .is_some_and(|ms| (1..=3).contains(&ms.len()) && ms.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    DateTime::parse_from_rfc3339(date).is_ok_and(|moment| {
        moment
            .with_timezone(&Utc)
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string()
            == seconds
    })
}

fn validate_manifest(
    raw: Value,
    target: Target,
    channel: Channel,
    bridge: Option<&str>,
) -> Result<Manifest, String> {
    let build = raw.get("buildNumber").cloned();
    let native = raw.get("nativeBuildVersion").cloned();
    let manifest: Manifest = serde_json::from_value(raw).map_err(|_| "更新清单结构无效")?;
    let version = channel_version(&manifest.version, channel)?;
    if manifest.schema_version != 2
        || manifest.platform != target.platform
        || manifest.arch != target.arch
        || manifest.channel != channel
        || tag_version(&manifest.tag, target, channel).as_ref() != Some(&version)
        || !is_lower_hex(&manifest.commit, 40)
        || manifest.name.trim().is_empty()
        || manifest.notes.trim().is_empty()
        || !publication_date(&manifest.published_at)
    {
        return Err("更新清单身份、版本或发布日期无效".into());
    }
    if build.is_some() || native.is_some() {
        let max = if target.platform == "windows" {
            65535
        } else {
            9999
        };
        let number = build
            .as_ref()
            .and_then(Value::as_u64)
            .filter(|value| (1..=max).contains(value))
            .ok_or("更新清单原生构建版本无效")?;
        let expected = if target.platform == "windows" {
            format!(
                "{}.{}.{}.{number}",
                version.major, version.minor, version.patch
            )
        } else {
            number.to_string()
        };
        if native.as_ref().and_then(Value::as_str) != Some(&expected) {
            return Err("更新清单原生构建版本无效".into());
        }
    }
    if !manifest.artifacts.contains_key(target.primary) {
        return Err("更新清单缺少本架构安装包".into());
    }
    let legacy = bridge.is_some_and(|bridge| manifest.tag == format!("v{bridge}"));
    for (role, artifact) in &manifest.artifacts {
        let file = artifact_name(target, role, &manifest.version, legacy, channel)
            .ok_or("更新清单安装包类型无效")?;
        if !github_url(&artifact.fallback_url, &manifest.tag, &file)
            || !(github_url(&artifact.url, &manifest.tag, &file)
                || artifact.url == format!("{UPDATE_ORIGIN}/releases/{}/{file}", manifest.tag))
            || !is_lower_hex(&artifact.sha256, 64)
            || !(1..=9_007_199_254_740_991).contains(&artifact.size)
        {
            return Err("更新清单安装包无效".into());
        }
    }
    Ok(manifest)
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Value>,
}

fn assets_match(artifacts: &BTreeMap<String, Artifact>, assets: &[Value]) -> bool {
    artifacts.values().all(|artifact| {
        let mut matching = assets
            .iter()
            .filter(|asset| asset["browser_download_url"].as_str() == Some(&artifact.fallback_url));
        matching.next().is_some_and(|asset| {
            asset["size"].as_u64() == Some(artifact.size)
                && asset
                    .get("state")
                    .is_none_or(|state| state.as_str() == Some("uploaded"))
                && (asset["digest"].is_null()
                    || asset["digest"].as_str() == Some(&format!("sha256:{}", artifact.sha256)))
        }) && matching.next().is_none()
    })
}

enum UpdateError {
    Unavailable(String),
    Invalid(String),
}

async fn github_json(http: &Client, url: &str) -> Result<(Value, bool), UpdateError> {
    let response = http
        .get(url)
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| UpdateError::Unavailable("无法连接 GitHub 更新源".into()))?;
    let status = response.status();
    if matches!(status.as_u16(), 403 | 429) || status.is_server_error() {
        return Err(UpdateError::Unavailable(format!(
            "GitHub 更新检查不可用（{status}）"
        )));
    }
    if !status.is_success() {
        return Err(UpdateError::Invalid(format!("更新源返回 {status}")));
    }
    let next = response
        .headers()
        .get(header::LINK)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|link| link.contains("rel=\"next\""));
    Ok((body(response).await.map_err(UpdateError::Invalid)?, next))
}

async fn candidate(
    http: &Client,
    release: &Release,
    target: Target,
    channel: Channel,
    bridge: Option<&str>,
) -> Result<Manifest, UpdateError> {
    let name = format!("update-{}.json", target.id);
    let mut metadata = release
        .assets
        .iter()
        .filter(|asset| asset["name"].as_str() == Some(&name));
    let url = metadata
        .next()
        .and_then(|item| item["browser_download_url"].as_str())
        .filter(|url| github_url(url, &release.tag_name, &name));
    let Some(url) = url.filter(|_| metadata.next().is_none()) else {
        return Err(UpdateError::Invalid("GitHub 发布缺少本架构清单".into()));
    };
    let (raw, _) = github_json(http, url).await?;
    let manifest = validate_manifest(raw, target, channel, bridge).map_err(UpdateError::Invalid)?;
    if manifest.tag != release.tag_name {
        return Err(UpdateError::Invalid("GitHub 清单与发布标签不一致".into()));
    }
    let (commit, _) =
        github_json(http, &format!("{GITHUB_API}/commits/{}", release.tag_name)).await?;
    if commit["sha"].as_str() != Some(&manifest.commit) {
        return Err(UpdateError::Invalid(
            "GitHub 清单与标签 commit 不一致".into(),
        ));
    }
    if !assets_match(&manifest.artifacts, &release.assets) {
        return Err(UpdateError::Invalid("GitHub 清单与安装包资产不一致".into()));
    }
    Ok(manifest)
}

pub async fn check_update(info: &BuildInfo) -> Result<Option<UpdateInfo>, String> {
    if !info.updates_enabled {
        return Ok(None);
    }
    let http = client("LumaTile-UpdateChecker", 10)?;
    let target = if info.platform == "macos" {
        MAC
    } else {
        WINDOWS
    };
    let bridge = if info.channel == Channel::Stable {
        bridge_version(MIGRATION_POLICY)?
    } else {
        None
    };
    let current = channel_version(&info.version, info.channel)?;
    let mut releases = Vec::new();
    for page in 1..=100 {
        let (raw, next) = github_json(
            &http,
            &format!("{GITHUB_API}/releases?per_page=100&page={page}"),
        )
        .await
        .map_err(|error| match error {
            UpdateError::Invalid(text) | UpdateError::Unavailable(text) => text,
        })?;
        let items = raw.as_array().ok_or("GitHub 发布列表无效")?;
        for raw in items {
            let Ok(release) = serde_json::from_value::<Release>(raw.clone()) else {
                continue;
            };
            if release.draft || release.prerelease != (info.channel == Channel::Alpha) {
                continue;
            }
            let Some(version) = tag_version(&release.tag_name, target, info.channel)
                .filter(|version| *version > current)
            else {
                continue;
            };
            if info.channel == Channel::Stable
                && release.tag_name.starts_with('v')
                && bridge.as_deref() != Some(&version.to_string())
            {
                let old_name = artifact_name(
                    target,
                    target.primary,
                    &version.to_string(),
                    true,
                    Channel::Stable,
                );
                let name = format!("update-{}.json", target.id);
                let names = || {
                    release
                        .assets
                        .iter()
                        .filter_map(|asset| asset["name"].as_str())
                };
                if names().any(|asset| Some(asset) == old_name.as_deref())
                    || !names().any(|asset| asset == name || asset == "release-record.json")
                {
                    continue;
                }
            }
            releases.push((version, release));
        }
        if !next && items.len() < 100 {
            break;
        }
        if page == 100 {
            return Err("GitHub 发布列表过长，无法完成更新检查".into());
        }
    }
    releases.sort_by(|a, b| b.0.cmp(&a.0));
    let mut first_error = None;
    for (_, release) in releases {
        match candidate(&http, &release, target, info.channel, bridge.as_deref()).await {
            Ok(manifest) => {
                return Ok(Some(UpdateInfo {
                    version: manifest.version,
                    name: manifest.name,
                    notes: manifest.notes,
                    url: download_page(info),
                }))
            }
            Err(UpdateError::Unavailable(error)) => return Err(error),
            Err(UpdateError::Invalid(error)) => {
                first_error.get_or_insert(error);
            }
        }
    }
    if let Some(error) = first_error {
        return Err(format!("没有可核验的本平台更新：{error}"));
    }
    Ok(None)
}

pub async fn fetch_announcement(info: &BuildInfo) -> Option<Value> {
    if info.channel == Channel::Debug {
        return None;
    }
    let response = client("LumaTile-Announcement", 5)
        .ok()?
        .get(format!(
            "{API_ORIGIN}/{}/announcement.json",
            channel_name(info.channel)
        ))
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let item = body(response).await.ok()?;
    let expires = item["expiresAt"].as_str();
    if item["schemaVersion"].as_u64() != Some(1)
        || expires
            .and_then(|date| DateTime::parse_from_rfc3339(date).ok())
            .is_some_and(|time| time < Utc::now())
    {
        return None;
    }
    let url = item["url"]
        .as_str()
        .filter(|url| Url::parse(url).is_ok_and(|url| url.scheme() == "https"));
    Some(json!({
        "id": item["id"].as_str()?, "title": item["title"].as_str()?, "body": item["body"].as_str()?,
        "level": if item["level"].as_str() == Some("warning") { "warning" } else { "info" }, "url": url, "expiresAt": expires,
    }))
}

fn resolve_install_id(config: &Path) -> String {
    let parent = config.parent().unwrap_or(config);
    let file = config.join("stats-client.json");
    let read_id = |path: &Path| {
        let value: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        value["installId"]
            .as_str()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .map(String::from)
    };
    read_id(&file).unwrap_or_else(|| {
        let id = ["QLUToolbox", "LumaTile", "lumatile"]
            .into_iter()
            .find_map(|legacy| read_id(&parent.join(legacy).join("stats-client.json")))
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let _ = storage::atomic_json(&file, &json!({"installId": id}));
        id
    })
}

pub async fn send_stats(info: &BuildInfo, config: &Path) {
    if !info.telemetry_enabled {
        return;
    }
    let Ok(client) = client("LumaTile-Stats", 5) else {
        return;
    };
    let install_id = resolve_install_id(config);
    let arch = if info.platform == "macos" {
        "arm64"
    } else {
        "x64"
    };
    let _ = client
        .get(STATS_URL)
        .query(&[
            ("v", info.version.as_str()),
            ("os", native_platform(info)),
            ("arch", arch),
            ("id", &install_id),
        ])
        .send()
        .await;
}

pub async fn submit_feedback(info: &BuildInfo, params: &Value) -> Result<Value, String> {
    let kind = params["type"].as_str().unwrap_or_default();
    let content = params["content"].as_str().unwrap_or_default().trim();
    let contact = params["contact"].as_str().unwrap_or_default().trim();
    if !matches!(kind, "bug" | "suggestion")
        || !(2..=2000).contains(&content.encode_utf16().count())
        || contact.encode_utf16().count() > 120
    {
        return Err("请检查反馈内容后重试".into());
    }
    let system = os_info::get();
    let arch = if info.platform == "macos" {
        "arm64"
    } else {
        "x64"
    };
    let response = client("LumaTile-Feedback", 10)?
        .post(format!("{API_ORIGIN}/v1/feedback-submissions"))
        .json(&json!({
            "type": kind, "content": content, "contact": contact, "platform": "desktop",
            "appVersion": info.version, "channel": channel_name(info.channel),
            "systemVersion": format!("{} {} · {arch}", native_platform(info), system.version()),
        }))
        .send()
        .await
        .map_err(|_| "无法连接反馈服务")?;
    let status = response.status();
    let result = body(response).await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(result["detail"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("反馈服务返回 {status}")));
    }
    let id = result["id"].as_str().ok_or("反馈服务响应无效")?;
    Ok(json!({"id": id}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Value {
        json!({
            "schemaVersion": 2, "platform": "macos", "arch": "arm64", "channel": "alpha",
            "version": "2.1.0-alpha.10", "tag": "v2.1.0-alpha.10", "commit": "a".repeat(40),
            "name": "LumaTile Alpha", "notes": "测试", "publishedAt": "2026-12-28T12:34:56.123Z",
            "buildNumber": 15, "nativeBuildVersion": "15",
            "artifacts": { "dmg": {
                "url": "https://lumatile.ishua.cloud/releases/v2.1.0-alpha.10/LumaTile-Alpha-macOS-v2.1.0-alpha.10-arm64.dmg",
                "fallbackUrl": "https://github.com/C1ouDreamW/qlu-toolbox/releases/download/v2.1.0-alpha.10/LumaTile-Alpha-macOS-v2.1.0-alpha.10-arm64.dmg",
                "sha256": "b".repeat(64), "size": 12345,
            }}
        })
    }

    #[test]
    fn validates_manifest_identity_date_artifact_urls_and_native_versions() {
        let valid = manifest();
        assert!(validate_manifest(valid.clone(), MAC, Channel::Alpha, None).is_ok());
        assert!(validate_manifest(valid.clone(), WINDOWS, Channel::Alpha, None).is_err());
        assert!(validate_manifest(valid.clone(), MAC, Channel::Stable, None).is_err());
        for (field, value) in [
            ("tag", json!("mac-v2.1.0-alpha.10")),
            ("commit", json!("f".repeat(39))),
            ("publishedAt", json!("2026-02-30T12:34:56Z")),
            ("buildNumber", json!(0)),
            ("nativeBuildVersion", Value::Null),
        ] {
            let mut raw = valid.clone();
            raw[field] = value;
            assert!(
                validate_manifest(raw, MAC, Channel::Alpha, None).is_err(),
                "{field}"
            );
        }
        let mut raw = valid;
        raw["artifacts"]["dmg"]["fallbackUrl"] = json!("https://example.test/asset.dmg");
        assert!(validate_manifest(raw, MAC, Channel::Alpha, None).is_err());
    }

    #[test]
    fn release_assets_must_match_verified_metadata() {
        let manifest = validate_manifest(manifest(), MAC, Channel::Alpha, None).unwrap();
        let artifact = &manifest.artifacts["dmg"];
        let asset = json!({
            "browser_download_url": artifact.fallback_url, "size": artifact.size, "state": "uploaded",
            "digest": format!("sha256:{}", artifact.sha256),
        });
        assert!(assets_match(&manifest.artifacts, &[asset.clone()]));
        assert!(!assets_match(
            &manifest.artifacts,
            &[asset.clone(), asset.clone()]
        ));
        for (field, value) in [
            ("size", json!(123)),
            ("digest", json!("no")),
            ("state", json!("pending")),
        ] {
            let mut invalid = asset.clone();
            invalid[field] = value;
            assert!(!assets_match(&manifest.artifacts, &[invalid]));
        }
    }

    #[test]
    fn only_https_and_mailto_links_are_allowed() {
        for valid in ["https://example.test", "mailto:user@example.test"] {
            assert!(crate::commands::external_url(valid).is_ok());
        }
        for invalid in [
            "http://example.test",
            "file:///tmp/file",
            "javascript:void(0)",
            "/local",
        ] {
            assert!(crate::commands::external_url(invalid).is_err());
        }
    }

    #[test]
    fn resolves_install_id_from_legacy_qlutoolbox_and_persists_atomically() {
        let root = tempfile::TempDir::new().unwrap();
        let config = root.path().join("LumaTile-Stable");
        let qlu_file = root.path().join("QLUToolbox/stats-client.json");
        let lumatile_file = root.path().join("LumaTile/stats-client.json");
        let qlu_id = "11111111-1111-4111-8111-111111111111";
        let lumatile_id = "22222222-2222-4222-8222-222222222222";
        storage::atomic_json(&qlu_file, &json!({ "installId": qlu_id })).unwrap();
        storage::atomic_json(&lumatile_file, &json!({ "installId": lumatile_id })).unwrap();

        assert_eq!(resolve_install_id(&config), qlu_id);
        let persisted: Value =
            serde_json::from_slice(&fs::read(config.join("stats-client.json")).unwrap()).unwrap();
        assert_eq!(persisted["installId"].as_str(), Some(qlu_id));
        let original_qlu: Value = serde_json::from_slice(&fs::read(&qlu_file).unwrap()).unwrap();
        assert_eq!(original_qlu["installId"].as_str(), Some(qlu_id));
        let original_lumatile: Value =
            serde_json::from_slice(&fs::read(&lumatile_file).unwrap()).unwrap();
        assert_eq!(original_lumatile["installId"].as_str(), Some(lumatile_id));
    }

    #[test]
    fn keeps_existing_install_id_and_handles_corrupted_legacy_files() {
        let root = tempfile::TempDir::new().unwrap();
        let config = root.path().join("LumaTile-Stable");
        let current_file = config.join("stats-client.json");
        let current_id = "33333333-3333-4333-8333-333333333333";
        let qlu_id = "44444444-4444-4444-8444-444444444444";
        storage::atomic_json(&current_file, &json!({ "installId": current_id })).unwrap();
        storage::atomic_json(
            &root.path().join("QLUToolbox/stats-client.json"),
            &json!({ "installId": qlu_id }),
        )
        .unwrap();
        assert_eq!(resolve_install_id(&config), current_id);

        let fallback_root = tempfile::TempDir::new().unwrap();
        let fallback_config = fallback_root.path().join("LumaTile-Stable");
        let fallback_qlu = fallback_root.path().join("QLUToolbox/stats-client.json");
        let fallback_id = "55555555-5555-4555-8555-555555555555";
        fs::create_dir_all(fallback_qlu.parent().unwrap()).unwrap();
        fs::write(&fallback_qlu, b"{broken").unwrap();
        storage::atomic_json(
            &fallback_root.path().join("LumaTile/stats-client.json"),
            &json!({ "installId": fallback_id }),
        )
        .unwrap();
        assert_eq!(resolve_install_id(&fallback_config), fallback_id);

        let invalid_root = tempfile::TempDir::new().unwrap();
        let invalid_config = invalid_root.path().join("LumaTile-Stable");
        storage::atomic_json(
            &invalid_root.path().join("QLUToolbox/stats-client.json"),
            &json!({ "installId": "not-a-uuid" }),
        )
        .unwrap();
        let generated = resolve_install_id(&invalid_config);
        assert!(uuid::Uuid::parse_str(&generated).is_ok());
        assert_eq!(resolve_install_id(&invalid_config), generated);

        let empty_root = tempfile::TempDir::new().unwrap();
        let empty_config = empty_root.path().join("LumaTile-Stable");
        let fresh = resolve_install_id(&empty_config);
        assert!(uuid::Uuid::parse_str(&fresh).is_ok());
        assert_eq!(resolve_install_id(&empty_config), fresh);
    }
}
