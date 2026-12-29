import * as React from "react";
import { toast } from "sonner";
import { RefreshCw, Play, Undo2, Info, Search } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { errorText, restoreWithConflict } from "@/hooks/useActions";
import { useT } from "@/locales";
import { Badge, Button, Checkbox, ErrorBox, Input, KV, Loading, PageHeader, Switch } from "@/components/ui";
import { DataTable, type Column, type MenuItem } from "@/components/ui/data-table";
import { Modal, confirm } from "@/components/ui/dialog";
import { ProtectionBadge, RiskBadge, StatusDot } from "@/components/badges";
import type { ActionOutcome, TaskInfo } from "@/types";

export default function Tasks() {
  const t = useT();
  const list = useAsync(() => api.listTasks(), []);
  const [q, setQ] = React.useState("");
  const [hideMs, setHideMs] = React.useState(true);
  const [selected, setSelected] = React.useState<string | null>(null);
  const [info, setInfo] = React.useState<TaskInfo | null>(null);
  const [busy, setBusy] = React.useState<string | null>(null);

  const rows = React.useMemo(() => {
    const s = q.trim().toLowerCase();
    return (list.data ?? []).filter((x) => (!hideMs || !x.path.toLowerCase().startsWith("\\microsoft\\")) && (!s || x.name.toLowerCase().includes(s) || x.path.toLowerCase().includes(s) || (x.action ?? "").toLowerCase().includes(s)));
  }, [list.data, q, hideMs]);

  const report = (r: ActionOutcome) => (r.success ? toast.success : toast.error)(`${r.target}: ${r.message}`);

  const toggle = async (task: TaskInfo, enabled: boolean) => {
    const essential = task.protection.level === "essential";
    if (!enabled && !(await confirm({ title: t("task.disableConfirm", { name: task.name }), body: task.path, warning: essential ? t("proc.essentialWarn") : undefined, requireAck: essential }))) return;
    setBusy(task.path);
    try {
      report(await api.setTaskEnabled(task.path, enabled, true));
      await list.reload();
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(null);
    }
  };

  const columns: Column<TaskInfo>[] = [
    {
      key: "on",
      header: t("common.status"),
      width: 80,
      sortValue: (x) => x.enabled,
      render: (x) => (
        <span onClick={(e) => e.stopPropagation()}>
          <Switch checked={x.enabled} disabled={x.protection.level === "protected" || busy === x.path} onCheckedChange={(v) => void toggle(x, v)} label={x.name} />
        </span>
      ),
    },
    {
      key: "name",
      header: t("common.name"),
      width: "minmax(220px, 1.5fr)",
      sortValue: (x) => x.name,
      render: (x) => (
        <span className="flex items-center gap-2">
          <span className="truncate">{x.name}</span>
          <ProtectionBadge level={x.protection.level} reason={x.protection.reason} />
          {x.logonOrBoot && <Badge tone="cyan">logon/boot</Badge>}
        </span>
      ),
    },
    { key: "state", header: t("common.status"), width: 100, sortValue: (x) => x.status, render: (x) => <StatusDot status={x.status} /> },
    { key: "folder", header: t("task.folder"), width: 200, sortValue: (x) => x.folder, render: (x) => <span className="text-muted">{x.folder}</span> },
    { key: "trig", header: t("task.triggers"), width: 200, render: (x) => <span className="text-muted">{x.triggers.join(", ")}</span> },
    { key: "next", header: t("task.nextRun"), width: 160, sortValue: (x) => x.nextRun, render: (x) => x.nextRun ?? <span className="text-muted">{t("common.na")}</span> },
    { key: "last", header: t("task.lastRun"), width: 160, sortValue: (x) => x.lastRun, render: (x) => x.lastRun ?? <span className="text-muted">{t("common.never")}</span> },
    { key: "res", header: t("task.lastResult"), width: 160, sortValue: (x) => x.lastResult, render: (x) => <span className={x.lastResult !== 0 && x.lastResult !== 0x41303 ? "text-warning" : "text-muted"}>{x.lastResultText}</span> },
    { key: "risk", header: t("common.risk"), width: 80, sortValue: (x) => x.risk, render: (x) => <RiskBadge risk={x.risk} /> },
    { key: "act", header: t("task.action"), width: 360, render: (x) => <code className="font-mono text-xs text-muted">{x.action ?? ""}</code> },
  ];

  const menu = (x: TaskInfo): MenuItem[] => [
    { label: t("common.details"), icon: <Info className="h-3.5 w-3.5" />, onSelect: () => setInfo(x) },
    { label: x.enabled ? t("common.disable") : t("common.enable"), disabled: x.protection.level === "protected", onSelect: () => void toggle(x, !x.enabled), separatorBefore: true },
    {
      label: t("task.run"),
      icon: <Play className="h-3.5 w-3.5" />,
      disabled: !x.enabled || x.protection.level === "protected",
      onSelect: async () => {
        if (!(await confirm({ title: `${t("task.run")}: ${x.name}`, body: x.action ?? x.path }))) return;
        try {
          report(await api.runTask(x.path));
          await list.reload();
        } catch (e) {
          toast.error(errorText(t, e));
        }
      },
    },
    {
      label: t("su.restoreOriginal"),
      icon: <Undo2 className="h-3.5 w-3.5" />,
      onSelect: async () => {
        const r = await restoreWithConflict(t, (force) => api.restoreTask(x.path, force), confirm);
        if (r) report(r);
        void list.reload();
      },
    },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("task.title")}
        subtitle={t("task.subtitle")}
        actions={
          <Button variant="secondary" onClick={() => void list.reload()}>
            <RefreshCw className="h-4 w-4" />
            {t("common.refresh")}
          </Button>
        }
      />
      <div className="flex flex-wrap items-center gap-3">
        <Checkbox checked={hideMs} onChange={setHideMs} label={t("task.hideMicrosoft")} />
        <div className="relative ml-auto w-72">
          <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-muted" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("common.search")} className="pl-8" />
        </div>
      </div>
      {list.error && <ErrorBox message={errorText(t, list.error)} onRetry={list.reload} retryLabel={t("common.retry")} />}
      {list.loading && !list.data ? (
        <Loading label={t("common.loading")} />
      ) : (
        <DataTable rows={rows} columns={columns} rowKey={(x) => x.path} initialSort={{ key: "name", desc: false }} selectedKey={selected} onSelect={(x) => setSelected(x.path)} onActivate={setInfo} contextMenu={menu} emptyTitle={t("common.noResults")} />
      )}
      <div className="text-xs text-muted">{t("common.items", { n: rows.length })}</div>
      {info && (
        <Modal open onOpenChange={(o) => !o && setInfo(null)} title={info.name} description={info.path} wide>
          <KV
            rows={[
              [t("common.description"), info.description ?? t("common.na")],
              [t("task.author"), info.author ?? t("common.na")],
              [t("common.publisher"), info.publisher ?? t("common.na")],
              [t("common.status"), <StatusDot key="s" status={info.status} />],
              [t("task.triggers"), info.triggers.join(", ") || t("common.na")],
              [t("task.nextRun"), info.nextRun ?? t("common.na")],
              [t("task.lastRun"), info.lastRun ?? t("common.never")],
              [t("task.lastResult"), `${info.lastResultText} (0x${(info.lastResult >>> 0).toString(16)})`],
              [t("task.action"), <code key="a" className="font-mono text-xs">{info.action ?? t("common.na")}</code>],
              [t("proc.protection"), info.protection.reason ?? t("common.no")],
            ]}
          />
        </Modal>
      )}
    </div>
  );
}
