//! Optional Windows System Restore point (SRSetRestorePointW). Requires administrator rights
//! and System Protection enabled on the system drive; runs through the elevated helper.

use crate::error::{AppError, AppResult};
use windows::Win32::System::Restore::{SRSetRestorePointW, APPLICATION_INSTALL, BEGIN_SYSTEM_CHANGE, END_SYSTEM_CHANGE, RESTOREPOINTINFOW, STATEMGRSTATUS};

pub fn create_local(description: &str) -> AppResult<i64> {
    let mut info = RESTOREPOINTINFOW { dwEventType: BEGIN_SYSTEM_CHANGE, dwRestorePtType: APPLICATION_INSTALL, llSequenceNumber: 0, szDescription: [0; 256] };
    for (i, c) in description.encode_utf16().take(255).enumerate() {
        info.szDescription[i] = c;
    }
    let mut status = STATEMGRSTATUS::default();
    let ok = unsafe { SRSetRestorePointW(&info, &mut status) };
    if !ok.as_bool() {
        return Err(match status.nStatus.0 {
            1058 => AppError::Unsupported("System Restore is disabled (enable System Protection for the system drive)".into()),
            5 => AppError::ElevationRequired("creating a restore point requires administrator rights".into()),
            c => AppError::Win32 { code: c, message: "SRSetRestorePointW".into() },
        });
    }
    let seq = status.llSequenceNumber;
    let end = RESTOREPOINTINFOW { dwEventType: END_SYSTEM_CHANGE, dwRestorePtType: APPLICATION_INSTALL, llSequenceNumber: seq, szDescription: [0; 256] };
    let mut st2 = STATEMGRSTATUS::default();
    unsafe {
        let _ = SRSetRestorePointW(&end, &mut st2);
    }
    Ok(seq)
}

pub fn create(description: &str) -> AppResult<i64> {
    if crate::utils::win::is_elevated() {
        return create_local(description);
    }
    let out = crate::security::run_privileged(vec![crate::ipc::PrivilegedOp::CreateRestorePoint { description: description.to_string() }])?;
    match out.into_iter().next() {
        Some(o) if o.success => Ok(o.message.rsplit(' ').next().and_then(|s| s.trim_end_matches(')').parse().ok()).unwrap_or(0)),
        Some(o) => Err(AppError::Other(o.message)),
        None => Err(AppError::Other("no result".into())),
    }
}
