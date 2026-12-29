import * as React from "react";
import { CheckCircle2, XCircle, ShieldCheck, ArchiveRestore, Scale } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Button, Card, Checkbox, ErrorBox, Field, Loading, Notice, Select, Spinner } from "@/components/ui";

/** First-run wizard. Makes no system changes; only stores preferences and a reference snapshot. */
export default function FirstRun() {
  const t = useT();
  const run = useRunner();
  const { settings, setSettings } = useAppStore();
  const [step, setStep] = React.useState(0);
  const [lang, setLang] = React.useState(settings?.language ?? "en");
  const [theme, setTheme] = React.useState(settings?.theme ?? "system");
  const [balanced, setBalanced] = React.useState(true);
  const [busy, setBusy] = React.useState(false);
  const caps = useAsync(() => api.checkCapabilities(), []);
  const info = useAsync(() => api.getAppInfo(), []);

  // Preview language/theme live without persisting yet.
  React.useEffect(() => {
    if (settings && (settings.language !== lang || settings.theme !== theme)) setSettings({ ...settings, language: lang, theme });
  }, [lang, theme, settings, setSettings]);

  const steps = [t("fr.step.language"), t("fr.step.check"), t("fr.step.protection"), t("fr.step.profile")];

  const finish = async () => {
    setBusy(true);
    const s = await run(() => api.completeFirstRun(lang, theme, balanced));
    setBusy(false);
    if (s) setSettings(s);
  };

  return (
    <div className="flex h-full items-center justify-center bg-bg p-6">
      <Card className="w-full max-w-2xl p-6">
        <div className="mb-4 flex items-center gap-3">
          <svg viewBox="0 0 64 64" className="h-10 w-10" aria-hidden>
            <path d="M32 4 56 18v28L32 60 8 46V18z" fill="#0f2a4d" stroke="#22d3ee" strokeWidth="3" />
            <path d="M16 34h9l4-9 6 16 4-7h9" fill="none" stroke="#22c55e" strokeWidth="3.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <div>
            <h1 className="text-xl font-semibold">{t("fr.welcome")}</h1>
            <p className="text-xs text-muted">{info.data ? `v${info.data.version} · ${info.data.publisher}` : ""}</p>
          </div>
        </div>
        <div className="mb-5 flex gap-1.5">
          {steps.map((s, i) => (
            <div key={s} className="flex-1">
              <div className={`h-1 rounded-full ${i <= step ? "bg-primary" : "bg-surface-2"}`} />
              <div className={`mt-1 text-[11px] ${i === step ? "text-fg" : "text-muted"}`}>{s}</div>
            </div>
          ))}
        </div>

        <div className="min-h-[220px]">
          {step === 0 && (
            <div className="flex flex-col gap-4">
              <p className="text-sm text-muted">{t("fr.intro")}</p>
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label={t("set.language")}>
                  <Select value={lang} onChange={setLang} options={[{ value: "en", label: "English" }, { value: "id", label: "Bahasa Indonesia" }]} />
                </Field>
                <Field label={t("set.theme")}>
                  <Select value={theme} onChange={setTheme} options={(["system", "dark", "light"] as const).map((v) => ({ value: v, label: t(`set.theme.${v}`) }))} />
                </Field>
              </div>
            </div>
          )}
          {step === 1 && (
            <div className="flex flex-col gap-1">
              {info.data && (
                <Notice tone={info.data.isAdmin ? "yellow" : "blue"}>
                  {info.data.isAdmin ? t("topbar.admin") : t("topbar.standard")} · WebView2 {info.data.webviewVersion ?? t("common.na")}
                </Notice>
              )}
              {caps.loading && <Loading label={t("common.loading")} />}
              {caps.error && <ErrorBox message={errorText(t, caps.error)} />}
              {(caps.data ?? []).map((c) => (
                <div key={c.key} className="flex items-start gap-2 py-1 text-sm">
                  {c.ok ? <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-success" /> : <XCircle className="mt-0.5 h-4 w-4 shrink-0 text-warning" />}
                  <span className="w-48 shrink-0 font-mono text-xs">{c.key}</span>
                  <span className="text-xs text-muted">{c.detail}</span>
                </div>
              ))}
            </div>
          )}
          {step === 2 && (
            <div className="flex flex-col gap-3">
              <Notice tone="green" icon={<ShieldCheck className="h-4 w-4 text-success" />}>
                {t("fr.protectionBody")}
              </Notice>
              <Notice icon={<ArchiveRestore className="h-4 w-4 text-primary" />}>{t("fr.backupBody")}</Notice>
              <Notice>{t("about.privacyBody")}</Notice>
            </div>
          )}
          {step === 3 && (
            <div className="flex flex-col gap-3">
              <Notice icon={<Scale className="h-4 w-4 text-primary" />}>{t("fr.profileBody")}</Notice>
              <Checkbox checked={balanced} onChange={setBalanced} label={t("fr.applyBalanced")} />
            </div>
          )}
        </div>

        <div className="mt-4 flex justify-between">
          <Button variant="secondary" disabled={step === 0 || busy} onClick={() => setStep((s) => s - 1)}>
            {t("common.back")}
          </Button>
          {step < steps.length - 1 ? (
            <Button onClick={() => setStep((s) => s + 1)}>{t("common.next")}</Button>
          ) : (
            <Button onClick={() => void finish()} disabled={busy}>
              {busy && <Spinner className="text-white" />}
              {t("fr.start")}
            </Button>
          )}
        </div>
      </Card>
    </div>
  );
}
