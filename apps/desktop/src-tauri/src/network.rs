use crate::{
    diagnostics::{write_error, ErrorCode},
    identity::{
        bridge_version, channel_version, is_lower_hex, BuildInfo, Channel, MIGRATION_POLICY,
    },
    storage,
};
use chrono::{DateTime, Utc};
use reqwest::{header, redirect, Client, Response, StatusCode};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, future::Future, io::Read, path::Path, time::Duration};
use tauri::Url;

mod diagnostic_feedback;
pub use diagnostic_feedback::submit_feedback_with_diagnostics;

const API_ORIGIN: &str = "https://api.lumatile.cn";
const UPDATE_ORIGIN: &str = "https://lumatile.ishua.cloud";
const GITHUB_API: &str = "https://api.github.com/repos/C1ouDreamW/qlu-toolbox";
const GITHUB_REPOSITORIES: [&str; 2] = ["C1ouDreamW/qlu-toolbox", "C1ouDreamW/lumatile"];
const WEBSITE_URL: &str = "https://lumatile.cn";
const BEACON_URL: &str = "https://api.lumatile.cn/api/v1/telemetry/beacon";
const FEEDBACK_URL: &str = "https://api.lumatile.cn/api/v1/feedback";
const UPDATE_TIMEOUT_SECONDS: u64 = 5;
const UPDATE_NETWORK_ERROR: &str = "无法检查更新，请检查网络连接";
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONFIG_BYTES: usize = 256 * 1024;
const MAX_CONFIG_CACHE_BYTES: usize = 4 * MAX_CONFIG_BYTES;
const DEFAULT_CONFIG_TTL_SECONDS: u64 = 21_600;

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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublicManifest {
    schema_version: u8,
    channel: Channel,
    platform: String,
    version: String,
    tag: String,
    commit: String,
    published_at: String,
    notes: String,
    build_number: u64,
    native_build_version: String,
    artifacts: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublicArtifact {
    filename: String,
    size: u64,
    sha256: String,
    hosted: bool,
    direct_url: String,
    github_url: String,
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
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.scheme() == "https"
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && (source == target || github_asset)
            {
                attempt.follow()
            } else {
                attempt.error("拒绝未授权的重定向")
            }
        }))
        .build()
        .map_err(|_| "无法初始化联网服务".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkIssue {
    pub code: ErrorCode,
    pub status: Option<u16>,
}

impl NetworkIssue {
    fn new(code: ErrorCode) -> Self {
        Self { code, status: None }
    }

    fn transport(error: reqwest::Error) -> Self {
        Self::new(if error.is_timeout() {
            ErrorCode::Timeout
        } else if error.is_redirect() {
            ErrorCode::PermissionDenied
        } else {
            ErrorCode::NetworkUnavailable
        })
    }

    fn http(status: StatusCode) -> Self {
        let code = match status.as_u16() {
            429 => ErrorCode::RateLimited,
            401 | 403 => ErrorCode::PermissionDenied,
            _ => ErrorCode::HttpError,
        };
        Self { code, status: Some(status.as_u16()) }
    }
}

async fn body(response: Response) -> Result<Value, String> {
    body_limited(response, MAX_RESPONSE_BYTES).await.map_err(|_| "服务响应无效".into())
}

async fn body_limited(mut response: Response, limit: usize) -> Result<Value, NetworkIssue> {
    let invalid = NetworkIssue::new(ErrorCode::InvalidResponse);
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(invalid);
    }
    let mut content = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(NetworkIssue::transport)? {
        if chunk.len() > limit - content.len() {
            return Err(invalid);
        }
        content.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&content).map_err(|_| NetworkIssue::new(ErrorCode::ParseFailed))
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

pub fn download_page() -> &'static str {
    WEBSITE_URL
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

fn valid_native_version(target: Target, version: &Version, number: u64, native: &str) -> bool {
    if target.platform == "windows" {
        (1..=65535).contains(&number)
            && native
                == format!(
                    "{}.{}.{}.{number}",
                    version.major, version.minor, version.patch
                )
    } else {
        (1..=9999).contains(&number) && native == number.to_string()
    }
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
        if !build
            .as_ref()
            .and_then(Value::as_u64)
            .is_some_and(|number| {
                native
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|native| valid_native_version(target, &version, number, native))
            })
        {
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

fn validate_public_manifest(
    raw: Value,
    target: Target,
    channel: Channel,
    bridge: Option<&str>,
    current: &Version,
) -> Result<Option<UpdateInfo>, String> {
    let mut manifest: PublicManifest =
        serde_json::from_value(raw).map_err(|_| "公开更新清单结构无效")?;
    let version = channel_version(&manifest.version, channel)?;
    if manifest.schema_version != 1
        || manifest.channel != channel
        || manifest.platform != target.id
        || tag_version(&manifest.tag, target, channel).as_ref() != Some(&version)
        || !is_lower_hex(&manifest.commit, 40)
        || manifest.notes.trim().is_empty()
        || !publication_date(&manifest.published_at)
        || !valid_native_version(
            target,
            &version,
            manifest.build_number,
            &manifest.native_build_version,
        )
    {
        return Err("公开更新清单的身份、版本或元数据无效".into());
    }
    let legacy = bridge.is_some_and(|bridge| manifest.tag == format!("v{bridge}"));
    let file = artifact_name(target, target.primary, &manifest.version, legacy, channel)
        .ok_or("公开更新清单安装包类型无效")?;
    let artifact: PublicArtifact = serde_json::from_value(
        manifest
            .artifacts
            .remove(target.primary)
            .ok_or("公开更新清单缺少本架构安装包")?,
    )
    .map_err(|_| "公开更新清单安装包结构无效")?;
    if artifact.filename != file
        || !artifact.hosted
        || !github_url(&artifact.github_url, &manifest.tag, &file)
        || artifact.direct_url != format!("{API_ORIGIN}/releases/{}/{file}", manifest.tag)
        || !is_lower_hex(&artifact.sha256, 64)
        || !(1..=9_007_199_254_740_991).contains(&artifact.size)
    {
        return Err("公开更新清单安装包无效".into());
    }
    Ok((version > *current).then(|| UpdateInfo {
        name: format!("一格有光 {}", manifest.version),
        version: manifest.version,
        notes: manifest.notes,
        url: WEBSITE_URL,
    }))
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
    Unavailable(NetworkIssue),
    Invalid(NetworkIssue),
}

async fn github_json(http: &Client, url: &str) -> Result<(Value, bool), UpdateError> {
    let response = http
        .get(url)
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| UpdateError::Unavailable(NetworkIssue::transport(error)))?;
    let status = response.status();
    if matches!(status.as_u16(), 403 | 429) || status.is_server_error() {
        return Err(UpdateError::Unavailable(NetworkIssue::http(status)));
    }
    if status != StatusCode::OK {
        return Err(UpdateError::Invalid(NetworkIssue::http(status)));
    }
    let next = response
        .headers()
        .get(header::LINK)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|link| link.contains("rel=\"next\""));
    Ok((body_limited(response, MAX_RESPONSE_BYTES).await.map_err(UpdateError::Invalid)?, next))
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
        return Err(UpdateError::Invalid(NetworkIssue::new(ErrorCode::InvalidResponse)));
    };
    let (raw, _) = github_json(http, url).await?;
    let manifest = validate_manifest(raw, target, channel, bridge)
        .map_err(|_| UpdateError::Invalid(NetworkIssue::new(ErrorCode::InvalidData)))?;
    if manifest.tag != release.tag_name {
        return Err(UpdateError::Invalid(NetworkIssue::new(ErrorCode::IntegrityFailed)));
    }
    let (commit, _) =
        github_json(http, &format!("{GITHUB_API}/commits/{}", release.tag_name)).await?;
    if commit["sha"].as_str() != Some(&manifest.commit) {
        return Err(UpdateError::Invalid(NetworkIssue::new(ErrorCode::IntegrityFailed)));
    }
    if !assets_match(&manifest.artifacts, &release.assets) {
        return Err(UpdateError::Invalid(NetworkIssue::new(ErrorCode::IntegrityFailed)));
    }
    Ok(manifest)
}

