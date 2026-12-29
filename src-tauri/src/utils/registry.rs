//! Thin, typed wrapper over the Win32 Registry API (RegOpenKeyExW, RegQueryValueExW, ...).

use crate::error::{AppError, AppResult};
use crate::utils::win::{from_wide, to_wide};
use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Hive {
    #[serde(rename = "HKCU")]
    CurrentUser,
    #[serde(rename = "HKLM")]
    LocalMachine,
}

impl Hive {
    fn hkey(self) -> HKEY {
        match self {
            Hive::CurrentUser => HKEY_CURRENT_USER,
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Hive::CurrentUser => "HKCU",
            Hive::LocalMachine => "HKLM",
        }
    }
}

/// Registry value with its original type, so it can be restored byte-for-byte.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegValue {
    pub kind: u32,
    pub data: Vec<u8>,
}

impl RegValue {
    pub fn as_string(&self) -> Option<String> {
        if self.kind == REG_SZ.0 || self.kind == REG_EXPAND_SZ.0 {
            let words: Vec<u16> = self.data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            Some(from_wide(&words))
        } else {
            None
        }
    }
    pub fn as_u32(&self) -> Option<u32> {
        if self.kind == REG_DWORD.0 && self.data.len() >= 4 {
            Some(u32::from_le_bytes([self.data[0], self.data[1], self.data[2], self.data[3]]))
        } else {
            None
        }
    }
    pub fn string(kind: REG_VALUE_TYPE, s: &str) -> Self {
        let data = to_wide(s).iter().flat_map(|w| w.to_le_bytes()).collect();
        RegValue { kind: kind.0, data }
    }
}

pub struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn check(code: WIN32_ERROR, ctx: &str) -> AppResult<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else if code.0 == 5 {
        Err(AppError::AccessDenied(format!("registry: {ctx}")))
    } else if code == ERROR_FILE_NOT_FOUND {
        Err(AppError::NotFound(format!("registry: {ctx}")))
    } else {
        Err(AppError::Win32 { code: code.0, message: format!("registry: {ctx}") })
    }
}

impl RegKey {
    pub fn open(hive: Hive, path: &str, write: bool) -> AppResult<RegKey> {
        Self::open_flags(hive, path, if write { KEY_READ | KEY_SET_VALUE } else { KEY_READ })
    }

    pub fn open_flags(hive: Hive, path: &str, access: REG_SAM_FLAGS) -> AppResult<RegKey> {
        let wpath = to_wide(path);
        let mut key = HKEY::default();
        let r = unsafe { RegOpenKeyExW(hive.hkey(), PCWSTR(wpath.as_ptr()), Some(0), access, &mut key) };
        check(r, &format!("{}\\{path}", hive.label()))?;
        Ok(RegKey(key))
    }

    pub fn create(hive: Hive, path: &str) -> AppResult<RegKey> {
        let wpath = to_wide(path);
        let mut key = HKEY::default();
        let r = unsafe {
            RegCreateKeyExW(hive.hkey(), PCWSTR(wpath.as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE, None, &mut key, None)
        };
        check(r, &format!("create {}\\{path}", hive.label()))?;
        Ok(RegKey(key))
    }

    pub fn get(&self, name: &str) -> AppResult<Option<RegValue>> {
        let wname = to_wide(name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut size = 0u32;
        let r = unsafe { RegQueryValueExW(self.0, PCWSTR(wname.as_ptr()), None, Some(&mut kind), None, Some(&mut size)) };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(r, name)?;
        let mut data = vec![0u8; size as usize];
        loop {
            let r = unsafe { RegQueryValueExW(self.0, PCWSTR(wname.as_ptr()), None, Some(&mut kind), Some(data.as_mut_ptr()), Some(&mut size)) };
            if r == ERROR_MORE_DATA {
                data.resize(size as usize, 0);
                continue;
            }
            check(r, name)?;
            data.truncate(size as usize);
            return Ok(Some(RegValue { kind: kind.0, data }));
        }
    }

    pub fn get_string(&self, name: &str) -> Option<String> {
        self.get(name).ok().flatten().and_then(|v| v.as_string())
    }

    pub fn get_u32(&self, name: &str) -> Option<u32> {
        self.get(name).ok().flatten().and_then(|v| v.as_u32())
    }

    pub fn set(&self, name: &str, value: &RegValue) -> AppResult<()> {
        let wname = to_wide(name);
        let r = unsafe { RegSetValueExW(self.0, PCWSTR(wname.as_ptr()), None, REG_VALUE_TYPE(value.kind), Some(&value.data)) };
        check(r, &format!("set {name}"))
    }

    pub fn delete_value(&self, name: &str) -> AppResult<()> {
        let wname = to_wide(name);
        let r = unsafe { RegDeleteValueW(self.0, PCWSTR(wname.as_ptr())) };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(r, &format!("delete {name}"))
    }

    /// Enumerates (name, value) pairs.
    pub fn values(&self) -> AppResult<Vec<(String, RegValue)>> {
        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut name = vec![0u16; 16384];
            let mut name_len = name.len() as u32;
            let mut kind = 0u32;
            let mut data = vec![0u8; 4096];
            let mut data_len = data.len() as u32;
            let r = unsafe {
                RegEnumValueW(
                    self.0,
                    index,
                    Some(windows::core::PWSTR(name.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut kind),
                    Some(data.as_mut_ptr()),
                    Some(&mut data_len),
                )
            };
            if r == ERROR_NO_MORE_ITEMS {
                break;
            }
            if r == ERROR_MORE_DATA {
                // value data larger than buffer: query by name
                let n = String::from_utf16_lossy(&name[..name_len as usize]);
                if let Ok(Some(v)) = self.get(&n) {
                    out.push((n, v));
                }
                index += 1;
                continue;
            }
            check(r, "enum values")?;
            data.truncate(data_len as usize);
            out.push((String::from_utf16_lossy(&name[..name_len as usize]), RegValue { kind, data }));
            index += 1;
        }
        Ok(out)
    }

    pub fn subkeys(&self) -> AppResult<Vec<String>> {
        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut name = vec![0u16; 512];
            let mut len = name.len() as u32;
            let r = unsafe { RegEnumKeyExW(self.0, index, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) };
            if r == ERROR_NO_MORE_ITEMS {
                break;
            }
            check(r, "enum keys")?;
            out.push(String::from_utf16_lossy(&name[..len as usize]));
            index += 1;
        }
        Ok(out)
    }
}

pub fn read_string(hive: Hive, path: &str, name: &str) -> Option<String> {
    RegKey::open(hive, path, false).ok()?.get_string(name)
}

pub fn read_u32(hive: Hive, path: &str, name: &str) -> Option<u32> {
    RegKey::open(hive, path, false).ok()?.get_u32(name)
}
