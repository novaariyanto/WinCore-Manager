//! Authenticode verification via WinVerifyTrust (embedded signatures) with catalog fallback
//! (CryptCATAdmin*), which is how most in-box Windows binaries are signed. Results are cached
//! per (path, size, mtime) so signatures are never re-verified on every refresh.

use crate::models::{SignatureInfo, SignatureState};
use crate::utils::normalize_path;
use crate::utils::win::{to_wide, OwnedHandle};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::OnceLock;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{GENERIC_READ, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Cryptography::Catalog::*;
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::*;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};

type Key = (String, u64, i64);

fn cache() -> &'static Mutex<HashMap<Key, SignatureInfo>> {
    static C: OnceLock<Mutex<HashMap<Key, SignatureInfo>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key_for(path: &str) -> Option<Key> {
    let md = std::fs::metadata(path).ok()?;
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    Some((normalize_path(path), md.len(), mtime))
}

pub fn cached(path: &str) -> Option<SignatureInfo> {
    let k = key_for(path)?;
    cache().lock().get(&k).cloned()
}

/// Verifies (or returns the cached verification of) a file.
pub fn verify(path: &str) -> SignatureInfo {
    let Some(k) = key_for(path) else {
        return SignatureInfo { state: SignatureState::Unavailable, signer: None, catalog_signed: false, detail: Some("file not accessible".into()) };
    };
    if let Some(v) = cache().lock().get(&k) {
        return v.clone();
    }
    let info = verify_uncached(path);
    let mut c = cache().lock();
    if c.len() > 4096 {
        c.clear();
    }
    c.insert(k, info.clone());
    info
}

fn verify_uncached(path: &str) -> SignatureInfo {
    let wpath = to_wide(path);
    let (code, signer) = unsafe { verify_embedded(&wpath) };
    match code as u32 {
        0 => SignatureInfo { state: SignatureState::Signed, signer, catalog_signed: false, detail: None },
        // TRUST_E_NOSIGNATURE, TRUST_E_SUBJECT_FORM_UNKNOWN, TRUST_E_PROVIDER_UNKNOWN
        0x800B_0100 | 0x800B_0003 | 0x800B_0001 => match unsafe { verify_catalog(&wpath) } {
            Some((0, signer)) => SignatureInfo { state: SignatureState::Signed, signer, catalog_signed: true, detail: None },
            Some((c, _)) => SignatureInfo {
                state: SignatureState::Invalid,
                signer: None,
                catalog_signed: true,
                detail: Some(format!("catalog verification failed ({:#010x})", c as u32)),
            },
            None => SignatureInfo { state: SignatureState::Unsigned, signer: None, catalog_signed: false, detail: None },
        },
        // CERT_E_UNTRUSTEDROOT, CERT_E_CHAINING, TRUST_E_EXPLICIT_DISTRUST
        0x800B_0109 | 0x800B_010A | 0x800B_0111 => {
            SignatureInfo { state: SignatureState::Untrusted, signer, catalog_signed: false, detail: Some(format!("{:#010x}", code as u32)) }
        }
        c => SignatureInfo { state: SignatureState::Invalid, signer, catalog_signed: false, detail: Some(format!("{c:#010x}")) },
    }
}

unsafe fn signer_from_state(state: HANDLE) -> Option<String> {
    let prov = WTHelperProvDataFromStateData(state);
    if prov.is_null() {
        return None;
    }
    let sgnr = WTHelperGetProvSignerFromChain(prov, 0, false, 0);
    if sgnr.is_null() || (*sgnr).csCertChain == 0 || (*sgnr).pasCertChain.is_null() {
        return None;
    }
    let cert = (*(*sgnr).pasCertChain).pCert;
    if cert.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 512];
    let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buf));
    if n <= 1 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..(n as usize - 1)]))
}

unsafe fn run_trust(data: &mut WINTRUST_DATA) -> (i32, Option<String>) {
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let code = WinVerifyTrust(HWND(std::ptr::null_mut()), &mut action, data as *mut _ as *mut core::ffi::c_void);
    let signer = if code == 0 || data.hWVTStateData.0 as usize != 0 { signer_from_state(data.hWVTStateData) } else { None };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    let _ = WinVerifyTrust(HWND(std::ptr::null_mut()), &mut action, data as *mut _ as *mut core::ffi::c_void);
    (code, signer)
}

fn base_trust_data() -> WINTRUST_DATA {
    WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        // Offline-friendly: no network revocation lookups on every scan.
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    }
}

unsafe fn verify_embedded(wpath: &[u16]) -> (i32, Option<String>) {
    let mut file =
        WINTRUST_FILE_INFO { cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(wpath.as_ptr()), ..Default::default() };
    let mut data = base_trust_data();
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous.pFile = &mut file;
    run_trust(&mut data)
}

struct CatAdmin(isize);
impl Drop for CatAdmin {
    fn drop(&mut self) {
        unsafe {
            let _ = CryptCATAdminReleaseContext(self.0, 0);
        }
    }
}

unsafe fn verify_catalog(wpath: &[u16]) -> Option<(i32, Option<String>)> {
    let file = CreateFileW(
        PCWSTR(wpath.as_ptr()),
        GENERIC_READ.0,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        None,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        None,
    )
    .ok()?;
    if file == INVALID_HANDLE_VALUE {
        return None;
    }
    let file = OwnedHandle(file);
    for alg in ["SHA256", "SHA1"] {
        let walg = to_wide(alg);
        let mut admin: isize = 0;
        if CryptCATAdminAcquireContext2(&mut admin, None, PCWSTR(walg.as_ptr()), None, None).is_err() {
            continue;
        }
        let admin = CatAdmin(admin);
        let mut size = 0u32;
        let _ = CryptCATAdminCalcHashFromFileHandle2(admin.0, file.raw(), &mut size, None, None);
        if size == 0 {
            continue;
        }
        let mut hash = vec![0u8; size as usize];
        if CryptCATAdminCalcHashFromFileHandle2(admin.0, file.raw(), &mut size, Some(hash.as_mut_ptr()), None).is_err() {
            continue;
        }
        let cat = CryptCATAdminEnumCatalogFromHash(admin.0, &hash, None, None);
        if cat == 0 {
            continue;
        }
        let mut info = CATALOG_INFO { cbStruct: std::mem::size_of::<CATALOG_INFO>() as u32, ..Default::default() };
        let got = CryptCATCatalogInfoFromContext(cat, &mut info, 0).is_ok();
        let result = if got {
            let tag: String = hash.iter().map(|b| format!("{b:02X}")).collect();
            let wtag = to_wide(&tag);
            let mut ci = WINTRUST_CATALOG_INFO {
                cbStruct: std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32,
                pcwszCatalogFilePath: PCWSTR(info.wszCatalogFile.as_ptr()),
                pcwszMemberTag: PCWSTR(wtag.as_ptr()),
                pcwszMemberFilePath: PCWSTR(wpath.as_ptr()),
                hMemberFile: file.raw(),
                pbCalculatedFileHash: hash.as_mut_ptr(),
                cbCalculatedFileHash: hash.len() as u32,
                hCatAdmin: admin.0,
                ..Default::default()
            };
            let mut data = base_trust_data();
            data.dwUnionChoice = WTD_CHOICE_CATALOG;
            data.Anonymous.pCatalog = &mut ci;
            Some(run_trust(&mut data))
        } else {
            None
        };
        let _ = CryptCATAdminReleaseCatalogContext(admin.0, cat, 0);
        if result.is_some() {
            return result;
        }
    }
    None
}
