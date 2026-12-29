//! Shared data transfer objects between backend modules and the frontend.

use serde::{Deserialize, Serialize};

/// Application category (what kind of process this is).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AppCategory {
    Foreground,
    Background,
    System,
    Service,
    Driver,
    User,
    Security,
    Updater,
    Unknown,
}

/// Safety class determined by the classification engine.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SafetyClass {
    Protected,
    Essential,
    Optional,
    ResourceIntensive,
    Unknown,
}

impl SafetyClass {
    pub fn parse(s: &str) -> SafetyClass {
        match s {
            "protected" => SafetyClass::Protected,
            "essential" => SafetyClass::Essential,
            "optional" => SafetyClass::Optional,
            "resource_intensive" => SafetyClass::ResourceIntensive,
            _ => SafetyClass::Unknown,
        }
    }
}

impl AppCategory {
    pub fn parse(s: &str) -> AppCategory {
        match s {
            "foreground" => AppCategory::Foreground,
            "background" => AppCategory::Background,
            "system" => AppCategory::System,
            "service" => AppCategory::Service,
            "driver" => AppCategory::Driver,
            "user" => AppCategory::User,
            "security" => AppCategory::Security,
            "updater" => AppCategory::Updater,
            _ => AppCategory::Unknown,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SignatureState {
    Unchecked,
    Signed,
    Unsigned,
    Invalid,
    Untrusted,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureInfo {
    pub state: SignatureState,
    pub signer: Option<String>,
    pub catalog_signed: bool,
    pub detail: Option<String>,
}

impl SignatureInfo {
    pub fn unchecked() -> Self {
        SignatureInfo { state: SignatureState::Unchecked, signer: None, catalog_signed: false, detail: None }
    }
    pub fn is_microsoft(&self) -> bool {
        self.state == SignatureState::Signed && self.signer.as_deref().map(|s| s.to_lowercase().starts_with("microsoft")).unwrap_or(false)
    }
}

/// Stable identity used to guard against PID reuse: PID + creation time + image path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessRef {
    pub pid: u32,
    /// FILETIME of creation as decimal string (exceeds JS safe integer range).
    pub create_time: String,
    pub exe_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    pub category: AppCategory,
    pub safety: SafetyClass,
    pub protected: bool,
    pub reasons: Vec<String>,
    pub recommendation: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe_path: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub user: Option<String>,
    pub session_id: Option<u32>,
    /// CPU usage normalized to total machine capacity (0..100).
    pub cpu: f32,
    pub working_set: u64,
    pub private_bytes: Option<u64>,
    pub disk_read_bps: u64,
    pub disk_write_bps: u64,
    pub threads: u32,
    pub handles: Option<u32>,
    pub start_time: Option<i64>,
    pub create_time: String,
    pub priority: Option<String>,
    pub architecture: Option<String>,
    pub signature: SignatureInfo,
    pub classification: Classification,
    pub status: String,
    pub has_window: bool,
    pub is_foreground: bool,
    pub services: Vec<String>,
    pub whitelisted: bool,
    pub accessible: bool,
}

impl ProcessInfo {
    pub fn to_ref(&self) -> ProcessRef {
        ProcessRef { pid: self.pid, create_time: self.create_time.clone(), exe_path: self.exe_path.clone() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionOutcome {
    pub target: String,
    pub success: bool,
    pub code: Option<String>,
    pub message: String,
}

impl ActionOutcome {
    pub fn ok(target: impl Into<String>, message: impl Into<String>) -> Self {
        ActionOutcome { target: target.into(), success: true, code: None, message: message.into() }
    }
    pub fn err(target: impl Into<String>, e: &crate::error::AppError) -> Self {
        ActionOutcome { target: target.into(), success: false, code: Some(e.code().into()), message: e.to_string() }
    }
}
