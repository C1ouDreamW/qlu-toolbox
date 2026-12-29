use semver::Version;
use serde::Deserialize;
use std::{env, io, path::PathBuf};

pub const PREPARED_BUILD: &str = include_str!(concat!(env!("OUT_DIR"), "/build-info.json"));
pub const MIGRATION_POLICY: &str = include_str!("../../../../config/release-migration.json");
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Debug,
    Alpha,
    Stable,
}

impl Channel {
    fn identity(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Debug => (
                "student.qlu.toolbox.debug",
                "LumaTile Debug",
                "LumaTile-Debug",
            ),
            Self::Alpha => (
                "student.qlu.toolbox.alpha",
                "LumaTile Alpha",
                "LumaTile-Alpha",
            ),
            Self::Stable => ("student.qlu.toolbox", "LumaTile", "LumaTile-Stable"),
        }
    }
}

pub fn channel_version(input: &str, channel: Channel) -> Result<Version, &'static str> {
    let version = Version::parse(input).map_err(|_| "应用版本无效")?;
    let prerelease = version.pre.as_str();
    let valid = match channel {
        Channel::Stable => prerelease.is_empty(),
        Channel::Alpha | Channel::Debug => {
            let prefix = if channel == Channel::Alpha {
                "alpha."
            } else {
                "debug."
            };
            prerelease
                .strip_prefix(prefix)
                .and_then(|value| value.parse::<u64>().ok())
                .is_some_and(|sequence| {
                    sequence <= MAX_SAFE_INTEGER && (sequence != 0 || channel == Channel::Debug)
                })
                && prerelease
                    .as_bytes()
                    .iter()
                    .skip(prefix.len())
                    .all(u8::is_ascii_digit)
        }
    };
    if !valid
        || !version.build.is_empty()
        || [version.major, version.minor, version.patch]
            .into_iter()
            .any(|v| v > MAX_SAFE_INTEGER)
    {
        return Err("应用版本与构建渠道不匹配");
    }
    Ok(version)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    schema_version: u8,
    pub platform: String,
    pub target: String,
    pub channel: Channel,
    pub version: String,
    base_version: String,
    build_number: u16,
    native_build_version: String,
    pub application_id: String,
    pub product_name: String,
    pub data_namespace: String,
    pub updates_enabled: bool,
    pub telemetry_enabled: bool,
    commit: Option<String>,
}

impl BuildInfo {
    pub fn parse(input: &str, target: &str) -> Result<Self, &'static str> {
        let info: Self = serde_json::from_str(input).map_err(|_| "请先准备桌面构建元数据")?;
        let (platform, max_build_number) = match target {
            "windows-x64" => ("windows", u16::MAX),
            "macos-arm64" => ("macos", 9999),
            _ => return Err("当前平台或架构不受支持"),
        };
        let version = channel_version(&info.version, info.channel)?;
        let base = format!("{}.{}.{}", version.major, version.minor, version.patch);
        let (application, product, namespace) = info.channel.identity();
        let native_version = if platform == "windows" {
            if [version.major, version.minor, version.patch]
                .into_iter()
                .any(|v| v > u16::MAX.into())
            {
                return Err("Windows 原生版本超出范围");
            }
            format!("{base}.{}", info.build_number)
        } else {
            info.build_number.to_string()
        };
        if info.schema_version != 1
            || info.platform != platform
            || info.target != target
            || info.base_version != base
            || info.application_id != application
            || info.product_name != product
            || info.data_namespace != namespace
            || info.native_build_version != native_version
            || !(1..=max_build_number).contains(&info.build_number)
            || info.updates_enabled != (info.channel != Channel::Debug)
            || info.telemetry_enabled != (info.channel == Channel::Stable)
            || info
                .commit
                .as_deref()
                .is_some_and(|commit| !is_lower_hex(commit, 40))
        {
            return Err("构建元数据与当前平台、渠道或版本不一致");
        }
        Ok(info)
    }

    pub fn load() -> Result<Self, &'static str> {
        let target = match (env::consts::OS, env::consts::ARCH) {
            ("windows", "x86_64") => "windows-x64",
            ("macos", "aarch64") => "macos-arm64",
            _ => return Err("请使用原生 Windows x64 或 macOS arm64 构建"),
        };
        Self::parse(PREPARED_BUILD, target)
    }

    pub fn bundle_version(&self) -> String {
        if self.platform == "windows" {
            format!("{}+{}", self.version, self.build_number)
        } else {
            self.version.clone()
        }
    }
}

pub fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub profile_dir: PathBuf,
}

