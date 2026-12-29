import { Shield, ShieldCheck, ShieldAlert, ShieldQuestion, BadgeCheck, BadgeX, Clock } from "lucide-react";
import { Badge, Tip, type Tone } from "@/components/ui";
import { useT } from "@/locales";
import type { ProtectionLevel, Risk, SafetyClass, SignatureInfo } from "@/types";

const safetyTone: Record<SafetyClass, Tone> = { protected: "blue", essential: "cyan", optional: "green", resource_intensive: "yellow", unknown: "neutral" };

export function SafetyBadge({ safety, tooltip }: { safety: SafetyClass; tooltip?: string }) {
  const t = useT();
  const icon = safety === "protected" ? <Shield className="h-3 w-3" /> : safety === "unknown" ? <ShieldQuestion className="h-3 w-3" /> : null;
  return (
    <Tip content={tooltip}>
      <Badge tone={safetyTone[safety]}>
        {icon}
        {t(`safety.${safety}`)}
      </Badge>
    </Tip>
  );
}

const riskTone: Record<string, Tone> = { low: "green", medium: "yellow", high: "red", critical: "red" };
export function RiskBadge({ risk }: { risk: Risk | string }) {
  const t = useT();
  const k = (["low", "medium", "high", "critical"].includes(risk) ? risk : "medium") as Risk;
  return <Badge tone={riskTone[k]}>{t(`risk.${k}`)}</Badge>;
}

export function SignatureBadge({ sig }: { sig: SignatureInfo }) {
  const t = useT();
  const tone: Tone = sig.state === "signed" ? "green" : sig.state === "invalid" || sig.state === "untrusted" ? "red" : sig.state === "unsigned" ? "yellow" : "neutral";
  const icon = sig.state === "signed" ? <BadgeCheck className="h-3 w-3" /> : sig.state === "unchecked" ? <Clock className="h-3 w-3" /> : <BadgeX className="h-3 w-3" />;
  return (
    <Tip content={[sig.signer, sig.catalogSigned ? "Catalog signed" : null, sig.detail].filter(Boolean).join(" · ")}>
      <Badge tone={tone}>
        {icon}
        {sig.state === "signed" && sig.signer ? sig.signer : t(`signature.${sig.state}`)}
      </Badge>
    </Tip>
  );
}

export function ProtectionBadge({ level, reason }: { level: ProtectionLevel; reason?: string | null }) {
  const t = useT();
  if (level === "none") return null;
  return (
    <Tip content={reason}>
      <Badge tone={level === "protected" ? "blue" : "cyan"}>
        {level === "protected" ? <ShieldAlert className="h-3 w-3" /> : <ShieldCheck className="h-3 w-3" />}
        {level === "protected" ? t("common.protected") : t("safety.essential")}
      </Badge>
    </Tip>
  );
}

export function StatusDot({ status }: { status: string }) {
  const s = status.toLowerCase();
  const color = s.includes("running") || s === "ready" || s === "enabled" ? "bg-success" : s.includes("pending") || s.includes("paused") || s === "suspended" ? "bg-warning" : s.includes("stop") || s === "disabled" ? "bg-muted" : "bg-accent";
  return (
    <span className="inline-flex items-center gap-1.5">
      <span className={`h-2 w-2 rounded-full ${color}`} />
      <span className="capitalize">{status.replace(/_/g, " ")}</span>
    </span>
  );
}
