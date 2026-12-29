//! Windows power schemes via the documented PowrProf API.

use crate::error::{AppError, AppResult};
use crate::utils::win::LocalBox;
use windows::core::GUID;
use windows::Win32::System::Power::{PowerGetActiveScheme, PowerSetActiveScheme};

pub const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
pub const POWER_SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";
pub const HIGH_PERFORMANCE: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

fn guid_str(g: &GUID) -> String {
    format!("{g:?}").to_lowercase()
}

pub fn parse_guid(s: &str) -> AppResult<GUID> {
    let s = s.trim().trim_matches(|c| c == '{' || c == '}');
    if s.len() != 36 || !s.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(AppError::invalid("invalid power scheme GUID"));
    }
    u128::from_str_radix(&s.replace('-', ""), 16).map(GUID::from_u128).map_err(|_| AppError::invalid("invalid power scheme GUID"))
}

pub fn alias(name: &str) -> Option<&'static str> {
    match name {
        "balanced" => Some(BALANCED),
        "power_saver" | "saver" => Some(POWER_SAVER),
        "high_performance" | "high" => Some(HIGH_PERFORMANCE),
        _ => None,
    }
}

pub fn active_scheme() -> AppResult<String> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        let r = PowerGetActiveScheme(None, &mut p);
        if r.0 != 0 || p.is_null() {
            return Err(AppError::Win32 { code: r.0, message: "PowerGetActiveScheme".into() });
        }
        let _free = LocalBox(p as *mut _);
        Ok(guid_str(&*p))
    }
}

pub fn set_scheme(guid: &str) -> AppResult<()> {
    let g = parse_guid(alias(guid).unwrap_or(guid))?;
    let r = unsafe { PowerSetActiveScheme(None, Some(&g)) };
    match r.0 {
        0 => Ok(()),
        2 | 1168 => Err(AppError::Unsupported("this power plan is not available on this system (Modern Standby devices only expose Balanced)".into())),
        5 => Err(AppError::ElevationRequired("changing the power plan is restricted by policy".into())),
        c => Err(AppError::Win32 { code: c, message: "PowerSetActiveScheme".into() }),
    }
}

pub fn scheme_name(guid: &str) -> &'static str {
    match guid {
        BALANCED => "Balanced",
        POWER_SAVER => "Power saver",
        HIGH_PERFORMANCE => "High performance",
        _ => "Custom",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_active_scheme_and_roundtrip_set() {
        let g = active_scheme().unwrap();
        assert_eq!(g.len(), 36);
        // Setting the already-active scheme is a no-op change and safe to test.
        set_scheme(&g).unwrap();
        assert_eq!(active_scheme().unwrap(), g);
        assert!(parse_guid("nope").is_err());
    }
}