type UpdateResult = Result<Option<UpdateInfo>, (String, NetworkIssue)>;

pub async fn check_update(info: &BuildInfo, fallback: impl FnOnce(NetworkIssue)) -> UpdateResult {
    let unsupported = NetworkIssue::new(ErrorCode::UnsupportedVersion);
    if !info.updates_enabled || info.channel == Channel::Debug {
        return Err(("当前构建未启用在线更新".into(), unsupported));
    }
    let http = client("LumaTile-UpdateChecker", UPDATE_TIMEOUT_SECONDS)
        .map_err(|message| (message, NetworkIssue::new(ErrorCode::Unexpected)))?;
    let target = if info.platform == "macos" {
        MAC
    } else {
        WINDOWS
    };
    let bridge = if info.channel == Channel::Stable {
        bridge_version(MIGRATION_POLICY).map_err(|message| (message.into(), unsupported))?
    } else {
        None
    };
    let current = channel_version(&info.version, info.channel).map_err(|message| (message.into(), unsupported))?;
    let channel = info.channel;
    let url = format!(
        "{API_ORIGIN}/public/channels/{}/releases/{}.json",
        channel_name(channel),
        target.id
    );
    update_with_fallback(
        async {
            let raw = fetch_public_release(&http, &url).await?;
            validate_public_manifest(raw, target, channel, bridge.as_deref(), &current)
                .map_err(|_| NetworkIssue::new(ErrorCode::InvalidData))
        },
        async {
            tokio::time::timeout(
                Duration::from_secs(UPDATE_TIMEOUT_SECONDS),
                github_update(
                    &http,
                    &format!("{GITHUB_API}/releases"),
                    target,
                    channel,
                    bridge.as_deref(),
                    &current,
                ),
            )
            .await
            .map_err(|_| NetworkIssue::new(ErrorCode::Timeout))?
        },
        fallback,
    )
    .await
}

