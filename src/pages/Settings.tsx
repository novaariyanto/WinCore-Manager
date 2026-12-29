import * as React from "react";
import { toast } from "sonner";
import { Save, Download, Upload, Database, ShieldCheck, RefreshCw, CheckCircle2, XCircle, FolderOpen } from "lucide-react";
import { api } from "@/services/api";
import { pickOpenPath, pickSavePath, stamp } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Badge, Button, Card, CardBody, CardHeader, ErrorBox, Field, Input, Loading, Notice, PageHeader, Select, Switch, Tabs } from "@/components/ui";
import { Modal } from "@/components/ui/dialog";
import type { AppSettings, ProtectionInfo } from "@/types";

type Section = "general" | "monitoring" | "optimization" | "automation" | "security" | "data" | "update";

function Row({ label, help, children }: { label: string; help?: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 border-b border-border/60 py-2.5 last:border-0">
      <div>
        <div className="text-sm">{label}</div>
        {help && <div className="text-xs text-muted">{help}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

function NumberInput({ value, onChange, min, max, step }: { value: number; onChange: (v: number) => void; min: number; max: number; step?: number }) {
  return <Input type="number" className="w-32 text-right" value={value} min={min} max={max} step={step} onChange={(e) => onChange(Number(e.target.value))} />;
}

export default function Settings() {
  const t = useT();
  const run = useRunner();
  const { settings, setSettings } = useAppStore();
  const [section, setSection] = React.useState<Section>("general");
  const [draft, setDraft] = React.useState<AppSettings | null>(settings);
  const [saving, setSaving] = React.useState(false);
  const [prot, setProt] = React.useState<ProtectionInfo | null>(null);
  const profiles = useAsync(() => api.listProfiles(), []);
  const kb = useAsync(() => api.knowledgeBaseStatus(), []);
  const caps = useAsync(() => api.checkCapabilities(), []);
  const info = useAsync(() => api.getAppInfo(), []);
  const [kbSha, setKbSha] = React.useState("");

  React.useEffect(() => setDraft(settings), [settings]);
  if (!draft) return <Loading label={t("common.loading")} />;
  const set = <K extends keyof AppSettings>(k: K, v: AppSettings[K]) => setDraft((d) => (d ? { ...d, [k]: v } : d));
  const dirty = JSON.stringify(draft) !== JSON.stringify(settings);

  const save = async () => {
    setSaving(true);
    try {
      const s = await api.saveSettings(draft);
      setSettings(s);
      toast.success(t("set.saved"));
      void info.reload();
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setSaving(false);
    }
  };

  const sections: { value: Section; label: string }[] = [
    { value: "general", label: t("set.general") },
    { value: "monitoring", label: t("set.monitoring") },
    { value: "optimization", label: t("set.optimization") },
    { value: "automation", label: t("set.automation") },
    { value: "security", label: t("set.security") },
    { value: "data", label: t("set.data") },
    { value: "update", label: t("set.update") },
  ];

  return (
    <div className="flex flex-col gap-[var(--pad)]">
      <PageHeader
        title={t("set.title")}
        actions={
          <Button disabled={!dirty} loading={saving} onClick={() => void save()}>
            <Save className="h-4 w-4" />
            {t("common.save")}
          </Button>
        }
      />
      <Tabs value={section} onValueChange={(v) => setSection(v as Section)} items={sections} />
      <Card>
        <CardBody>
          {section === "general" && (
            <>
              <Row label={t("set.language")}>
                <Select value={draft.language} onChange={(v) => set("language", v)} options={[{ value: "en", label: "English" }, { value: "id", label: "Bahasa Indonesia" }]} />
              </Row>
              <Row label={t("set.theme")}>
                <Select value={draft.theme} onChange={(v) => set("theme", v)} options={(["system", "dark", "light"] as const).map((v) => ({ value: v, label: t(`set.theme.${v}`) }))} />
              </Row>
              <Row label={t("set.compact")}>
                <Switch checked={draft.compactMode} onCheckedChange={(v) => set("compactMode", v)} label={t("set.compact")} />
              </Row>
              <Row label={t("set.runOnStartup")} help={info.data ? `Registered: ${info.data.runOnStartupRegistered ? t("common.yes") : t("common.no")}` : undefined}>
                <Switch checked={draft.runOnStartup} onCheckedChange={(v) => set("runOnStartup", v)} label={t("set.runOnStartup")} />
              </Row>
              <Row label={t("set.startMinimized")}>
                <Switch checked={draft.startMinimized} onCheckedChange={(v) => set("startMinimized", v)} label={t("set.startMinimized")} />
              </Row>
              <Row label={t("set.minimizeToTray")}>
                <Switch checked={draft.minimizeToTray} onCheckedChange={(v) => set("minimizeToTray", v)} label={t("set.minimizeToTray")} />
              </Row>
              <Row label={t("set.closeToTray")}>
                <Switch checked={draft.closeToTray} onCheckedChange={(v) => set("closeToTray", v)} label={t("set.closeToTray")} />
              </Row>
            </>
          )}
          {section === "monitoring" && (
            <>
              <Row label={t("set.refresh")} help="500 – 10000 ms">
                <NumberInput value={draft.refreshIntervalMs} min={500} max={10000} step={250} onChange={(v) => set("refreshIntervalMs", v)} />
              </Row>
              <Row label={t("set.bgRefresh")} help="1000 – 60000 ms">
                <NumberInput value={draft.backgroundIntervalMs} min={1000} max={60000} step={500} onChange={(v) => set("backgroundIntervalMs", v)} />
              </Row>
              <Row label={t("set.gpu")}>
                <Switch checked={draft.enableGpuMonitoring} onCheckedChange={(v) => set("enableGpuMonitoring", v)} label={t("set.gpu")} />
              </Row>
              <Row label={t("set.network")}>
                <Switch checked={draft.enableNetworkMonitoring} onCheckedChange={(v) => set("enableNetworkMonitoring", v)} label={t("set.network")} />
              </Row>
              <Row label={t("set.retention")}>
                <NumberInput value={draft.historyRetentionHours} min={1} max={720} onChange={(v) => set("historyRetentionHours", v)} />
              </Row>
            </>
          )}
          {section === "optimization" && (
            <>
              <Row label={t("set.defaultProfile")}>
                <Select value={draft.defaultProfile} onChange={(v) => set("defaultProfile", v)} options={(profiles.data ?? []).map((p) => ({ value: p.key, label: p.name }))} />
              </Row>
              <Row label={t("set.requireConfirm")}>
                <Switch checked={draft.requireConfirmation} onCheckedChange={(v) => set("requireConfirmation", v)} label={t("set.requireConfirm")} />
              </Row>
              <Row label={t("set.cpuThreshold")}>
                <NumberInput value={draft.cpuThresholdPercent} min={5} max={100} onChange={(v) => set("cpuThresholdPercent", v)} />
              </Row>
              <Row label={t("set.ramThreshold")}>
                <NumberInput value={draft.ramThresholdMb} min={50} max={65536} onChange={(v) => set("ramThresholdMb", v)} />
              </Row>
              <Row label={t("set.graceful")}>
                <NumberInput value={draft.gracefulTimeoutMs} min={1000} max={60000} step={500} onChange={(v) => set("gracefulTimeoutMs", v)} />
              </Row>
            </>
          )}
          {section === "automation" && (
            <>
              <Row label={t("set.automationEnabled")} help={t("set.automationHelp")}>
                <Switch checked={draft.automationEnabled} onCheckedChange={(v) => set("automationEnabled", v)} label={t("set.automationEnabled")} />
              </Row>
              <div className="pt-2">
                <Notice>{t("auto.closeNote")}</Notice>
              </div>
            </>
          )}
          {section === "security" && (
            <div className="flex flex-col gap-3">
              <Notice tone="green" icon={<ShieldCheck className="h-4 w-4 text-success" />}>
                {t("set.protectionInfo")}
              </Notice>
              <Row label={t("set.backupBefore")}>
                <Switch checked={draft.backupBeforeChanges} onCheckedChange={(v) => set("backupBeforeChanges", v)} label={t("set.backupBefore")} />
              </Row>
              <div>
                <Button variant="secondary" onClick={() => void run(() => api.getProtectionInfo()).then((p) => p && setProt(p))}>
                  <ShieldCheck className="h-4 w-4" />
                  {t("set.viewProtected")}
                </Button>
              </div>
              <div>
                <div className="mb-1 text-xs font-medium text-muted">{t("set.capabilities")}</div>
                {caps.error && <ErrorBox message={errorText(t, caps.error)} />}
                {(caps.data ?? []).map((c) => (
                  <div key={c.key} className="flex items-start gap-2 py-1 text-sm">
                    {c.ok ? <CheckCircle2 className="mt-0.5 h-4 w-4 text-success" /> : <XCircle className="mt-0.5 h-4 w-4 text-warning" />}
                    <span className="font-mono text-xs">{c.key}</span>
                    <span className="text-xs text-muted">{c.detail}</span>
                  </div>
                ))}
              </div>
            </div>
          )}
          {section === "data" && (
            <div className="flex flex-col gap-3">
              <Row label={t("set.logRetention")}>
                <NumberInput value={draft.logRetentionDays} min={1} max={3650} onChange={(v) => set("logRetentionDays", v)} />
              </Row>
              <Row label={t("set.dataDir")} help={info.data?.dataDir}>
                <Button variant="secondary" size="sm" disabled={!info.data} onClick={() => info.data && void run(() => api.openFileLocation(info.data!.databasePath))}>
                  <FolderOpen className="h-3.5 w-3.5" />
                  {t("common.openLocation")}
                </Button>
              </Row>
              <div className="flex flex-wrap gap-2">
                <Button
                  variant="secondary"
                  onClick={async () => {
                    const p = await pickSavePath(`wincore-settings-${stamp()}.json`, "json", "JSON");
                    if (p) await run(() => api.exportSettings(p), t("common.exportedFile", { path: p }));
                  }}
                >
                  <Download className="h-4 w-4" />
                  {t("set.exportSettings")}
                </Button>
                <Button
                  variant="secondary"
                  onClick={async () => {
                    const p = await pickOpenPath(["json"], "JSON");
                    if (!p) return;
                    const s = await run(() => api.importSettings(p), t("set.imported"));
                    if (s) setSettings(s);
                  }}
                >
                  <Upload className="h-4 w-4" />
                  {t("set.importSettings")}
                </Button>
              </div>
              <Card>
                <CardHeader title={t("set.kb")} icon={<Database className="h-4 w-4" />} subtitle={kb.data ? t("set.kbStatus", { v: kb.data.version, n: kb.data.entries }) : undefined} />
                <CardBody className="flex flex-wrap items-end gap-2">
                  <Field label={t("set.kbSha")}>
                    <Input className="w-[420px] font-mono text-xs" value={kbSha} onChange={(e) => setKbSha(e.target.value.trim())} placeholder="sha256…" />
                  </Field>
                  <Button
                    variant="secondary"
                    onClick={async () => {
                      const p = await pickOpenPath(["json"], "Knowledge base");
                      if (!p) return;
                      const s = await run(() => api.importKnowledgeBase(p, kbSha || null), (r) => t("set.kbStatus", { v: r.version, n: r.entries }));
                      if (s) void kb.reload();
                    }}
                  >
                    <Upload className="h-4 w-4" />
                    {t("set.kbImport")}
                  </Button>
                </CardBody>
              </Card>
            </div>
          )}
          {section === "update" && (
            <div className="flex flex-col gap-3">
              <Row label={t("set.updateChannel")}>
                <Select value={draft.updateChannel} onChange={(v) => set("updateChannel", v)} options={[{ value: "stable", label: "Stable" }, { value: "beta", label: "Beta" }]} />
              </Row>
              <div>
                <Button
                  variant="secondary"
                  onClick={async () => {
                    const s = await run(() => api.checkForUpdates());
                    if (s) toast.info(s.message);
                  }}
                >
                  <RefreshCw className="h-4 w-4" />
                  {t("set.checkUpdates")}
                </Button>
              </div>
              {info.data && !info.data.updateConfigured && <Notice tone="yellow">Auto-update is disabled: no update endpoint and signing key are configured for this build.</Notice>}
            </div>
          )}
        </CardBody>
      </Card>
      {dirty && <div className="text-xs text-warning">● {t("common.save")}?</div>}
      {prot && (
        <Modal open onOpenChange={(o) => !o && setProt(null)} title={t("set.viewProtected")} wide>
          <div className="flex flex-col gap-3 text-xs">
            {(
              [
                ["Critical processes", prot.criticalProcesses],
                ["Security processes", prot.securityProcesses],
                ["Driver processes", prot.driverProcesses],
                ["Anti-cheat", prot.antiCheatProcesses],
                ["Protected services", prot.protectedServices],
                ["Protected task folders", prot.protectedTaskFolders],
              ] as [string, string[]][]
            ).map(([k, v]) => (
              <div key={k}>
                <div className="mb-1 font-semibold">{k}</div>
                <div className="flex flex-wrap gap-1">
                  {v.map((x) => (
                    <Badge key={x}>{x}</Badge>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </Modal>
      )}
    </div>
  );
}
