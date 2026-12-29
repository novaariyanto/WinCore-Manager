import * as React from "react";
import { Plus, Pencil, Trash2, Pause, Play, Lightbulb, History } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Badge, Button, Card, CardHeader, ErrorBox, Field, Input, Loading, Notice, PageHeader, Select, Switch } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { Modal, confirm } from "@/components/ui/dialog";
import { RiskBadge } from "@/components/badges";
import { formatTime } from "@/utils/format";
import type { AutomationHistoryEntry, Condition, Rule, RuleAction } from "@/types";

const CONDITIONS: Condition[] = ["cpu_above", "ram_above_idle", "process_started", "process_exited", "on_battery", "on_ac"];
const ACTIONS: RuleAction[] = ["notify", "set_priority", "request_close", "apply_profile", "restore_profile"];

const newRule = (exe?: string, path?: string | null): Rule => ({
  id: 0,
  name: exe ? `${exe} rule` : "",
  enabled: false,
  targetExe: exe ?? null,
  targetPath: path ?? null,
  condition: "cpu_above",
  threshold: 50,
  minDurationSecs: 30,
  action: "notify",
  actionParam: null,
  cooldownSecs: 300,
  maxRetries: 3,
  lastExecutedAt: null,
  executionCount: 0,
  riskLevel: "low",
});

function RuleEditor({ initial, onClose, onSaved }: { initial: Rule; onClose: () => void; onSaved: () => void }) {
  const t = useT();
  const run = useRunner();
  const profiles = useAsync(() => api.listProfiles(), []);
  const [r, setR] = React.useState<Rule>(initial);
  const set = <K extends keyof Rule>(k: K, v: Rule[K]) => setR((o) => ({ ...o, [k]: v }));
  const needsTarget = r.condition !== "on_battery" && r.condition !== "on_ac";
  const hasThreshold = r.condition === "cpu_above" || r.condition === "ram_above_idle";
  const n = (s: string) => (s.trim() === "" ? 0 : Number(s));
  const save = async () => {
    const saved = await run(() => api.saveRule({ ...r, targetExe: r.targetExe?.trim() || null, targetPath: r.targetPath?.trim() || null }), t("common.saved"));
    if (saved) {
      onSaved();
      onClose();
    }
  };
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={r.id ? `${t("common.edit")}: ${r.name}` : t("auto.newRule")}
      wide
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button disabled={!r.name.trim()} onClick={() => void save()}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <div className="grid gap-3 md:grid-cols-2">
        <Field label={t("common.name")}>
          <Input value={r.name} onChange={(e) => set("name", e.target.value)} maxLength={120} />
        </Field>
        <Field label={t("common.enabled")}>
          <Switch checked={r.enabled} onCheckedChange={(v) => set("enabled", v)} label={t("common.enabled")} />
        </Field>
        <Field label={t("auto.condition")}>
          <Select value={r.condition} onChange={(v) => set("condition", v as Condition)} options={CONDITIONS.map((c) => ({ value: c, label: t(`cond.${c}`) }))} />
        </Field>
        {hasThreshold && (
          <Field label={`${t("auto.threshold")} (${r.condition === "cpu_above" ? "%" : "MB"})`}>
            <Input type="number" value={r.threshold ?? ""} onChange={(e) => set("threshold", e.target.value === "" ? null : Number(e.target.value))} />
          </Field>
        )}
        {needsTarget && (
          <>
            <Field label={t("auto.target")}>
              <Input value={r.targetExe ?? ""} onChange={(e) => set("targetExe", e.target.value)} placeholder="app.exe" />
            </Field>
            <Field label={t("wl.exePath")}>
              <Input value={r.targetPath ?? ""} onChange={(e) => set("targetPath", e.target.value)} placeholder="C:\\Program Files\\App\\app.exe" />
            </Field>
          </>
        )}
        <Field label={t("auto.duration")}>
          <Input type="number" min={0} value={r.minDurationSecs} onChange={(e) => set("minDurationSecs", n(e.target.value))} />
        </Field>
        <Field label={t("auto.action")}>
          <Select value={r.action} onChange={(v) => setR((o) => ({ ...o, action: v as RuleAction, actionParam: v === "set_priority" ? "below_normal" : v === "apply_profile" ? "balanced" : null }))} options={ACTIONS.map((a) => ({ value: a, label: t(`act.${a}`) }))} />
        </Field>
        {r.action === "set_priority" && (
          <Field label={t("proc.priority")}>
            <Select value={r.actionParam ?? "below_normal"} onChange={(v) => set("actionParam", v)} options={(["idle", "below_normal", "normal", "above_normal"] as const).map((p) => ({ value: p, label: t(`priority.${p}`) }))} />
          </Field>
        )}
        {r.action === "apply_profile" && (
          <Field label={t("topbar.profile")}>
            <Select value={r.actionParam ?? "balanced"} onChange={(v) => set("actionParam", v)} options={(profiles.data ?? []).map((p) => ({ value: p.key, label: p.name }))} />
          </Field>
        )}
        <Field label={t("auto.cooldown")}>
          <Input type="number" min={10} value={r.cooldownSecs} onChange={(e) => set("cooldownSecs", n(e.target.value))} />
        </Field>
        <Field label={t("auto.retries")}>
          <Input type="number" min={1} max={20} value={r.maxRetries} onChange={(e) => set("maxRetries", n(e.target.value))} />
        </Field>
      </div>
      {r.action === "request_close" && (
        <div className="mt-3">
          <Notice tone="yellow">{t("auto.closeNote")}</Notice>
        </div>
      )}
    </Modal>
  );
}