async fn fetch_public_release(http: &Client, url: &str) -> Result<Value, NetworkIssue> {
    let response = http
        .get(url)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(NetworkIssue::transport)?;
    if response.status() != StatusCode::OK {
        return Err(NetworkIssue::http(response.status()));
    }
    body_limited(response, MAX_RESPONSE_BYTES).await
}

async fn update_with_fallback(
    primary: impl Future<Output = Result<Option<UpdateInfo>, NetworkIssue>>,
    backup: impl Future<Output = Result<Option<UpdateInfo>, NetworkIssue>>,
    fallback: impl FnOnce(NetworkIssue),
) -> UpdateResult {
    match primary.await {
        Ok(result) => Ok(result),
        Err(issue) => {
            fallback(issue);
            backup.await.map_err(|issue| (UPDATE_NETWORK_ERROR.into(), issue))
        }
    }
}

async fn github_update(
    http: &Client,
    releases_url: &str,
    target: Target,
    channel: Channel,
    bridge: Option<&str>,
    current: &Version,
) -> Result<Option<UpdateInfo>, NetworkIssue> {
    const MAX_PAGES: u8 = 5;
    let mut releases = Vec::new();
    let mut first_error = None;
    for page in 1..=MAX_PAGES {
        let (raw, next) = github_json(http, &format!("{releases_url}?per_page=100&page={page}"))
            .await
            .map_err(|error| match error {
                UpdateError::Invalid(issue) | UpdateError::Unavailable(issue) => issue,
            })?;
        let items = raw.as_array().ok_or(NetworkIssue::new(ErrorCode::InvalidResponse))?;
        for raw in items {
            let Some(release) = serde_json::from_value::<Release>(raw.clone())
                .ok()
                .filter(|release| !release.tag_name.trim().is_empty())
            else {
                first_error.get_or_insert(NetworkIssue::new(ErrorCode::InvalidResponse));
                continue;
            };
            if release.draft || release.prerelease != (channel == Channel::Alpha) {
                continue;
            }
            let Some(version) =
                tag_version(&release.tag_name, target, channel).filter(|version| version > current)
            else {
                continue;
            };
            if channel == Channel::Stable
                && release.tag_name.starts_with('v')
                && bridge != Some(&version.to_string())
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
        if page == MAX_PAGES {
            return Err(NetworkIssue::new(ErrorCode::InvalidResponse));
        }
    }
    releases.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, release) in releases {
        match candidate(http, &release, target, channel, bridge).await {
            Ok(manifest) => {
                return Ok(Some(UpdateInfo {
                    version: manifest.version,
                    name: manifest.name,
                    notes: manifest.notes,
                    url: WEBSITE_URL,
                }))
            }
            Err(UpdateError::Unavailable(error)) => return Err(error),
            Err(UpdateError::Invalid(error)) => {
                first_error.get_or_insert(error);
            }
        }
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    Ok(None)
}

pub async fn fetch_announcement(info: &BuildInfo) -> Result<Value, String> {
    if info.channel == Channel::Debug {
        return Err("当前构建未启用公告".into());
    }
    let response = client("LumaTile-Announcement", 5)?
        .get(format!(
            "{API_ORIGIN}/public/channels/{}/announcement.json",
            channel_name(info.channel)
        ))
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| "公告不可用")?;
    if response.status() != StatusCode::OK {
        return Err("公告不可用".into());
    }
    parse_announcement(body(response).await?, Utc::now()).ok_or_else(|| "公告格式无效".into())
}

