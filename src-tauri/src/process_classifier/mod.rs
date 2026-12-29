//! Smart Process Classification Engine.
//!
//! Combines the protection verdict, a local knowledge base, digital signature / publisher,
//! session, window visibility, service association, whitelist and resource usage. A process
//! is never considered safe to stop because of its name alone.

pub mod knowledge;

use crate::models::{AppCategory, Classification, SafetyClass, SignatureInfo, SignatureState};
use crate::protection::{self, ProtectionLevel, Verdict};
pub use knowledge::{KbEntry, KnowledgeBase};

pub struct ClassifyInput<'a> {
    pub name: &'a str,
    pub exe_path: Option<&'a str>,
    pub publisher: Option<&'a str>,
    pub session_id: Option<u32>,
    pub signature: &'a SignatureInfo,
    pub verdict: &'a Verdict,
    pub has_window: bool,
    pub is_foreground: bool,
    pub hosts_services: bool,
    pub whitelisted: bool,
    pub cpu: f32,
    pub avg_cpu: f32,
    pub working_set: u64,
    pub cpu_threshold: f32,
    pub ram_threshold: u64,
}

fn is_updater_name(n: &str) -> bool {
    let n = n.to_lowercase();
    n.contains("update") || n.contains("updater") || n == "jusched.exe" || n == "adobearm.exe"
}