impl AppPaths {
    pub fn discover(identity: &BuildInfo) -> io::Result<Self> {
        let home = dirs::home_dir().ok_or_else(|| io::Error::other("无法定位用户目录"))?;
        let (config, data) = if identity.platform == "windows" {
            let app_data = home.join("AppData");
            (
                env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| app_data.join("Roaming")),
                env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| app_data.join("Local")),
            )
        } else {
            let root = home.join("Library").join("Application Support");
            (root.clone(), root)
        };
        Ok(Self::from_roots(config, data, &identity.data_namespace))
    }

    pub(crate) fn from_roots(config: PathBuf, data: PathBuf, namespace: &str) -> Self {
        let data_dir = data.join(namespace);
        Self {
            config_dir: config.join(namespace),
            log_dir: data_dir.join("logs"),
            profile_dir: data_dir.join("profiles"),
            data_dir,
        }
    }

    pub(crate) fn clone_paths(&self) -> Self {
        Self {
            config_dir: self.config_dir.clone(),
            data_dir: self.data_dir.clone(),
            log_dir: self.log_dir.clone(),
            profile_dir: self.profile_dir.clone(),
        }
    }
}

pub fn bridge_version(input: &str) -> Result<Option<String>, &'static str> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct MigrationPolicy {
        schema_version: u8,
        bridge_version: serde_json::Value,
        #[serde(rename = "independentPublishingEnabled")]
        _independent_publishing_enabled: Option<bool>,
        #[serde(rename = "stablePublishingEnabled")]
        _stable_publishing_enabled: Option<bool>,
        #[serde(rename = "alphaPublishingEnabled")]
        _alpha_publishing_enabled: Option<bool>,
        android_alpha_signing_sha256: Option<String>,
    }
    let policy: MigrationPolicy = serde_json::from_str(input).map_err(|_| "发布迁移策略无效")?;
    if policy.schema_version != 1
        || policy
            .android_alpha_signing_sha256
            .as_deref()
            .is_some_and(|s| !is_lower_hex(s, 64))
    {
        return Err("发布迁移策略无效");
    }
    match policy.bridge_version {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(value) => {
            channel_version(&value, Channel::Stable)?;
            Ok(Some(value))
        }
        _ => Err("发布迁移策略无效"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_all_channel_namespaces_and_native_counters() {
        for (channel, version, id, product, namespace) in [
            (
                "stable",
                "2.0.4",
                "student.qlu.toolbox",
                "LumaTile",
                "LumaTile-Stable",
            ),
            (
                "alpha",
                "2.0.5-alpha.2",
                "student.qlu.toolbox.alpha",
                "LumaTile Alpha",
                "LumaTile-Alpha",
            ),
            (
                "debug",
                "2.0.5-debug.0",
                "student.qlu.toolbox.debug",
                "LumaTile Debug",
                "LumaTile-Debug",
            ),
        ] {
            let mut info = json!({
                "schemaVersion": 1, "platform": "macos", "target": "macos-arm64",
                "channel": channel, "version": version, "baseVersion": version.split('-').next().unwrap(),
                "buildNumber": 2, "nativeBuildVersion": "2", "applicationId": id, "productName": product,
                "dataNamespace": namespace, "updatesEnabled": channel != "debug",
                "telemetryEnabled": channel == "stable", "commit": null,
            });
            assert_eq!(
                BuildInfo::parse(&info.to_string(), "macos-arm64")
                    .unwrap()
                    .data_namespace,
                namespace
            );
            assert!(BuildInfo::parse(&info.to_string(), "windows-x64").is_err());
            info["platform"] = json!("windows");
            info["target"] = json!("windows-x64");
            info["nativeBuildVersion"] =
                json!(format!("{}.2", info["baseVersion"].as_str().unwrap()));
            assert_eq!(
                BuildInfo::parse(&info.to_string(), "windows-x64")
                    .unwrap()
                    .bundle_version(),
                format!("{version}+2")
            );
            info["dataNamespace"] = json!("bad");
            assert!(BuildInfo::parse(&info.to_string(), "windows-x64").is_err());
            info["dataNamespace"] = json!("QLUToolbox");
            assert!(BuildInfo::parse(&info.to_string(), "windows-x64").is_err());
        }
    }

    #[test]
    fn requires_a_valid_migration_policy() {
        assert_eq!(bridge_version(MIGRATION_POLICY).unwrap(), None);
        assert!(bridge_version(r#"{"schemaVersion":1}"#).is_err());
        assert!(bridge_version(r#"{"schemaVersion":1,"bridgeVersion":"2.0.5-alpha.1"}"#).is_err());
    }
}