fn parse_announcement(raw: Value, now: DateTime<Utc>) -> Option<Value> {
    if raw["schemaVersion"].as_u64() != Some(1) {
        return None;
    }
    let item = raw.get("announcement")?;
    if !raw["active"].as_bool()? {
        return item.is_null().then_some(Value::Null);
    }
    let (id, title, text, level) = (
        item["id"].as_str()?,
        item["title"].as_str()?,
        item["body"].as_str()?,
        item["level"].as_str()?,
    );
    if [id, title, text]
        .iter()
        .any(|value| value.trim().is_empty())
        || !matches!(level, "info" | "warning")
    {
        return None;
    }
    let expires = if item["expiresAt"].is_null() {
        None
    } else {
        let expires = item["expiresAt"].as_str()?;
        if DateTime::parse_from_rfc3339(expires).ok()? <= now {
            return None;
        }
        Some(expires)
    };
    let url = item["url"].as_str().filter(|value| {
        value.starts_with("https://")
            && !value[8..]
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default()
                .contains('@')
            && Url::parse(value).is_ok_and(|url| {
                url.has_host()
                    && url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
            })
    });
    Some(json!({
        "id": id, "title": title, "body": text, "level": level, "url": url, "expiresAt": expires,
    }))
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfigCache {
    channel: String,
    etag: Option<String>,
    fetched_at: u64,
    ttl_seconds: u64,
    envelope: Value,
}

fn config_ttl(envelope: &Value, channel: &str) -> Option<u64> {
    let published_at = envelope["publishedAt"].as_str()?;
    if envelope["schemaVersion"].as_u64() != Some(1)
        || envelope["channel"].as_str() != Some(channel)
        || !envelope["revision"]
            .as_u64()
            .is_some_and(|v| v <= 9_007_199_254_740_991)
        || !published_at.ends_with('Z')
        || published_at.starts_with("0000")
        || !DateTime::parse_from_rfc3339(published_at).is_ok_and(|moment| {
            published_at.get(..19) == Some(moment.format("%Y-%m-%dT%H:%M:%S").to_string().as_str())
        })
        || !envelope["modules"].is_object()
    {
        return None;
    }
    Some(
        envelope["ttlSeconds"]
            .as_f64()
            .filter(|value| value.fract() == 0.0)
            .map_or(DEFAULT_CONFIG_TTL_SECONDS, |value| {
                value.clamp(300.0, 604_800.0) as u64
            }),
    )
}

fn read_config_cache(path: &Path, channel: &str) -> Option<ConfigCache> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_CONFIG_CACHE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CONFIG_CACHE_BYTES {
        return None;
    }
    let cached: ConfigCache = serde_json::from_slice(&bytes).ok()?;
    if cached.channel != channel
        || config_ttl(&cached.envelope, channel)? != cached.ttl_seconds
        || serde_json::to_vec(&cached.envelope).ok()?.len() > MAX_CONFIG_BYTES
    {
        return None;
    }
    Some(cached)
}

fn config_etag(value: &str) -> Option<header::HeaderValue> {
    if value.len() > 512 {
        return None;
    }
    let opaque = value.strip_prefix("W/").unwrap_or(value);
    if !opaque
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .is_some_and(|value| {
            value
                .bytes()
                .all(|b| b == b'!' || (b'#'..=b'~').contains(&b))
        })
    {
        return None;
    }
    header::HeaderValue::from_str(value).ok()
}

#[derive(Serialize)]
pub struct ConfigResult {
    value: Value,
    pub failed: bool,
    #[serde(skip)]
    pub issue: Option<NetworkIssue>,
}

pub async fn fetch_remote_config(
    info: &BuildInfo,
    config_dir: &Path,
    force: bool,
    cache_only: bool,
) -> ConfigResult {
    if info.channel == Channel::Debug {
        return ConfigResult {
            value: Value::Null,
            failed: false,
            issue: None,
        };
    }
    let channel = channel_name(info.channel);
    let url = format!("{API_ORIGIN}/public/channels/{channel}/config.json");
    let path = config_dir.join("remote-config.json");
    if cache_only {
        return ConfigResult {
            value: read_config_cache(&path, channel).map_or(Value::Null, |cache| cache.envelope),
            failed: false,
            issue: None,
        };
    }
    fetch_config(
        client("LumaTile-RemoteConfig", 5).ok().as_ref(),
        &url,
        &path,
        channel,
        force,
        Utc::now().timestamp().max(0) as u64,
    )
    .await
}

