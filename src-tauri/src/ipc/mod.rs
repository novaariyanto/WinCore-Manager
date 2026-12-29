//! Typed protocol between the standard-user UI process and the one-shot elevated helper.
//!
//! The helper accepts only these operations (an allowlist encoded as a Rust enum); there is
//! no variant carrying a command line, script or arbitrary path to execute.

use crate::models::ProcessRef;
use crate::service_manager::StartType;
use crate::startup_manager::StartupState;
use serde::{Deserialize, Serialize};

pub const PROTOCOL: &str = "wincore-helper/1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PrivilegedOp {
    ServiceStart { name: String },
    ServiceStop { name: String, with_dependents: bool },
    ServicePause { name: String },
    ServiceResume { name: String },
    ServiceSetStartType { name: String, start_type: StartType },
    StartupSetEnabled { id: String, enabled: bool, backup: Option<StartupState> },
    StartupRestore { id: String, state: StartupState },
    TaskSetEnabled { path: String, enabled: bool },
    TaskRun { path: String },
    ProcessTerminate { process: ProcessRef, acknowledged: bool },
    ProcessSetPriority { process: ProcessRef, priority: String, acknowledged: bool },
    CreateRestorePoint { description: String },
    /// Storage Optimizer: delete files the user's token could not, inside allow-listed
    /// Windows temporary / diagnostic folders only. Each file is re-validated (identity,
    /// scope, protection rules) inside the helper.
    StorageDeleteFiles { files: Vec<StorageFile>, roots: Vec<String> },
    /// Storage Optimizer: an official Windows cleanup mechanism (fixed command, no arguments
    /// from the UI).
    StorageOfficialCleanup { kind: OfficialCleanup },
    /// Storage Optimizer: Optimize Drives / chkdsk on a validated local drive letter.
    StorageDriveOp { drive: String, operation: crate::storage::optimize::OpKind },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageFile {
    pub path: String,
    pub size: u64,
    pub modified: i64,
    pub created: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OfficialCleanup {
    DeliveryOptimization,
    ComponentStore,
}

impl PrivilegedOp {
    /// Operations that may legitimately run for a long time (DISM, defrag, chkdsk).
    pub fn is_long_running(&self) -> bool {
        matches!(self, PrivilegedOp::StorageOfficialCleanup { .. } | PrivilegedOp::StorageDriveOp { .. } | PrivilegedOp::StorageDeleteFiles { .. })
    }
    pub fn target(&self) -> String {
        match self {
            PrivilegedOp::ServiceStart { name }
            | PrivilegedOp::ServiceStop { name, .. }
            | PrivilegedOp::ServicePause { name }
            | PrivilegedOp::ServiceResume { name }
            | PrivilegedOp::ServiceSetStartType { name, .. } => name.clone(),
            PrivilegedOp::StartupSetEnabled { id, .. } | PrivilegedOp::StartupRestore { id, .. } => id.clone(),
            PrivilegedOp::TaskSetEnabled { path, .. } | PrivilegedOp::TaskRun { path } => path.clone(),
            PrivilegedOp::ProcessTerminate { process, .. } | PrivilegedOp::ProcessSetPriority { process, .. } => {
                format!("pid {}", process.pid)
            }
            PrivilegedOp::CreateRestorePoint { .. } => "System Restore".into(),
            PrivilegedOp::StorageDeleteFiles { files, .. } => format!("{} files", files.len()),
            PrivilegedOp::StorageOfficialCleanup { kind } => format!("{kind:?}"),
            PrivilegedOp::StorageDriveOp { drive, operation } => format!("{} {drive}", operation.as_str()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelperRequest {
    pub protocol: String,
    pub nonce: String,
    pub parent_pid: u32,
    pub ops: Vec<PrivilegedOp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelperResult {
    pub protocol: String,
    pub nonce: String,
    pub outcomes: Vec<crate::models::ActionOutcome>,
}
