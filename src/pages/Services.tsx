import * as React from "react";
import { toast } from "sonner";
import { RefreshCw, Play, Square, RotateCcw, Pause, PlayCircle, Settings2, Undo2, Search, Info } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { errorText, restoreWithConflict } from "@/hooks/useActions";
import { useT } from "@/locales";
import { Badge, Button, Checkbox, ErrorBox, Input, KV, Loading, Notice, PageHeader, Select, Tabs } from "@/components/ui";
import { DataTable, type Column, type MenuItem } from "@/components/ui/data-table";
import { Modal, confirm } from "@/components/ui/dialog";
import { ProtectionBadge, RiskBadge, StatusDot } from "@/components/badges";
import type { ServiceImpact, ServiceInfo, StartType } from "@/types";

type Filter = "all" | "running" | "stopped" | "third" | "protected";
type Change = { kind: "action"; action: string } | { kind: "start_type"; startType: StartType };
const START_TYPES: StartType[] = ["automatic", "automatic_delayed", "manual", "disabled"];

function ChangeDialog({ svc, change, onClose, onDone }: { svc: ServiceInfo; change: Change; onClose: () => void; onDone: () => void }) {
  const t = useT();
  const [startType, setStartType] = React.useState<StartType>(change.kind === "start_type" ? change.startType : svc.startType);
  const previewAction = change.kind === "action" ? change.action : startType === "disabled" ? "disable" : startType;
  const preview = useAsync<ServiceImpact>(() => api.previewServiceChange(svc.name, previewAction), [svc.name, previewAction]);
  const [ack, setAck] = React.useState(false);
  const [busy, setBusy] = React.useState(false);
  const p = preview.data;
  const needsAck = !!p && (p.risk === "high" || p.risk === "medium" || p.affectedDependents.length > 0 || svc.protection.level === "essential");
  const label = change.kind === "action" ? t(`svc.${change.action}` as "svc.start") : t("svc.changeStartType");

  const execute = async () => {
    setBusy(true);
    try {
      const r = change.kind === "action" ? await api.serviceAction(svc.name, change.action, true) : await api.setServiceStartType(svc.name, startType, true);
      if (r.success) toast.success(t("svc.done", { name: svc.displayName, msg: r.message }));
      else toast.error(t("svc.done", { name: svc.displayName, msg: r.message }));
      onDone();
      onClose();
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={t("svc.previewTitle", { action: label, name: svc.displayName })}
      description={svc.name}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant={p?.risk === "high" ? "danger" : "default"} disabled={!p?.allowed || (needsAck && !ack)} loading={busy} onClick={() => void execute()}>
            {label}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {change.kind === "start_type" && (
          <Select value={startType} onChange={(v) => setStartType(v as StartType)} options={START_TYPES.map((s) => ({ value: s, label: t(`start.${s}`) }))} label={t("svc.startType")} />
        )}
        {preview.loading && <Loading label={t("common.loading")} />}
        {preview.error && <ErrorBox message={errorText(t, preview.error)} />}
        {p && (
          <>
            {!p.allowed && (
              <Notice tone="red">
                <b>{t("svc.blocked")}:</b> {p.blockedReason}
              </Notice>
            )}
            <KV
              rows={[
                [t("common.status"), <StatusDot key="s" status={p.service.status} />],
                [t("svc.startType"), t(`start.${p.service.startType}`)],
                [t("common.risk"), <RiskBadge key="r" risk={p.risk} />],
                [t("svc.impact"), p.impact],
                [t("svc.affected"), p.affectedDependents.length ? p.affectedDependents.join(", ") : t("common.na")],
                [t("svc.dependencies"), p.service.dependencies.join(", ") || t("common.na")],
                [t("common.requiresAdmin"), p.requiresAdmin ? t("common.yes") : t("common.no")],
              ]}
            />
            {p.service.sharedProcess && <Notice>{t("svc.sharedHost")}</Notice>}
            <Notice tone="green">{t("svc.backupNote")}</Notice>
            {needsAck && p.allowed && <Checkbox checked={ack} onChange={setAck} label={t("proc.ack")} />}
          </>
        )}
      </div>
    </Modal>
  );
}

export default function Services() {
  const t = useT();
  const list = useAsync(() => api.listServices(), [], 10_000);
  const [filter, setFilter] = React.useState<Filter>("all");
  const [q, setQ] = React.useState("");
  const [selected, setSelected] = React.useState<string | null>(null);
  const [change, setChange] = React.useState<{ svc: ServiceInfo; change: Change } | null>(null);
  const [info, setInfo] = React.useState<ServiceInfo | null>(null);

  const rows = React.useMemo(() => {
    const s = q.trim().toLowerCase();
    return (list.data ?? []).filter((v) => {
      if (filter === "running" && v.status !== "running") return false;
      if (filter === "stopped" && v.status !== "stopped") return false;
      if (filter === "third" && (v.publisher ?? "").toLowerCase().includes("microsoft")) return false;
      if (filter === "protected" && v.protection.level === "none") return false;
      return !s || v.name.toLowerCase().includes(s) || v.displayName.toLowerCase().includes(s) || (v.description ?? "").toLowerCase().includes(s);
    });
  }, [list.data, filter, q]);

  const columns: Column<ServiceInfo>[] = [
    {
      key: "display",
      header: t("svc.displayName"),
      width: "minmax(240px, 2fr)",
      sortValue: (s) => s.displayName,
      render: (s) => (
        <span className="flex items-center gap-2">
          <span className="truncate">{s.displayName}</span>
          <ProtectionBadge level={s.protection.level} reason={s.protection.reason} />
        </span>
      ),
    },
    { key: "name", header: t("common.name"), width: 160, sortValue: (s) => s.name, render: (s) => <span className="text-muted">{s.name}</span> },
    { key: "status", header: t("common.status"), width: 110, sortValue: (s) => s.status, render: (s) => <StatusDot status={s.status} /> },
    { key: "start", header: t("svc.startType"), width: 150, sortValue: (s) => s.startType, render: (s) => t(`start.${s.startType}`) },
    { key: "pid", header: "PID", width: 70, align: "right", sortValue: (s) => s.pid ?? 0, render: (s) => s.pid || "" },
    { key: "risk", header: t("common.risk"), width: 80, sortValue: (s) => s.risk, render: (s) => <RiskBadge risk={s.risk} /> },
    { key: "pub", header: t("common.publisher"), width: 170, sortValue: (s) => s.publisher, render: (s) => s.publisher ?? <span className="text-muted">{t("common.na")}</span> },
    { key: "acct", header: t("svc.account"), width: 160, sortValue: (s) => s.account, render: (s) => <span className="text-muted">{s.account ?? t("common.na")}</span> },
    { key: "desc", header: t("common.description"), width: 360, render: (s) => <span className="text-muted">{s.description ?? ""}</span> },
  ];

  const menu = (s: ServiceInfo): MenuItem[] => {
    const prot = s.protection.level === "protected";
    const open = (c: Change) => setChange({ svc: s, change: c });
    return [
      { label: t("common.details"), icon: <Info className="h-3.5 w-3.5" />, onSelect: () => setInfo(s) },
      { label: t("svc.start"), icon: <Play className="h-3.5 w-3.5" />, disabled: s.status === "running" || s.startType === "disabled", onSelect: () => open({ kind: "action", action: "start" }), separatorBefore: true },
      { label: t("svc.stop"), icon: <Square className="h-3.5 w-3.5" />, disabled: prot || s.status !== "running" || !s.canStop, danger: true, onSelect: () => open({ kind: "action", action: "stop" }) },
      { label: t("svc.restart"), icon: <RotateCcw className="h-3.5 w-3.5" />, disabled: prot || s.status !== "running" || !s.canStop, onSelect: () => open({ kind: "action", action: "restart" }) },
      { label: t("svc.pause"), icon: <Pause className="h-3.5 w-3.5" />, disabled: prot || s.status !== "running" || !s.canPause, onSelect: () => open({ kind: "action", action: "pause" }) },
      { label: t("svc.resume"), icon: <PlayCircle className="h-3.5 w-3.5" />, disabled: s.status !== "paused", onSelect: () => open({ kind: "action", action: "resume" }) },
      { label: t("svc.changeStartType"), icon: <Settings2 className="h-3.5 w-3.5" />, disabled: prot || s.startType === "boot" || s.startType === "system", onSelect: () => open({ kind: "start_type", startType: s.startType }), separatorBefore: true },
      {
        label: t("svc.restoreConfig"),
        icon: <Undo2 className="h-3.5 w-3.5" />,
        onSelect: async () => {
          const r = await restoreWithConflict(t, (force) => api.restoreService(s.name, force), confirm);
          if (r) (r.success ? toast.success : toast.error)(t("svc.done", { name: s.displayName, msg: r.message }));
          void list.reload();
        },
      },
    ];
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("svc.title")}
        subtitle={t("svc.subtitle")}
        actions={
          <Button variant="secondary" onClick={() => void list.reload()}>
            <RefreshCw className="h-4 w-4" />
            {t("common.refresh")}
          </Button>
        }
      />
      <div className="flex flex-wrap items-center gap-2">
        <Tabs
          value={filter}
          onValueChange={(v) => setFilter(v as Filter)}
          items={[
            { value: "all", label: t("common.all") },
            { value: "running", label: t("svc.filter.running") },
            { value: "stopped", label: t("svc.filter.stopped") },
            { value: "third", label: t("svc.filter.third") },
            { value: "protected", label: t("svc.filter.protected") },
          ]}
        />
        <div className="relative ml-auto w-72">
          <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-muted" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("common.search")} className="pl-8" />
        </div>
      </div>
      {list.error && <ErrorBox message={errorText(t, list.error)} onRetry={list.reload} retryLabel={t("common.retry")} />}
      {list.loading && !list.data ? (
        <Loading label={t("common.loading")} />
      ) : (
        <DataTable
          rows={rows}
          columns={columns}
          rowKey={(s) => s.name}
          initialSort={{ key: "display", desc: false }}
          selectedKey={selected}
          onSelect={(s) => setSelected(s.name)}
          onActivate={(s) => setInfo(s)}
          contextMenu={menu}
          emptyTitle={t("common.noResults")}
        />
      )}
      <div className="text-xs text-muted">{t("common.items", { n: rows.length })}</div>
      {change && <ChangeDialog svc={change.svc} change={change.change} onClose={() => setChange(null)} onDone={() => void list.reload()} />}
      {info && (
        <Modal open onOpenChange={(o) => !o && setInfo(null)} title={info.displayName} description={info.name} wide>
          <KV
            rows={[
              [t("common.description"), info.description ?? t("common.na")],
              [t("common.status"), <StatusDot key="s" status={info.status} />],
              [t("svc.startType"), t(`start.${info.startType}`)],
              [t("svc.binary"), <code key="b" className="font-mono text-xs">{info.binaryPath ?? t("common.na")}</code>],
              [t("svc.account"), info.account ?? t("common.na")],
              [t("common.publisher"), info.publisher ?? t("common.na")],
              ["PID", info.pid ? String(info.pid) : t("common.na")],
              [t("svc.dependencies"), info.dependencies.join(", ") || t("common.na")],
              [t("svc.dependents"), info.dependents.join(", ") || t("common.na")],
              [t("proc.protection"), info.protection.level === "none" ? t("common.no") : <span key="p">{info.protection.reason}</span>],
              [t("common.risk"), <RiskBadge key="r" risk={info.risk} />],
            ]}
          />
          {info.sharedProcess && (
            <div className="mt-3">
              <Notice>{t("svc.sharedHost")}</Notice>
            </div>
          )}
          {info.protection.suspicious && (
            <div className="mt-3">
              <Badge tone="red">suspicious</Badge>
            </div>
          )}
        </Modal>
      )}
    </div>
  );
}