async fn fetch_config(
    http: Option<&Client>,
    url: &str,
    path: &Path,
    channel: &str,
    force: bool,
    now: u64,
) -> ConfigResult {
    let mut cached = read_config_cache(path, channel);
    let fresh = cached.as_ref().is_some_and(|cached| {
        now.checked_sub(cached.fetched_at)
            .is_some_and(|age| age < cached.ttl_seconds)
    });
    let refresh = async {
        if !force && fresh {
            return Ok(None);
        }
        let http = http.ok_or(NetworkIssue::new(ErrorCode::Unexpected))?;
        let mut request = http.get(url).header(header::ACCEPT, "application/json");
        let etag = cached
            .as_ref()
            .and_then(|cached| cached.etag.as_deref())
            .and_then(config_etag);
        let conditional = etag.is_some();
        if let Some(etag) = etag {
            request = request.header(header::IF_NONE_MATCH, etag);
        }
        let response = request.send().await.map_err(NetworkIssue::transport)?;
        let next = match response.status() {
            StatusCode::NOT_MODIFIED if conditional => {
                let mut next = cached.take().ok_or(NetworkIssue::new(ErrorCode::InvalidResponse))?;
                next.fetched_at = now;
                next
            }
            StatusCode::OK => {
                let etag = response
                    .headers()
                    .get(header::ETAG)
                    .and_then(|value| value.to_str().ok())
                    .filter(|value| config_etag(value).is_some())
                    .map(str::to_owned);
                let envelope = body_limited(response, MAX_CONFIG_BYTES).await?;
                let ttl_seconds = config_ttl(&envelope, channel)
                    .filter(|_| serde_json::to_vec(&envelope).is_ok_and(|bytes| bytes.len() <= MAX_CONFIG_BYTES))
                    .ok_or(NetworkIssue::new(ErrorCode::InvalidData))?;
                ConfigCache { channel: channel.into(), etag, fetched_at: now, ttl_seconds, envelope }
            }
            status => return Err(NetworkIssue::http(status)),
        };
        let issue = storage::atomic_json(path, &next).err().map(|error| NetworkIssue::new(write_error(&error)));
        cached = Some(next);
        Ok(issue)
    }.await;
    ConfigResult {
        value: cached.map_or(Value::Null, |cached| cached.envelope),
        failed: refresh.is_err(),
        issue: refresh.unwrap_or_else(Some),
    }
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

pub async fn send_stats(info: &BuildInfo, config: &Path) -> bool {
    if !info.telemetry_enabled || info.channel != Channel::Stable {
        return false;
    }
    let Ok(client) = client("LumaTile-Stats", 5) else {
        return false;
    };
    let install_id = resolve_install_id(config);
    request_beacon(&client, BEACON_URL, info, &install_id).await
}

async fn request_beacon(client: &Client, url: &str, info: &BuildInfo, install_id: &str) -> bool {
    client
        .get(url)
        .query(&stats_query(info, install_id))
        .send()
        .await
        .is_ok_and(|response| response.status() == StatusCode::NO_CONTENT)
}

fn stats_query<'a>(info: &'a BuildInfo, id: &'a str) -> [(&'static str, &'a str); 6] {
    [
        ("client", "desktop"),
        ("channel", channel_name(info.channel)),
        ("v", info.version.as_str()),
        ("os", native_platform(info)),
        (
            "arch",
            if info.platform == "macos" {
                "arm64"
            } else {
                "x64"
            },
        ),
        ("id", id),
    ]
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
        .post(FEEDBACK_URL)
        .json(&json!({
            "type": kind, "content": content, "contact": contact, "platform": info.platform,
            "appVersion": info.version, "channel": channel_name(info.channel),
            "systemVersion": format!("{} {} · {arch}", native_platform(info), system.version()),
        }))
        .send()
        .await
        .map_err(|_| "无法连接反馈服务")?;
    let status = response.status();
    let result = body(response).await.unwrap_or(Value::Null);
    feedback_receipt(status, result)
}

