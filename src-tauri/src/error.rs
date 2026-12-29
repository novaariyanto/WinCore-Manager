//! Unified error type. Every backend command returns `AppResult<T>`; the error is
//! serialized to the frontend as `{ code, message, detail? }` so the UI can show the
//! real reason (access denied, protected, elevation required, ...) instead of hiding it.

use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Access denied: {0}")]
    AccessDenied(String),
    #[error("Target is protected by WinCore Core Protection: {0}")]
    Protected(String),
    #[error("Administrator permission is required: {0}")]
    ElevationRequired(String),
    #[error("Process identity mismatch (PID reused or process exited): {0}")]
    IdentityMismatch(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error("Operation requires explicit confirmation: {0}")]
    ConfirmationRequired(String),
    #[error("Conflict detected: {0}")]
    Conflict(String),
    #[error("Unsupported on this system: {0}")]
    Unsupported(String),
    #[error("Timed out: {0}")]
    Timeout(String),
    #[error("Windows API error {code:#010x}: {message}")]
    Win32 { code: u32, message: String },
    #[error("Database error: {0}")]
    Database(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("{0}")]
    Other(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::AccessDenied(_) => "ACCESS_DENIED",
            AppError::Protected(_) => "PROTECTED",
            AppError::ElevationRequired(_) => "ELEVATION_REQUIRED",
            AppError::IdentityMismatch(_) => "IDENTITY_MISMATCH",
            AppError::NotFound(_) => "NOT_FOUND",
            AppError::InvalidInput(_) => "INVALID_INPUT",
            AppError::ConfirmationRequired(_) => "CONFIRMATION_REQUIRED",
            AppError::Conflict(_) => "CONFLICT",
            AppError::Unsupported(_) => "UNSUPPORTED",
            AppError::Timeout(_) => "TIMEOUT",
            AppError::Win32 { .. } => "WIN32",
            AppError::Database(_) => "DATABASE",
            AppError::Io(_) => "IO",
            AppError::Other(_) => "OTHER",
        }
    }

    pub fn win32_code(&self) -> Option<u32> {
        match self {
            AppError::Win32 { code, .. } => Some(*code),
            _ => None,
        }
    }

    pub fn invalid(msg: impl Into<String>) -> Self {
        AppError::InvalidInput(msg.into())
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[derive(Serialize)]
struct WireError<'a> {
    code: &'a str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    win32: Option<u32>,
}

impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        WireError { code: self.code(), message: self.to_string(), win32: self.win32_code() }.serialize(s)
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        AppError::Database(e.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            AppError::AccessDenied(e.to_string())
        } else {
            AppError::Io(e.to_string())
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::InvalidInput(format!("JSON: {e}"))
    }
}

impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        AppError::Other(format!("{e:#}"))
    }
}

impl From<tauri::Error> for AppError {
    fn from(e: tauri::Error) -> Self {
        AppError::Other(e.to_string())
    }
}

#[cfg(windows)]
impl From<windows::core::Error> for AppError {
    fn from(e: windows::core::Error) -> Self {
        let hr = e.code().0 as u32;
        // HRESULT_FROM_WIN32(ERROR_ACCESS_DENIED) = 0x80070005
        let message = e.message().to_string();
        match hr {
            0x8007_0005 => AppError::AccessDenied(message),
            0x8007_0057 => AppError::InvalidInput(message),
            0x8007_0490 => AppError::NotFound(message),
            _ => AppError::Win32 { code: hr, message },
        }
    }
}