export default function Automation() {
  const t = useT();
  const run = useRunner();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const enabled = useAppStore((s) => s.settings?.automationEnabled ?? false);
  const { automationPaused, setAutomationPaused, consumeAction, handoff, setHandoff, navigate } = useAppStore();
  const rules = useAsync(() => api.listRules(), [], 10_000);
  const history = useAsync(() => api.automationHistory(200), [], 10_000);
  const [editing, setEditing] = React.useState<Rule | null>(null);

  React.useEffect(() => {
    if (consumeAction("automation") === "new_rule") {
      setEditing(newRule(handoff?.exeName, handoff?.exePath));
      setHandoff(null);
    }
  }, [consumeAction, handoff, setHandoff]);

  const ruleName = (id: number) => rules.data?.find((r) => r.id === id)?.name ?? `#${id}`;

  const cols: Column<Rule>[] = [
    {
      key: "on",
      header: t("common.enabled"),
      width: 80,
      sortValue: (r) => r.enabled,
      render: (r) => (
        <span onClick={(e) => e.stopPropagation()}>
          <Switch
            checked={r.enabled}
            label={r.name}
            onCheckedChange={async (v) => {
              await run(() => api.saveRule({ ...r, enabled: v }));
              void rules.reload();
            }}
          />
        </span>
      ),
    },
    { key: "name", header: t("common.name"), width: "minmax(180px, 1.3fr)", sortValue: (r) => r.name, render: (r) => r.name },
    { key: "cond", header: t("auto.condition"), width: 200, render: (r) => `${t(`cond.${r.condition}`)}${r.threshold != null && (r.condition === "cpu_above" || r.condition === "ram_above_idle") ? ` ${r.threshold}` : ""}` },
    { key: "target", header: t("auto.target"), width: 160, render: (r) => r.targetExe ?? r.targetPath ?? "—" },
    { key: "act", header: t("auto.action"), width: 190, render: (r) => `${t(`act.${r.action}`)}${r.actionParam ? `: ${r.actionParam}` : ""}` },
    { key: "risk", header: t("common.risk"), width: 80, sortValue: (r) => r.riskLevel, render: (r) => <RiskBadge risk={r.riskLevel} /> },
    { key: "n", header: t("auto.executions"), width: 90, align: "right", sortValue: (r) => r.executionCount, render: (r) => r.executionCount },
    { key: "last", header: t("auto.lastRun"), width: 170, sortValue: (r) => r.lastExecutedAt ?? 0, render: (r) => (r.lastExecutedAt ? formatTime(r.lastExecutedAt, lang) : t("common.never")) },
    {
      key: "ops",
      header: "",
      width: 80,
      render: (r) => (
        <span className="flex gap-0.5">
          <Button size="icon" variant="ghost" aria-label={t("common.edit")} onClick={() => setEditing(r)}>
            <Pencil className="h-3.5 w-3.5" />
          </Button>
          <Button
            size="icon"
            variant="ghost"
            aria-label={t("common.delete")}
            onClick={async () => {
              if (await confirm({ title: `${t("common.delete")}: ${r.name}?`, danger: true, confirmLabel: t("common.delete") })) {
                await run(() => api.deleteRule(r.id));
                void rules.reload();
              }
            }}
          >
            <Trash2 className="h-3.5 w-3.5 text-danger" />
          </Button>
        </span>
      ),
    },
  ];

  const hcols: Column<AutomationHistoryEntry>[] = [
    { key: "t", header: t("common.time"), width: 170, sortValue: (h) => h.executedAt, render: (h) => formatTime(h.executedAt, lang) },
    { key: "r", header: t("nav.automation"), width: 180, render: (h) => ruleName(h.ruleId) },
    { key: "a", header: t("auto.action"), width: 140, render: (h) => h.action },
    { key: "tg", header: t("log.target"), width: 160, render: (h) => h.target ?? "" },
    { key: "res", header: t("common.result"), width: 90, render: (h) => <Badge tone={h.result === "success" ? "green" : h.result === "blocked" ? "yellow" : "red"}>{h.result}</Badge> },
    { key: "m", header: t("common.details"), width: "minmax(200px, 2fr)", render: (h) => <span className="text-muted">{h.message ?? ""}</span> },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("auto.title")}
        subtitle={t("auto.subtitle")}
        actions={
          <>
            <Button
              variant="secondary"
              disabled={!enabled}
              onClick={async () => {
                await run(() => api.setAutomationPaused(!automationPaused));
                setAutomationPaused(!automationPaused);
              }}
            >
              {automationPaused ? <Play className="h-4 w-4" /> : <Pause className="h-4 w-4" />}
              {automationPaused ? t("auto.resume") : t("auto.pause")}
            </Button>
            <Button
              variant="secondary"
              onClick={async () => {
                const ex = await run(() => api.automationExamples());
                if (!ex) return;
                for (const r of ex) await run(() => api.saveRule({ ...r, enabled: false }));
                void rules.reload();
              }}
            >
              <Lightbulb className="h-4 w-4" />
              {t("auto.examples")}
            </Button>
            <Button onClick={() => setEditing(newRule())}>
              <Plus className="h-4 w-4" />
              {t("auto.newRule")}
            </Button>
          </>
        }
      />
      {!enabled && (
        <Notice tone="yellow">
          {t("auto.globalOff")}{" "}
          <button type="button" className="font-medium text-primary underline" onClick={() => navigate("settings")}>
            {t("nav.settings")}
          </button>
        </Notice>
      )}
      <Notice>{t("auto.closeNote")}</Notice>
      {rules.error && <ErrorBox message={errorText(t, rules.error)} onRetry={rules.reload} retryLabel={t("common.retry")} />}
      {rules.loading && !rules.data ? <Loading label={t("common.loading")} /> : <DataTable rows={rules.data ?? []} columns={cols} rowKey={(r) => String(r.id)} onActivate={setEditing} emptyTitle={t("common.noData")} className="min-h-[200px]" />}
      <Card className="flex min-h-[240px] flex-1 flex-col">
        <CardHeader title={t("auto.history")} icon={<History className="h-4 w-4" />} />
        <div className="flex min-h-0 flex-1 flex-col p-2">
          <DataTable rows={history.data ?? []} columns={hcols} rowKey={(h) => String(h.id)} initialSort={{ key: "t", desc: true }} emptyTitle={t("common.noData")} />
        </div>
      </Card>
      {editing && <RuleEditor initial={editing} onClose={() => setEditing(null)} onSaved={() => void rules.reload()} />}
    </div>
  );
}