fn feedback_receipt(status: StatusCode, result: Value) -> Result<Value, String> {
    if status != StatusCode::CREATED {
        return Err(result["detail"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("反馈服务返回 {status}")));
    }
    let id = result["id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or("反馈服务响应无效")?;
    Ok(json!({"id": id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        future,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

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

    fn public_manifest(target: Target) -> Value {
        let version = "2.1.0-alpha.10";
        let tag = format!("v{version}");
        let file = artifact_name(target, target.primary, version, false, Channel::Alpha).unwrap();
        json!({
            "schemaVersion": 1, "platform": target.id, "channel": "alpha",
            "version": version, "tag": tag, "commit": "a".repeat(40),
            "notes": "测试", "publishedAt": "2026-12-28T12:34:56Z",
            "buildNumber": 15, "nativeBuildVersion": if target.platform == "windows" { "2.1.0.15" } else { "15" },
            "artifacts": { (target.primary): {
                "filename": file, "hosted": true,
                "directUrl": format!("{API_ORIGIN}/releases/{tag}/{file}"),
                "githubUrl": format!("https://github.com/{}/releases/download/{tag}/{file}", GITHUB_REPOSITORIES[0]),
                "sha256": "b".repeat(64), "size": 12345,
            }}
        })
    }

    #[test]
    fn public_manifests_check_target_native_versions_and_both_urls_before_comparing() {
        let equal = Version::parse("2.1.0-alpha.10").unwrap();
        let older = Version::parse("2.1.0-alpha.2").unwrap();
        for target in [MAC, WINDOWS] {
            let raw = public_manifest(target);
            let validate =
                |raw, current| validate_public_manifest(raw, target, Channel::Alpha, None, current);
            assert!(validate(raw.clone(), &equal).unwrap().is_none());
            let update = validate(raw.clone(), &older).unwrap().unwrap();
            assert_eq!(update.version, "2.1.0-alpha.10");
            assert_eq!(update.url, "https://lumatile.cn");
            for (field, value) in [
                ("schemaVersion", json!(2)),
                ("platform", json!("android")),
                ("channel", json!("stable")),
                ("commit", json!("abc")),
                ("notes", json!(" ")),
                ("tag", json!("v2.1.0-alpha.11")),
                ("buildNumber", json!(0)),
                ("nativeBuildVersion", Value::Null),
                ("publishedAt", json!("2026-02-30T00:00:00Z")),
            ] {
                let mut edited = raw.clone();
                edited[field] = value;
                assert!(validate(edited, &equal).is_err(), "{field}");
            }
            for (field, value) in [
                ("githubUrl", json!("https://example.test/APK")),
                (
                    "directUrl",
                    json!("http://api.lumatile.cn/releases/invalid"),
                ),
                ("hosted", json!(false)),
                ("sha256", json!("bad")),
                ("size", json!(0)),
                ("filename", json!("wrong.bin")),
            ] {
                let mut edited = raw.clone();
                edited["artifacts"][target.primary][field] = value;
                assert!(validate(edited, &equal).is_err(), "{field}");
            }
        }
    }

    #[test]
    fn checks_github_only_after_public_source_failure_and_normalizes_final_error() {
        let calls = Cell::new(0);
        let github = async {
            calls.set(calls.get() + 1);
            Ok(Some(UpdateInfo {
                version: "2.1.0".into(),
                name: "测试".into(),
                notes: "测试".into(),
                url: WEBSITE_URL,
            }))
        };
        assert!(tauri::async_runtime::block_on(update_with_fallback(
            future::ready(Ok(None)),
            github,
            |_| panic!("primary succeeded")
        ))
        .unwrap()
        .is_none());
        assert_eq!(calls.get(), 0);

        for failure in [
            NetworkIssue::http(StatusCode::NOT_FOUND),
            NetworkIssue::new(ErrorCode::Timeout),
            NetworkIssue::new(ErrorCode::InvalidData),
        ] {
            let primary = async {
                calls.set(1);
                Err(failure)
            };
            let github = async {
                assert_eq!(calls.get(), 1);
                calls.set(2);
                Err(NetworkIssue::http(StatusCode::TOO_MANY_REQUESTS))
            };
            let result = tauri::async_runtime::block_on(update_with_fallback(primary, github, |issue| {
                assert_eq!(issue, failure);
            }));
            let (message, issue) = result.err().unwrap();
            assert_eq!(message, UPDATE_NETWORK_ERROR);
            assert_eq!(issue.code, ErrorCode::RateLimited);
            assert_eq!(issue.status, Some(429));
            assert_eq!(calls.get(), 2);
        }
    }

    #[test]
    fn parses_only_active_unexpired_announcements_and_filters_links() {
        let now = "2026-12-30T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let raw = json!({
            "schemaVersion": 1, "active": true,
            "announcement": { "id": "notice", "title": "公告", "body": "示例", "level": "warning",
                "url": "https://lumatile.cn", "expiresAt": "2027-01-01T00:00:00Z" }
        });
        assert_eq!(
            parse_announcement(raw.clone(), now).unwrap()["url"],
            "https://lumatile.cn"
        );
        assert_eq!(
            parse_announcement(
                json!({"schemaVersion": 1, "active": false, "announcement": null}),
                now
            ),
            Some(Value::Null)
        );
        for invalid in [
            json!({"schemaVersion": 1, "active": false}),
            json!({"schemaVersion": 1, "active": false, "announcement": {}}),
            json!({"schemaVersion": 1, "active": true, "announcement": null}),
            json!({"schemaVersion": 2, "active": false, "announcement": null}),
        ] {
            assert!(parse_announcement(invalid, now).is_none());
        }
        for (field, value) in [
            ("expiresAt", json!("2026-12-30T00:00:00Z")),
            ("expiresAt", json!("bad")),
            ("title", json!(" ")),
            ("body", Value::Null),
            ("level", json!("error")),
        ] {
            let mut bad = raw.clone();
            bad["announcement"][field] = value;
            assert!(parse_announcement(bad, now).is_none());
        }
        let mut unsafe_url = raw;
        unsafe_url["announcement"]["url"] = json!("https://user:pass@lumatile.cn");
        assert!(parse_announcement(unsafe_url, now).unwrap()["url"].is_null());
    }

    fn stable_build(target: Target) -> BuildInfo {
        let native = if target.platform == "windows" {
            "2.1.0.15"
        } else {
            "15"
        };
        BuildInfo::parse(&json!({
            "schemaVersion": 1, "platform": target.platform, "target": target.id,
            "channel": "stable", "version": "2.1.0", "baseVersion": "2.1.0",
            "buildNumber": 15, "nativeBuildVersion": native, "applicationId": "student.qlu.toolbox",
            "productName": "LumaTile", "dataNamespace": "LumaTile-Stable",
            "updatesEnabled": true, "telemetryEnabled": true,
        }).to_string(), target.id).unwrap()
    }

    #[test]
    fn telemetry_and_feedback_use_public_contracts() {
        for (target, os) in [(MAC, "darwin"), (WINDOWS, "win32")] {
            let build = stable_build(target);
            assert_eq!(
                stats_query(&build, "local-id"),
                [
                    ("client", "desktop"),
                    ("channel", "stable"),
                    ("v", "2.1.0"),
                    ("os", os),
                    ("arch", target.arch),
                    ("id", "local-id"),
                ]
            );
        }
        let receipt = json!({ "id": "sample-id" });
        assert_eq!(
            feedback_receipt(StatusCode::CREATED, receipt.clone()).unwrap(),
            receipt
        );
        assert!(feedback_receipt(StatusCode::OK, receipt).is_err());
        assert_eq!(
            feedback_receipt(
                StatusCode::TOO_MANY_REQUESTS,
                json!({"detail": "请稍后重试"})
            )
            .unwrap_err(),
            "请稍后重试"
        );
    }

    fn http_once(
        status: &str,
        headers: &str,
        body: String,
    ) -> (String, thread::JoinHandle<String>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/config.json", server.local_addr().unwrap());
        let response = format!("HTTP/1.1 {status}\r\nConnection: close\r\n{headers}\r\n{body}");
        let task = thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.is_empty() || line == "\r\n" {
                    break;
                }
                request.push_str(&line);
            }
            let _ = stream.write_all(response.as_bytes());
            request
        });
        (url, task)
    }

    #[test]
    fn github_does_not_treat_malformed_entries_as_a_verified_empty_list() {
        tauri::async_runtime::block_on(async {
            let http = Client::builder().no_proxy().build().unwrap();
            let current = Version::new(2, 1, 0);
            for (body, valid) in [
                (json!([{}]), false),
                (json!([]), true),
                (
                    json!([
                        {"tag_name": "v3.0.0", "draft": true, "prerelease": false},
                        {"tag_name": "v3.0.0-alpha.1", "draft": false, "prerelease": true}
                    ]),
                    true,
                ),
            ] {
                let (url, request) = http_once("200 OK", "", body.to_string());
                let result = github_update(&http, &url, MAC, Channel::Stable, None, &current).await;
                request.join().unwrap();
                assert_eq!(matches!(result, Ok(None)), valid);
            }
        });
    }

    #[test]
    fn only_an_acknowledged_beacon_counts_as_sent() {
        tauri::async_runtime::block_on(async {
            let http = Client::builder().no_proxy().build().unwrap();
            let info = stable_build(MAC);
            for (status, sent) in [
                ("204 No Content", true),
                ("200 OK", false),
                ("503 Unavailable", false),
            ] {
                let (url, request) = http_once(status, "", String::new());
                assert_eq!(request_beacon(&http, &url, &info, "local-id").await, sent);
                request.join().unwrap();
            }
            assert!(!request_beacon(&http, "not a URL", &info, "local-id").await);
        });
    }

    fn config_envelope(revision: u8) -> Value {
        json!({
            "schemaVersion": 1, "channel": "stable", "revision": revision,
            "publishedAt": "2026-12-30T00:00:00Z", "ttlSeconds": 120,
            "modules": { "future": { "schemaVersion": 2 } }
        })
    }

    #[test]
    fn remote_config_cache_honors_ttl_etag_size_and_corruption() {
        tauri::async_runtime::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("remote-config.json");
            let http = Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap();
            let envelope = config_envelope(1);
            let run = |url: String, now, force| {
                let path = &path;
                let http = &http;
                async move { fetch_config(Some(http), &url, path, "stable", force, now).await }
            };

            fs::write(&path, b"{broken").unwrap();
            let unavailable = fetch_config(None, "", &path, "stable", false, 10).await;
            assert!(unavailable.failed && unavailable.value.is_null());
            let (url, request) = http_once("200 OK", "ETag: \"one\"\r\n", envelope.to_string());
            let first = run(url, 10, false).await;
            assert!(!first.failed);
            assert_eq!(first.value, envelope);
            assert!(!request
                .join()
                .unwrap()
                .to_lowercase()
                .contains("if-none-match"));
            assert_eq!(read_config_cache(&path, "stable").unwrap().ttl_seconds, 300);
            assert!(read_config_cache(&path, "alpha").is_none());
            let fresh = run("not a URL".into(), 309, false).await;
            assert!(!fresh.failed);
            assert_eq!(fresh.value, envelope);
            assert_eq!(read_config_cache(&path, "stable").unwrap().fetched_at, 10);

            let (url, request) = http_once("304 Not Modified", "", String::new());
            let revalidated = run(url, 310, false).await;
            assert!(!revalidated.failed);
            assert_eq!(revalidated.value, envelope);
            assert!(request
                .join()
                .unwrap()
                .to_lowercase()
                .contains("if-none-match: \"one\""));
            assert_eq!(read_config_cache(&path, "stable").unwrap().fetched_at, 310);

            let (url, request) = http_once("200 OK", "", "x".repeat(MAX_CONFIG_BYTES + 1));
            let oversized = run(url, 311, true).await;
            assert!(oversized.failed);
            assert_eq!(oversized.issue.unwrap().code, ErrorCode::InvalidResponse);
            assert_eq!(oversized.value, envelope);
            request.join().unwrap();
            assert_eq!(read_config_cache(&path, "stable").unwrap().fetched_at, 310);

            let (url, request) = http_once("200 OK", "", json!({"schemaVersion": 2}).to_string());
            let invalid = run(url, 312, true).await;
            assert!(invalid.failed);
            assert_eq!(invalid.issue.unwrap().code, ErrorCode::InvalidData);
            assert_eq!(invalid.value, envelope);
            request.join().unwrap();
            for (status, body, issue) in [
                ("503 Service Unavailable", "", NetworkIssue::http(StatusCode::SERVICE_UNAVAILABLE)),
                ("200 OK", "{", NetworkIssue::new(ErrorCode::ParseFailed)),
            ] {
                let (url, request) = http_once(status, "", body.into());
                let rejected = run(url, 313, true).await;
                request.join().unwrap();
                assert_eq!(rejected.issue, Some(issue));
                assert_eq!(serde_json::to_value(rejected).unwrap(), json!({"failed":true,"value":envelope}));
            }
            let offline = fetch_remote_config(&stable_build(MAC), dir.path(), false, true).await;
            assert!(!offline.failed);
            assert_eq!(offline.value, envelope);
            assert_eq!(
                read_config_cache(&path, "stable").unwrap().envelope,
                envelope
            );
        });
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
