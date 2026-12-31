use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! wire_enum {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    };
}

wire_enum!(Level {
    Debug,
    Info,
    Warn,
    Error
});
wire_enum!(Module {
    App,
    Session,
    Schedule,
    Grades,
    Credits,
    Gpa,
    Update,
    Config,
    Widget,
    Runtime
});
wire_enum!(Outcome {
    Started,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
    Retry,
    Fallback,
    Partial,
    Exception
});
wire_enum!(Stage {
    Startup,
    Authentication,
    Renewal,
    Query,
    Navigate,
    Collect,
    Parse,
    Preview,
    Save,
    Export,
    Share,
    Calculate,
    Check,
    Download,
    Apply,
    Refresh,
    Render,
});
wire_enum!(ErrorCode {
    NetworkUnavailable,
    Timeout,
    HttpError,
    SessionExpired,
    RateLimited,
    PermissionDenied,
    InvalidResponse,
    EmptyResult,
    ParseFailed,
    StorageFull,
    ReadFailed,
    WriteFailed,
    InvalidData,
    UnsupportedVersion,
    IntegrityFailed,
    Unexpected,
});
wire_enum!(Channel { Api, Webview });
wire_enum!(Platform {
    Windows,
    Macos,
    Android
});
wire_enum!(ReleaseChannel {
    Debug,
    Alpha,
    Stable
});
wire_enum!(Runtime {
    Vue,
    Promise,
    Worker,
    Native
});

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Environment {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<Platform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<ReleaseChannel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub trace_id: String,
    pub module: Module,
    pub level: Level,
    pub event: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<Channel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_count: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<Environment>,
}

impl Record {
    pub fn new(trace_id: impl Into<String>, module: Module, stage: impl Into<Option<Stage>>, event: Outcome) -> Self {
        let level = match event {
            Outcome::Failed | Outcome::Exception => Level::Error,
            Outcome::Interrupted | Outcome::Retry | Outcome::Fallback | Outcome::Partial => {
                Level::Warn
            }
            _ => Level::Info,
        };
        Self {
            trace_id: trace_id.into(),
            module,
            level,
            event,
            stage: stage.into(),
            error_code: None,
            channel: None,
            http_status: None,
            duration_ms: None,
            retry_count: None,
            environment: None,
        }
    }

    pub fn valid(&self) -> bool {
        uuid_v4(&self.trace_id)
            && self
                .http_status
                .is_none_or(|code| (100..=599).contains(&code) || matches!(code, 901 | 904))
            && self.duration_ms.is_none_or(|value| value <= 86_400_000)
            && self.retry_count.is_none_or(|value| value <= 20)
    }
}

pub fn uuid_v4(value: &str) -> bool {
    Uuid::parse_str(value).is_ok_and(|uuid| {
        uuid.get_version_num() == 4
            && uuid.get_variant() == uuid::Variant::RFC4122
            && uuid.hyphenated().to_string() == value
    })
}
