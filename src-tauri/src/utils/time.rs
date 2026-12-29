use chrono::{DateTime, TimeZone, Utc};

/// 100ns intervals between 1601-01-01 and 1970-01-01.
const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339()
}

/// FILETIME (as u64) -> unix milliseconds.
pub fn filetime_to_unix_ms(ft: u64) -> Option<i64> {
    if ft < EPOCH_DIFF_100NS {
        return None;
    }
    Some(((ft - EPOCH_DIFF_100NS) / 10_000) as i64)
}

pub fn unix_ms_to_filetime(ms: i64) -> u64 {
    (ms.max(0) as u64) * 10_000 + EPOCH_DIFF_100NS
}

/// OLE Automation DATE (days since 1899-12-30, local time) -> RFC3339. Returns None for 0.
pub fn ole_date_to_rfc3339(date: f64) -> Option<String> {
    if date <= 0.0 || !date.is_finite() {
        return None;
    }
    let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let millis = (date * 86_400_000.0).round() as i64;
    let naive = base.checked_add_signed(chrono::Duration::milliseconds(millis))?;
    let local = chrono::Local.from_local_datetime(&naive).single()?;
    Some(local.with_timezone(&Utc).to_rfc3339())
}

pub fn unix_ms_to_rfc3339(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|d| d.to_rfc3339()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filetime_roundtrip() {
        let ms = 1_700_000_000_123;
        assert_eq!(filetime_to_unix_ms(unix_ms_to_filetime(ms)), Some(ms));
        assert_eq!(filetime_to_unix_ms(5), None);
    }
    #[test]
    fn ole_zero_is_none() {
        assert!(ole_date_to_rfc3339(0.0).is_none());
        assert!(ole_date_to_rfc3339(45000.5).is_some());
    }
}
