import * as React from "react";
import { toast } from "sonner";
import { Save, RotateCcw, Upload, Download, Plus, Trash2, FolderOpen, Play, Pencil } from "lucide-react";
import { storageApi } from "@/services/storage";
import { pickFolder, pickOpenPath, pickSavePath, stamp } from "@/services/files";
import { errorText, useRunner } from "@/hooks/useActions";
import { useAsync } from "@/hooks/useAsync";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, Checkbox, ErrorBox, Field, Input, Loading, Notice, Select, Switch } from "@/components/ui";
import { Modal, confirm } from "@/components/ui/dialog";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatTime } from "@/utils/format";
import type { ExclusionRow, Schedule, ScheduleConfig, StorageSettings as S } from "@/types/storage";

const DEFAULT_CFG: ScheduleConfig = {
  trigger: "weekly",
  time: "12:00",
  weekday: 6,
  dayOfMonth: 1,
  idleMinutes: 15,
  thresholdPct: 10,
  drive: null,
  mode: "scan_only",
  categories: [],
  skipOnBattery: true,
  cooldownMin: 720,
  maxDurationMin: 30,
};

function Num({ label, value, onChange, min, max, step, help }: { label: string; value: number; onChange: (v: number) => void; min: number; max: number; step?: number; help?: string }) {
  return (
    <Field label={label} help={help}>
      <Input type="number" min={min} max={max} step={step ?? 1} value={value} onChange={(e) => onChange(Number(e.target.value))} className="w-36" />
    </Field>
  );
}

function ScheduleEditor({ value, onClose, onSaved }: { value: Partial<Schedule> | null; onClose: () => void; onSaved: () => void }) {
  const t = useT();
  const rules = useAsync(() => storageApi.cleanerRules(), []);
  const [name, setName] = React.useState(value?.name ?? t("sto.newSchedule"));
  const [cfg, setCfg] = React.useState<ScheduleConfig>({ ...DEFAULT_CFG, ...(value?.config ?? {}) });
  const [enabled, setEnabled] = React.useState(value?.enabled ?? false);
  const set = <K extends keyof ScheduleConfig>(k: K, v: ScheduleConfig[K]) => setCfg((c) => ({ ...c, [k]: v }));
  const safeRules = (rules.data ?? []).filter((r) => r.risk === "safe" && r.method === "files" && !r.requiresAdmin);
  const save = async () => {
    try {
      await storageApi.saveSchedule({ id: value?.id ?? 0, name, enabled, config: cfg });
      onSaved();
      onClose();
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };
  if (!value) return null;
  const days = [0, 1, 2, 3, 4, 5, 6].map((d) => ({ value: String(d), label: tryKey(t, `sto.wd.${d}`, String(d)) }));
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={value.id ? t("sto.editSchedule") : t("sto.addSchedule")}
      wide
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button onClick={() => void save()}>
            <Save className="h-4 w-4" /> {t("common.save")}
          </Button>
        </>
      }
    >
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label={t("common.name")}>
          <Input value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label={t("sto.enabled")}>
          <Switch checked={enabled} onCheckedChange={setEnabled} />
        </Field>
        <Field label={t("sto.trigger")}>
          <Select value={cfg.trigger} onChange={(v) => set("trigger", v as ScheduleConfig["trigger"])} options={(["daily", "weekly", "monthly", "idle", "startup", "low_space"] as const).map((x) => ({ value: x, label: t(`sto.trig.${x}`) }))} />
        </Field>
        {(cfg.trigger === "daily" || cfg.trigger === "weekly" || cfg.trigger === "monthly") && (
          <Field label={t("sto.time")}>
            <Input type="time" value={cfg.time} onChange={(e) => set("time", e.target.value)} className="w-32" />
          </Field>
        )}
        {cfg.trigger === "weekly" && (
          <Field label={t("sto.weekday")}>
            <Select value={String(cfg.weekday)} onChange={(v) => set("weekday", Number(v))} options={days} />
          </Field>
        )}
        {cfg.trigger === "monthly" && <Num label={t("sto.dayOfMonth")} value={cfg.dayOfMonth} onChange={(v) => set("dayOfMonth", v)} min={1} max={28} />}
        {cfg.trigger === "idle" && <Num label={t("sto.idleMinutes")} value={cfg.idleMinutes} onChange={(v) => set("idleMinutes", v)} min={1} max={1440} />}
        {cfg.trigger === "low_space" && (
          <>
            <Num label={t("sto.thresholdPct")} value={cfg.thresholdPct} onChange={(v) => set("thresholdPct", v)} min={1} max={90} />
            <Field label={t("sto.drive")}>
              <Input placeholder={t("sto.anyDrive")} value={cfg.drive ?? ""} onChange={(e) => set("drive", e.target.value ? e.target.value.toUpperCase().slice(0, 1) + ":" : null)} className="w-24" />
            </Field>
          </>
        )}
        <Field label={t("sto.mode")} help={t(`sto.modeHelp.${cfg.mode}`)}>
          <Select value={cfg.mode} onChange={(v) => set("mode", v as ScheduleConfig["mode"])} options={(["scan_only", "manual_review", "safe_auto"] as const).map((x) => ({ value: x, label: t(`sto.smode.${x}`) }))} />
        </Field>
        <Num label={t("sto.cooldownMin")} value={cfg.cooldownMin} onChange={(v) => set("cooldownMin", v)} min={5} max={10080} />
        <Num label={t("sto.maxDurationMin")} value={cfg.maxDurationMin} onChange={(v) => set("maxDurationMin", v)} min={1} max={240} />
        <Field label={t("sto.battery")}>
          <Checkbox checked={cfg.skipOnBattery} onChange={(v) => set("skipOnBattery", v)} label={t("sto.skipOnBattery")} />
        </Field>
      </div>
      <div className="mt-3">
        <div className="mb-1 text-xs font-medium text-muted">{t("sto.schedCategories")}</div>
        <div className="flex flex-wrap gap-x-4 gap-y-1">
          {safeRules.map((r) => (
            <Checkbox
              key={r.id}
              checked={cfg.categories.length === 0 || cfg.categories.includes(r.id)}
              onChange={(v) => {
                const cur = cfg.categories.length === 0 ? safeRules.map((x) => x.id) : cfg.categories;
                const next = v ? [...new Set([...cur, r.id])] : cur.filter((x) => x !== r.id);
                set("categories", next.length === safeRules.length ? [] : next);
              }}
              label={<span className="text-xs">{r.name}</span>}
            />
          ))}
        </div>
      </div>
      {cfg.mode === "safe_auto" && (
        <div className="mt-3">
          <Notice tone="yellow">{t("sto.safeAutoNote")}</Notice>
        </div>
      )}
    </Modal>
  );
}