pub fn classify(kb: &KnowledgeBase, i: &ClassifyInput<'_>) -> Classification {
    let lname = i.name.to_lowercase();
    let mut reasons: Vec<String> = Vec::new();
    let mut recommendation: Option<String> = None;
    let mut description: Option<String> = None;

    // 1. Hard protection always wins.
    if i.verdict.level == ProtectionLevel::Protected {
        let category = if protection::SECURITY_PROCESSES.contains(&lname.as_str()) {
            AppCategory::Security
        } else if protection::DRIVER_PROCESSES.contains(&lname.as_str()) {
            AppCategory::Driver
        } else if i.hosts_services {
            AppCategory::Service
        } else {
            AppCategory::System
        };
        if let Some(r) = &i.verdict.reason {
            reasons.push(r.clone());
        }
        let kbe = kb.lookup(i.name, i.exe_path, i.publisher);
        return Classification {
            category,
            safety: SafetyClass::Protected,
            protected: true,
            reasons,
            recommendation: Some("Protected: WinCore will not stop or modify this process".into()),
            description: kbe.and_then(|e| e.description.clone()),
        };
    }

    let mut category;
    let mut safety;

    // 2. Knowledge base (name + optional path / publisher constraint).
    if let Some(e) = kb.lookup(i.name, i.exe_path, i.publisher) {
        category = AppCategory::parse(&e.category);
        safety = SafetyClass::parse(&e.safety_class);
        description = e.description.clone();
        recommendation = e.recommendation.clone();
        reasons.push("Matched local knowledge base".into());
        // Knowledge base must be backed by evidence: an unsigned binary claiming to be a known
        // signed product is downgraded to Unknown.
        if let Some(expected) = &e.publisher {
            let signer_ok = i.signature.signer.as_deref().map(|s| s.to_lowercase().contains(&expected.to_lowercase())).unwrap_or(false);
            let pub_ok = i.publisher.map(|p| p.to_lowercase().contains(&expected.to_lowercase())).unwrap_or(false);
            if i.signature.state != SignatureState::Unchecked && !signer_ok && !pub_ok {
                safety = SafetyClass::Unknown;
                reasons.push(format!("Expected publisher '{expected}' not confirmed by signature"));
            }
        }
    } else if i.verdict.level == ProtectionLevel::Essential {
        category = if i.session_id == Some(0) { AppCategory::System } else { AppCategory::User };
        safety = SafetyClass::Essential;
    } else if i.hosts_services {
        category = AppCategory::Service;
        safety = SafetyClass::Essential;
        reasons.push("Hosts a Windows service".into());
    } else if is_updater_name(i.name) {
        category = AppCategory::Updater;
        safety = SafetyClass::Optional;
        reasons.push("Updater component".into());
        recommendation = Some("Updaters can usually be closed; they restart on their own schedule".into());
    } else {
        let signed = matches!(i.signature.state, SignatureState::Signed);
        let has_identity = signed || i.publisher.is_some();
        category = if i.has_window { AppCategory::User } else { AppCategory::Background };
        safety = if has_identity { SafetyClass::Optional } else { SafetyClass::Unknown };
        if !has_identity {
            reasons.push("No verified publisher or version information".into());
        }
    }

    if i.verdict.level == ProtectionLevel::Essential {
        if safety != SafetyClass::Essential {
            safety = SafetyClass::Essential;
        }
        if let Some(r) = &i.verdict.reason {
            reasons.push(r.clone());
        }
    }

    // 3. Activity.
    if i.is_foreground {
        category = AppCategory::Foreground;
        if matches!(safety, SafetyClass::Optional | SafetyClass::Unknown) {
            safety = SafetyClass::Essential;
        }
        reasons.push("Currently in the foreground (in use)".into());
    } else if i.has_window && matches!(category, AppCategory::Background | AppCategory::Unknown) {
        category = AppCategory::User;
    } else if !i.has_window && category == AppCategory::User {
        category = AppCategory::Background;
    }

    // 4. Resource usage (current + smoothed history).
    let heavy_cpu = i.cpu >= i.cpu_threshold || i.avg_cpu >= i.cpu_threshold * 0.6;
    let heavy_ram = i.working_set >= i.ram_threshold;
    if heavy_cpu || heavy_ram {
        if heavy_cpu {
            reasons.push(format!("High CPU usage ({:.1}%, average {:.1}%)", i.cpu, i.avg_cpu));
        }
        if heavy_ram {
            reasons.push(format!("High memory usage ({} MB)", i.working_set / 1_048_576));
        }
        if safety == SafetyClass::Optional {
            safety = SafetyClass::ResourceIntensive;
        }
    }

    if i.whitelisted {
        reasons.push("On your whitelist (never closed automatically)".into());
    }

    if recommendation.is_none() {
        recommendation = Some(
            match (safety, category) {
                (SafetyClass::Essential, _) => "Keep running",
                (SafetyClass::ResourceIntensive, AppCategory::Background | AppCategory::Updater) => {
                    "Uses significant resources in the background: consider closing it if not needed"
                }
                (SafetyClass::ResourceIntensive, _) => "Uses significant resources: close it if you are not using it",
                (SafetyClass::Optional, AppCategory::Background | AppCategory::Updater) => "Optional background app: can be closed when not needed",
                (SafetyClass::Optional, _) => "Optional application",
                (SafetyClass::Unknown, _) => "Unknown: review publisher and location before taking action",
                (SafetyClass::Protected, _) => "Protected",
            }
            .to_string(),
        );
    }

    Classification { category, safety, protected: false, reasons, recommendation, description }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protection::{ProtectionLevel, Verdict};

    fn kb() -> KnowledgeBase {
        KnowledgeBase::from_entries(vec![KbEntry {
            exe_name: "onedrive.exe".into(),
            path_contains: None,
            publisher: Some("Microsoft".into()),
            category: "background".into(),
            safety_class: "optional".into(),
            description: Some("OneDrive sync".into()),
            recommendation: None,
        }])
    }

    fn input<'a>(name: &'a str, sig: &'a SignatureInfo, v: &'a Verdict) -> ClassifyInput<'a> {
        ClassifyInput {
            name,
            exe_path: Some(r"C:\Users\u\AppData\Local\App\app.exe"),
            publisher: None,
            session_id: Some(1),
            signature: sig,
            verdict: v,
            has_window: false,
            is_foreground: false,
            hosts_services: false,
            whitelisted: false,
            cpu: 0.0,
            avg_cpu: 0.0,
            working_set: 10 << 20,
            cpu_threshold: 25.0,
            ram_threshold: 300 << 20,
        }
    }

    fn none() -> Verdict {
        Verdict { level: ProtectionLevel::None, reason: None, suspicious: false }
    }

    #[test]
    fn unknown_without_identity() {
        let s = SignatureInfo { state: SignatureState::Unsigned, signer: None, catalog_signed: false, detail: None };
        let v = none();
        let c = classify(&kb(), &input("mystery.exe", &s, &v));
        assert_eq!(c.safety, SafetyClass::Unknown);
    }

    #[test]
    fn kb_match_requires_signature_evidence() {
        let v = none();
        let good = SignatureInfo { state: SignatureState::Signed, signer: Some("Microsoft Corporation".into()), catalog_signed: false, detail: None };
        assert_eq!(classify(&kb(), &input("OneDrive.exe", &good, &v)).safety, SafetyClass::Optional);
        let bad = SignatureInfo { state: SignatureState::Unsigned, signer: None, catalog_signed: false, detail: None };
        assert_eq!(classify(&kb(), &input("OneDrive.exe", &bad, &v)).safety, SafetyClass::Unknown);
    }

    #[test]
    fn foreground_is_essential_and_heavy_is_flagged() {
        let s = SignatureInfo { state: SignatureState::Signed, signer: Some("Vendor".into()), catalog_signed: false, detail: None };
        let v = none();
        let mut i = input("app.exe", &s, &v);
        i.is_foreground = true;
        assert_eq!(classify(&kb(), &i).safety, SafetyClass::Essential);
        let mut i = input("app.exe", &s, &v);
        i.working_set = 900 << 20;
        let c = classify(&kb(), &i);
        assert_eq!(c.safety, SafetyClass::ResourceIntensive);
        assert_eq!(c.category, AppCategory::Background);
    }

    #[test]
    fn protected_verdict_wins() {
        let s = SignatureInfo::unchecked();
        let v = Verdict { level: ProtectionLevel::Protected, reason: Some("x".into()), suspicious: false };
        let c = classify(&kb(), &input("OneDrive.exe", &s, &v));
        assert!(c.protected);
        assert_eq!(c.safety, SafetyClass::Protected);
    }
}