export default function StorageSettings() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const run = useRunner();
  const loaded = useAsync(() => storageApi.getSettings(), []);
  const ex = useAsync(() => storageApi.exclusions(), []);
  const sch = useAsync(() => storageApi.schedules(), [], 15000);
  const [s, setS] = React.useState<S | null>(null);
  const [exKind, setExKind] = React.useState<"folder" | "file" | "drive">("folder");
  const [exValue, setExValue] = React.useState("");
  const [newProt, setNewProt] = React.useState("");
  const [editing, setEditing] = React.useState<Partial<Schedule> | null>(null);
  React.useEffect(() => {
    if (loaded.data) setS(loaded.data);
  }, [loaded.data]);

  if (loaded.loading && !s) return <Loading label={t("common.loading")} />;
  if (loaded.error && !s) return <ErrorBox message={loaded.error.message} onRetry={loaded.reload} />;
  if (!s) return null;
  const set = <K extends keyof S>(k: K, v: S[K]) => setS({ ...s, [k]: v });
  const dirty = JSON.stringify(s) !== JSON.stringify(loaded.data);

  const save = async () => {
    if (s.automaticCleaning && !loaded.data?.automaticCleaning) {
      const ok = await confirm({ title: t("sto.autoCleanConfirmTitle"), body: t("sto.autoCleanConfirmBody"), requireAck: true, confirmLabel: t("common.save") });
      if (!ok) return;
    }
    const r = await run(() => storageApi.saveSettings(s), t("sto.saved"));
    if (r) loaded.setData(r);
  };
  const reset = async () => {
    if (!(await confirm({ title: t("sto.resetTitle"), body: t("sto.resetBody"), confirmLabel: t("sto.reset") }))) return;
    const r = await run(() => storageApi.resetSettings(), t("sto.saved"));
    if (r) {
      loaded.setData(r);
      setS(r);
    }
  };
  const exportCfg = async () => {
    const p = await pickSavePath(`wincore-storage-${stamp()}.json`, "json", "JSON");
    if (p) await run(() => storageApi.exportConfig(p), t("sto.exported"));
  };
  const importCfg = async () => {
    const p = await pickOpenPath(["json"], "JSON");
    if (!p) return;
    if (!(await confirm({ title: t("sto.importTitle"), body: t("sto.importBody"), confirmLabel: t("sto.import") }))) return;
    const r = await run(() => storageApi.importConfig(p), t("sto.imported"));
    if (r) {
      loaded.setData(r);
      setS(r);
      void ex.reload();
      void sch.reload();
    }
  };
  const addExclusion = async () => {
    if (!exValue.trim()) return;
    if (await run(() => storageApi.addExclusion(exKind, exValue.trim()), t("sto.saved"))) {
      setExValue("");
      void ex.reload();
    }
  };

  const exCols: Column<ExclusionRow>[] = [
    { key: "k", header: t("common.type"), width: 90, sortValue: (r) => r.kind, render: (r) => <Badge>{t(`sto.exk.${r.kind}`)}</Badge> },
    { key: "v", header: t("sto.path"), width: "minmax(260px,1fr)", sortValue: (r) => r.value, render: (r) => <span className="selectable truncate">{r.value}</span> },
    {
      key: "x",
      header: "",
      width: 50,
      render: (r) => (
        <Button size="icon" variant="ghost" aria-label={t("common.remove")} onClick={() => void run(() => storageApi.removeExclusion(r.id)).then(() => ex.reload())}>
          <Trash2 className="h-3.5 w-3.5" />
        </Button>
      ),
    },
  ];
  const schCols: Column<Schedule>[] = [
    { key: "n", header: t("common.name"), width: "minmax(160px,1fr)", render: (r) => r.name },
    { key: "e", header: t("sto.enabled"), width: 80, render: (r) => <Badge tone={r.enabled ? "green" : "neutral"}>{r.enabled ? t("sto.enabled") : t("sto.disabled")}</Badge> },
    { key: "tr", header: t("sto.trigger"), width: 120, render: (r) => t(`sto.trig.${r.config.trigger}`) },
    { key: "m", header: t("sto.mode"), width: 140, render: (r) => t(`sto.smode.${r.config.mode}`) },
    { key: "nx", header: t("sto.nextRun"), width: 150, render: (r) => (r.nextRunAt ? formatTime(r.nextRunAt, lang) : "—") },
    { key: "l", header: t("sto.lastResult"), width: "minmax(200px,1.5fr)", render: (r) => <span className="truncate text-muted">{r.running ? t("sto.state.running") : r.lastResult ? `${r.lastRunAt ? formatTime(r.lastRunAt, lang) + " · " : ""}${r.lastResult}` : "—"}</span> },
    {
      key: "a",
      header: "",
      width: 110,
      render: (r) => (
        <span className="flex gap-1">
          <Button size="icon" variant="ghost" aria-label={t("sto.runNow")} disabled={r.running} onClick={() => void run(() => storageApi.runSchedule(r.id), t("sto.started")).then(() => sch.reload())}>
            <Play className="h-3.5 w-3.5" />
          </Button>
          <Button size="icon" variant="ghost" aria-label={t("common.edit")} onClick={() => setEditing(r)}>
            <Pencil className="h-3.5 w-3.5" />
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label={t("common.delete")}
            onClick={async () => {
              if (await confirm({ title: t("sto.deleteSchedule", { name: r.name }), danger: true, confirmLabel: t("common.delete") })) await run(() => storageApi.deleteSchedule(r.id)).then(() => sch.reload());
            }}
          >
            <Trash2 className="h-3.5 w-3.5" />
          </Button>
        </span>
      ),
    },
  ];

  return (
    <div className="flex flex-col gap-3 pb-16">
      <Card>
        <CardHeader title={t("sto.setScanning")} />
        <CardBody className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
          <Field label={t("sto.defaultLocation")} help={t("sto.defaultLocationHelp")}>
            <div className="flex gap-1">
              <Input value={s.defaultScanLocation} onChange={(e) => set("defaultScanLocation", e.target.value)} placeholder={t("sto.systemDrive")} />
              <Button size="icon" variant="outline" aria-label={t("sto.addFolder")} onClick={async () => { const f = await pickFolder(); if (f) set("defaultScanLocation", f); }}>
                <FolderOpen className="h-4 w-4" />
              </Button>
            </div>
          </Field>
          <Field label={t("sto.defaultScanType")}>
            <Select value={s.defaultScanType} onChange={(v) => set("defaultScanType", v)} options={[{ value: "quick", label: t("sto.scanQuick") }, { value: "full", label: t("sto.scanFull") }]} />
          </Field>
          <Num label={t("sto.concurrency")} value={s.scanConcurrency} onChange={(v) => set("scanConcurrency", v)} min={0} max={8} help={t("sto.concurrencyHelp")} />
          <Field label={t("sto.priority")}>
            <Select value={s.scanPriority} onChange={(v) => set("scanPriority", v)} options={[{ value: "low", label: t("sto.prioLow") }, { value: "normal", label: t("sto.prioNormal") }]} />
          </Field>
          <Num label={t("sto.minSizeMb")} value={s.minLargeFileMb} onChange={(v) => set("minLargeFileMb", v)} min={1} max={1048576} />
          <Num label={t("sto.olderThanDays")} value={s.defaultOldFileDays} onChange={(v) => set("defaultOldFileDays", v)} min={1} max={36500} />
          <Num label={t("sto.minSizeKb")} value={s.duplicateMinSizeKb} onChange={(v) => set("duplicateMinSizeKb", v)} min={1} max={10485760} />
          <Num label={t("sto.partialKb")} value={s.duplicatePartialKb} onChange={(v) => set("duplicatePartialKb", v)} min={4} max={16384} />
          <Field label={t("sto.verifyBytes")} help={t("sto.verifyBytesHelp")}>
            <Switch checked={s.duplicateVerifyBytes} onCheckedChange={(v) => set("duplicateVerifyBytes", v)} />
          </Field>
        </CardBody>
      </Card>

      <Card>
        <CardHeader title={t("sto.setSafety")} subtitle={t("sto.setSafetyHint")} />
        <CardBody className="flex flex-col gap-3">
          <Field label={t("sto.protectedDirs")} help={t("sto.protectedDirsHelp")}>
            <div className="flex flex-col gap-1">
              {s.protectedDirectories.map((p) => (
                <div key={p} className="flex items-center gap-2 text-sm">
                  <span className="selectable flex-1 truncate">{p}</span>
                  <Button size="icon" variant="ghost" aria-label={t("common.remove")} onClick={() => set("protectedDirectories", s.protectedDirectories.filter((x) => x !== p))}>
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </div>
              ))}
              <div className="flex gap-1">
                <Input value={newProt} onChange={(e) => setNewProt(e.target.value)} placeholder="D:\\Projects" />
                <Button size="icon" variant="outline" aria-label={t("sto.addFolder")} onClick={async () => { const f = await pickFolder(); if (f) setNewProt(f); }}>
                  <FolderOpen className="h-4 w-4" />
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => {
                    if (newProt.trim() && !s.protectedDirectories.includes(newProt.trim())) set("protectedDirectories", [...s.protectedDirectories, newProt.trim()]);
                    setNewProt("");
                  }}
                >
                  <Plus className="h-3.5 w-3.5" /> {t("common.add")}
                </Button>
              </div>
            </div>
          </Field>
          <div className="text-xs font-medium text-muted">{t("sto.exclusions")}</div>
          <div className="flex flex-wrap gap-1">
            <Select value={exKind} onChange={(v) => setExKind(v as typeof exKind)} options={(["folder", "file", "drive"] as const).map((k) => ({ value: k, label: t(`sto.exk.${k}`) }))} />
            <Input className="w-80" value={exValue} onChange={(e) => setExValue(e.target.value)} placeholder={exKind === "drive" ? "E" : "C:\\…"} />
            {exKind === "folder" && (
              <Button size="icon" variant="outline" aria-label={t("sto.addFolder")} onClick={async () => { const f = await pickFolder(); if (f) setExValue(f); }}>
                <FolderOpen className="h-4 w-4" />
              </Button>
            )}
            <Button size="sm" variant="secondary" onClick={() => void addExclusion()}>
              <Plus className="h-3.5 w-3.5" /> {t("sto.addExclusion")}
            </Button>
          </div>
          <div className="flex h-48 flex-col">
            <DataTable rows={ex.data ?? []} columns={exCols} rowKey={(r) => String(r.id)} emptyTitle={t("sto.noExclusions")} />
          </div>
        </CardBody>
      </Card>

      <Card>
        <CardHeader title={t("sto.setQuarantine")} />
        <CardBody className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
          <Field label={t("sto.qLocation")} help={t("sto.qLocationHelp")}>
            <div className="flex gap-1">
              <Input value={s.quarantineLocation} onChange={(e) => set("quarantineLocation", e.target.value)} placeholder="%LOCALAPPDATA%\\WinCoreManager\\quarantine" />
              <Button size="icon" variant="outline" aria-label={t("sto.addFolder")} onClick={async () => { const f = await pickFolder(); if (f) set("quarantineLocation", f); }}>
                <FolderOpen className="h-4 w-4" />
              </Button>
            </div>
          </Field>
          <Num label={t("sto.qRetention")} value={s.quarantineRetentionDays} onChange={(v) => set("quarantineRetentionDays", v)} min={1} max={3650} />
          <Num label={t("sto.historyRetention")} value={s.historyRetentionDays} onChange={(v) => set("historyRetentionDays", v)} min={7} max={3650} />
        </CardBody>
      </Card>

      <Card>
        <CardHeader title={t("sto.setAlerts")} />
        <CardBody className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
          <Num label={t("sto.healthInterval")} value={s.healthIntervalMin} onChange={(v) => set("healthIntervalMin", v)} min={0} max={10080} help={t("sto.healthIntervalHelp")} />
          <Num label={t("sto.warnFree")} value={s.warningFreePct} onChange={(v) => set("warningFreePct", v)} min={1} max={50} step={0.5} />
          <Num label={t("sto.critFree")} value={s.criticalFreePct} onChange={(v) => set("criticalFreePct", v)} min={0.5} max={50} step={0.5} />
          <Num label={t("sto.usageWarn")} value={s.usageWarningPct} onChange={(v) => set("usageWarningPct", v)} min={50} max={100} />
          <Num label={t("sto.tempWarn")} value={s.tempWarningC} onChange={(v) => set("tempWarningC", v)} min={30} max={100} />
          <Num label={t("sto.tempAccum")} value={s.tempAccumulationMb} onChange={(v) => set("tempAccumulationMb", v)} min={64} max={1048576} />
          <Num label={t("sto.alertCooldown")} value={s.alertCooldownMin} onChange={(v) => set("alertCooldownMin", v)} min={5} max={10080} />
          <Field label={t("sto.notifications")}>
            <Switch checked={s.notifications} onCheckedChange={(v) => set("notifications", v)} />
          </Field>
        </CardBody>
      </Card>

      <Card>
        <CardHeader title={t("sto.setAutomation")} subtitle={t("sto.setAutomationHint")} />
        <CardBody className="flex flex-col gap-3">
          <div className="flex flex-wrap gap-6">
            <label className="flex items-center gap-2 text-sm">
              <Switch checked={s.backgroundScanning} onCheckedChange={(v) => set("backgroundScanning", v)} /> {t("sto.backgroundScanning")}
            </label>
            <label className="flex items-center gap-2 text-sm">
              <Switch checked={s.batteryRestriction} onCheckedChange={(v) => set("batteryRestriction", v)} /> {t("sto.batteryRestriction")}
            </label>
            <label className="flex items-center gap-2 text-sm">
              <Switch checked={s.automaticCleaning} onCheckedChange={(v) => set("automaticCleaning", v)} /> {t("sto.automaticCleaning")}
            </label>
          </div>
          {!s.backgroundScanning && <Notice tone="yellow">{t("sto.schedulesOff")}</Notice>}
          <div className="flex items-center justify-between">
            <div className="text-xs font-medium text-muted">{t("sto.schedules")}</div>
            <Button size="sm" variant="secondary" onClick={() => setEditing({})}>
              <Plus className="h-3.5 w-3.5" /> {t("sto.addSchedule")}
            </Button>
          </div>
          <div className="flex h-48 flex-col">
            <DataTable rows={sch.data ?? []} columns={schCols} rowKey={(r) => String(r.id)} emptyTitle={t("sto.noSchedules")} />
          </div>
        </CardBody>
      </Card>

      <div className="sticky bottom-0 flex flex-wrap items-center justify-end gap-2 rounded-xl border border-border bg-surface p-3 shadow-lg">
        {dirty && <span className="mr-auto text-xs text-warning">{t("sto.unsaved")}</span>}
        <Button variant="ghost" onClick={() => void importCfg()}>
          <Upload className="h-4 w-4" /> {t("sto.import")}
        </Button>
        <Button variant="ghost" onClick={() => void exportCfg()}>
          <Download className="h-4 w-4" /> {t("common.export")}
        </Button>
        <Button variant="outline" onClick={() => void reset()}>
          <RotateCcw className="h-4 w-4" /> {t("sto.reset")}
        </Button>
        <Button onClick={() => void save()} disabled={!dirty}>
          <Save className="h-4 w-4" /> {t("common.save")}
        </Button>
      </div>
      <ScheduleEditor key={editing ? String(editing.id ?? "new") : "none"} value={editing} onClose={() => setEditing(null)} onSaved={() => void sch.reload()} />
    </div>
  );
}
