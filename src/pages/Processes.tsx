import * as React from "react";
import { toast } from "sonner";
import { RefreshCw, Download, XCircle, GitBranch, RotateCcw, Pause, Play, Gauge, Cpu, FolderOpen, ShieldPlus, Workflow, BadgeCheck, Info, Search } from "lucide-react";
import { api, refOf } from "@/services/api";
import { pickSavePath, stamp } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT, type TFn } from "@/locales";
import { Badge, Button, Checkbox, ErrorBox, Input, KV, Loading, Notice, PageHeader, Select, Tabs } from "@/components/ui";
import { DataTable, type Column, type MenuItem } from "@/components/ui/data-table";
import { Modal, confirm } from "@/components/ui/dialog";
import { SafetyBadge, SignatureBadge, ProtectionBadge, StatusDot } from "@/components/badges";
import { ProcessIcon } from "@/components/process-icon";
import { formatBytes, formatDuration, formatPct, formatRate, formatTime, maskToCpuList } from "@/utils/format";
import type { ProcessDetails, ProcessInfo } from "@/types";

type Filter = "all" | "apps" | "background" | "heavy" | "unknown" | "protected";
const PRIORITIES = ["idle", "below_normal", "normal", "above_normal", "high"] as const;

function matches(p: ProcessInfo, f: Filter): boolean {
  switch (f) {
    case "apps":
      return p.hasWindow;
    case "background":
      return !p.hasWindow && !p.classification.protected && p.sessionId !== 0;
    case "heavy":
      return p.classification.safety === "resource_intensive";
    case "unknown":
      return p.classification.safety === "unknown";
    case "protected":
      return p.classification.protected;
    default:
      return true;
  }
}

/** Shared end-process flow: confirm → graceful → (force | elevate) with real backend results. */
export async function endProcessFlow(t: TFn, p: ProcessInfo, tree: boolean, onDone: () => void): Promise<void> {
  if (p.classification.protected) {
    toast.error(t("proc.protectedBlocked", { name: p.name }));
    return;
  }
  const essential = p.classification.safety === "essential";
  const unknown = p.classification.safety === "unknown";
  const ok = await confirm({
    title: tree ? `${t("proc.endTree")}: ${p.name}` : t("proc.endConfirmTitle", { name: p.name }),
    body: t("proc.endConfirmBody"),
    warning: essential ? t("proc.essentialWarn") : unknown ? t("proc.unknownWarn") : undefined,
    requireAck: essential || unknown,
    danger: true,
    confirmLabel: tree ? t("proc.endTree") : t("proc.end"),
  });
  if (!ok) return;
  const ref = refOf(p);
  try {
    if (tree) {
      const res = await api.endProcessTree(ref, false, true);
      const okN = res.filter((r) => r.success).length;
      const fail = res.filter((r) => !r.success);
      if (fail.length === 0) toast.success(t("bg.closedResult", { ok: okN, fail: 0 }));
      else {
        toast.warning(t("bg.closedResult", { ok: okN, fail: fail.length }), { description: fail.map((f) => `${f.target}: ${f.message}`).join("\n") });
        if (await confirm({ title: t("proc.needsForce", { name: p.name }), body: t("proc.needsForceBody"), danger: true, confirmLabel: t("proc.forceEnd") })) {
          const r2 = await api.endProcessTree(ref, true, true);
          toast.info(t("bg.closedResult", { ok: r2.filter((r) => r.success).length, fail: r2.filter((r) => !r.success).length }));
        }
      }
      onDone();
      return;
    }
    let r = await api.endProcess(ref, false, true);
    if (r.result === "needs_force") {
      if (!(await confirm({ title: t("proc.needsForce", { name: p.name }), body: t("proc.needsForceBody"), danger: true, confirmLabel: t("proc.forceEnd") }))) return;
      r = await api.endProcess(ref, true, true);
    }
    if (r.result === "needs_elevation") {
      if (!(await confirm({ title: t("proc.needsElevation"), body: r.message, confirmLabel: t("proc.elevateEnd") }))) return;
      r = await api.endProcessElevated(ref, true);
    }
    if (r.result === "closed") toast.success(t("proc.closed", { name: p.name }));
    else if (r.result === "terminated") toast.success(t("proc.terminated", { name: p.name }));
    else toast.info(r.message);
    onDone();
  } catch (e) {
    toast.error(errorText(t, e));
  }
}

function AffinityDialog({ proc, details, onClose }: { proc: ProcessInfo; details: ProcessDetails; onClose: () => void }) {
  const t = useT();
  const run = useRunner();
  const sysCpus = maskToCpuList(details.systemAffinity ?? 0);
  const [sel, setSel] = React.useState<Set<number>>(new Set(maskToCpuList(details.affinity ?? 0)));
  const mask = [...sel].reduce((m, i) => m | (1n << BigInt(i)), 0n);
  const apply = async () => {
    const essential = proc.classification.safety === "essential";
    if (essential && !(await confirm({ title: t("proc.setAffinity"), warning: t("proc.essentialWarn"), requireAck: true }))) return;
    const r = await run(() => api.setProcessAffinity(refOf(proc), mask.toString(), true), t("proc.affinityChanged"));
    if (r !== undefined) onClose();
  };
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={t("proc.affinityTitle", { name: proc.name })}
      description={t("proc.affinityHelp")}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button disabled={sel.size === 0} onClick={() => void apply()}>
            {t("common.apply")}
          </Button>
        </>
      }
    >
      <Checkbox className="mb-3" checked={sel.size === sysCpus.length} onChange={(v) => setSel(new Set(v ? sysCpus : []))} label={t("proc.selectAll")} />
      <div className="grid grid-cols-4 gap-2 sm:grid-cols-6">
        {sysCpus.map((c) => (
          <Checkbox
            key={c}
            checked={sel.has(c)}
            onChange={(v) => {
              const n = new Set(sel);
              if (v) n.add(c);
              else n.delete(c);
              setSel(n);
            }}
            label={`CPU ${c}`}
          />
        ))}
      </div>
    </Modal>
  );
}

function PriorityDialog({ proc, onClose, onDone }: { proc: ProcessInfo; onClose: () => void; onDone: () => void }) {
  const t = useT();
  const run = useRunner();
  const [val, setVal] = React.useState(proc.priority && PRIORITIES.includes(proc.priority as (typeof PRIORITIES)[number]) ? proc.priority : "normal");
  const apply = async () => {
    const essential = proc.classification.safety === "essential";
    if (essential && !(await confirm({ title: t("proc.setPriority"), warning: t("proc.essentialWarn"), requireAck: true }))) return;
    const prev = await run(() => api.setProcessPriority(refOf(proc), val, true));
    if (prev !== undefined) {
      toast.success(t("proc.priorityChanged", { from: t(`priority.${prev}` as "priority.normal"), to: t(`priority.${val}` as "priority.normal") }));
      onDone();
      onClose();
    }
  };
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={`${t("proc.setPriority")}: ${proc.name}`}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button onClick={() => void apply()}>{t("common.apply")}</Button>
        </>
      }
    >
      <Select value={val} onChange={setVal} options={PRIORITIES.map((p) => ({ value: p, label: t(`priority.${p}`) }))} className="w-full" label={t("proc.priority")} />
      {val === "high" && (
        <div className="mt-3">
          <Notice tone="yellow">{t("proc.essentialWarn")}</Notice>
        </div>
      )}
    </Modal>
  );
}

function DetailsDialog({ proc, onClose }: { proc: ProcessInfo; onClose: () => void }) {
  const t = useT();
  const d = useAsync(() => api.getProcessDetails(refOf(proc)), [proc.pid, proc.createTime]);
  const [affinity, setAffinity] = React.useState(false);
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  return (
    <Modal open onOpenChange={(o) => !o && onClose()} title={`${proc.name} (PID ${proc.pid})`} description={proc.exePath ?? undefined} wide>
      {d.loading && <Loading label={t("common.loading")} />}
      {d.error && <ErrorBox message={errorText(t, d.error)} />}
      {d.data && (
        <div className="flex flex-col gap-4">
          {!proc.accessible && <Notice tone="yellow">{t("proc.noAccess")}</Notice>}
          <KV
            rows={[
              [t("common.description"), d.data.version.description ?? proc.description ?? t("common.na")],
              [t("proc.company"), d.data.version.company ?? t("common.na")],
              [t("proc.version"), d.data.version.version ?? t("common.na")],
              [t("proc.signature"), <SignatureBadge key="s" sig={d.data.signature} />],
              [t("proc.safety"), <SafetyBadge key="c" safety={proc.classification.safety} />],
              [t("proc.protection"), d.data.protection.level === "none" ? t("common.no") : <ProtectionBadge key="p" level={d.data.protection.level} reason={d.data.protection.reason} />],
              [t("proc.category"), t(`category.${proc.classification.category}` as const)],
              [t("proc.reasons"), proc.classification.reasons.join("; ") || t("common.na")],
              [t("proc.user"), proc.user ?? t("common.na")],
              [t("proc.started"), formatTime(proc.startTime ? proc.startTime * 1000 : null, lang)],
              [t("proc.observed"), formatDuration(d.data.observedSecs)],
              [t("proc.priority"), proc.priority ? t(`priority.${proc.priority}` as "priority.normal") : t("common.na")],
              [t("proc.setAffinity"), d.data.affinity != null ? `${maskToCpuList(d.data.affinity).length} / ${maskToCpuList(d.data.systemAffinity ?? 0).length} CPU` : t("common.na")],
              [t("proc.parent"), d.data.parentName ? `${d.data.parentName} (${proc.ppid})` : t("common.na")],
              [t("proc.children"), d.data.children.length ? d.data.children.map(([pid, n]) => `${n} (${pid})`).join(", ") : t("common.na")],
              [t("proc.services"), proc.services.length ? proc.services.join(", ") : t("common.na")],
              [t("proc.commandLine"), <code key="cl" className="font-mono text-xs">{d.data.commandLine.length ? d.data.commandLine.join(" ") : t("common.na")}</code>],
            ]}
          />
          {proc.accessible && !proc.classification.protected && d.data.affinity != null && (
            <div>
              <Button size="sm" variant="secondary" onClick={() => setAffinity(true)}>
                <Cpu className="h-3.5 w-3.5" />
                {t("proc.setAffinity")}
              </Button>
            </div>
          )}
          {affinity && <AffinityDialog proc={proc} details={d.data} onClose={() => setAffinity(false)} />}
        </div>
      )}
    </Modal>
  );
}

export default function Processes() {
  const t = useT();
  const run = useRunner();
  const { navigate, setHandoff } = useAppStore();
  const refresh = useAppStore((s) => s.settings?.refreshIntervalMs ?? 1000);
  const list = useAsync(() => api.getProcesses(), [], Math.max(1500, refresh));
  const [filter, setFilter] = React.useState<Filter>("all");
  const [q, setQ] = React.useState("");
  const [selected, setSelected] = React.useState<string | null>(null);
  const [details, setDetails] = React.useState<ProcessInfo | null>(null);
  const [priority, setPriority] = React.useState<ProcessInfo | null>(null);
  const [affinityFor, setAffinityFor] = React.useState<{ p: ProcessInfo; d: ProcessDetails } | null>(null);

  const rows = React.useMemo(() => {
    const s = q.trim().toLowerCase();
    return (list.data ?? []).filter((p) => matches(p, filter) && (!s || p.name.toLowerCase().includes(s) || String(p.pid) === s || (p.exePath ?? "").toLowerCase().includes(s) || (p.publisher ?? "").toLowerCase().includes(s)));
  }, [list.data, filter, q]);

  const key = (p: ProcessInfo) => `${p.pid}:${p.createTime}`;
  const reload = () => void api.refreshProcesses().then((d) => list.setData(d)).catch(() => list.reload());

  const columns: Column<ProcessInfo>[] = [
    {
      key: "name",
      header: t("common.name"),
      width: "minmax(220px, 2fr)",
      sortValue: (p) => p.name,
      render: (p) => (
        <span className="flex items-center gap-2">
          <ProcessIcon path={p.exePath} />
          <span className="truncate">{p.name}</span>
          {p.whitelisted && <Badge tone="green">{t("common.whitelisted")}</Badge>}
        </span>
      ),
    },
    { key: "pid", header: t("proc.pid"), width: 70, align: "right", sortValue: (p) => p.pid, render: (p) => p.pid },
    { key: "status", header: t("common.status"), width: 100, sortValue: (p) => p.status, render: (p) => <StatusDot status={p.status} /> },
    { key: "cpu", header: t("proc.cpu"), width: 70, align: "right", sortValue: (p) => p.cpu, render: (p) => <span className={p.cpu > 50 ? "text-danger" : p.cpu > 15 ? "text-warning" : ""}>{formatPct(p.cpu)}</span> },
    { key: "mem", header: t("proc.memory"), width: 90, align: "right", sortValue: (p) => p.workingSet, render: (p) => formatBytes(p.workingSet) },
    { key: "priv", header: t("proc.private"), width: 90, align: "right", sortValue: (p) => p.privateBytes ?? -1, render: (p) => formatBytes(p.privateBytes) },
    { key: "disk", header: t("proc.disk"), width: 90, align: "right", sortValue: (p) => p.diskReadBps + p.diskWriteBps, render: (p) => formatRate(p.diskReadBps + p.diskWriteBps) },
    { key: "thr", header: t("proc.threads"), width: 70, align: "right", sortValue: (p) => p.threads, render: (p) => p.threads },
    { key: "hnd", header: t("proc.handles"), width: 70, align: "right", sortValue: (p) => p.handles ?? -1, render: (p) => p.handles ?? t("common.na") },
    { key: "safety", header: t("proc.safety"), width: 130, sortValue: (p) => p.classification.safety, render: (p) => <SafetyBadge safety={p.classification.safety} tooltip={p.classification.reasons.join("; ")} /> },
    { key: "cat", header: t("proc.category"), width: 100, sortValue: (p) => p.classification.category, render: (p) => t(`category.${p.classification.category}` as const) },
    { key: "pub", header: t("common.publisher"), width: 170, sortValue: (p) => p.publisher, render: (p) => p.publisher ?? <span className="text-muted">{t("common.na")}</span> },
    { key: "sig", header: t("proc.signature"), width: 150, sortValue: (p) => p.signature.state, render: (p) => <SignatureBadge sig={p.signature} /> },
    { key: "user", header: t("proc.user"), width: 140, sortValue: (p) => p.user, render: (p) => p.user ?? <span className="text-muted">{t("common.na")}</span> },
    { key: "prio", header: t("proc.priority"), width: 100, sortValue: (p) => p.priority, render: (p) => (p.priority ? t(`priority.${p.priority}` as "priority.normal") : t("common.na")) },
    { key: "arch", header: t("proc.arch"), width: 60, sortValue: (p) => p.architecture, render: (p) => p.architecture ?? t("common.na") },
    { key: "path", header: t("common.path"), width: 320, sortValue: (p) => p.exePath, render: (p) => <span className="text-muted">{p.exePath ?? t("common.na")}</span> },
  ];

  const menu = (p: ProcessInfo): MenuItem[] => {
    const prot = p.classification.protected;
    const blocked = prot || !p.accessible;
    return [
      { label: t("proc.properties"), icon: <Info className="h-3.5 w-3.5" />, onSelect: () => setDetails(p) },
      { label: t("proc.end"), icon: <XCircle className="h-3.5 w-3.5" />, danger: true, disabled: prot, onSelect: () => void endProcessFlow(t, p, false, reload), separatorBefore: true },
      { label: t("proc.endTree"), icon: <GitBranch className="h-3.5 w-3.5" />, danger: true, disabled: prot, onSelect: () => void endProcessFlow(t, p, true, reload) },
      {
        label: t("proc.restart"),
        icon: <RotateCcw className="h-3.5 w-3.5" />,
        disabled: blocked || !p.exePath,
        onSelect: async () => {
          const essential = p.classification.safety === "essential" || p.classification.safety === "unknown";
          if (!(await confirm({ title: `${t("proc.restart")}: ${p.name}`, body: t("proc.endConfirmBody"), warning: essential ? t("proc.essentialWarn") : undefined, requireAck: essential }))) return;
          let pid = await run(() => api.restartProcess(refOf(p), false, true));
          if (pid === undefined && (await confirm({ title: t("proc.needsForce", { name: p.name }), body: t("proc.needsForceBody"), danger: true, confirmLabel: t("proc.forceEnd") }))) {
            pid = await run(() => api.restartProcess(refOf(p), true, true));
          }
          if (pid !== undefined) toast.success(t("proc.restarted", { name: p.name, pid }));
          reload();
        },
      },
      {
        label: p.status === "suspended" ? t("proc.resume") : t("proc.suspend"),
        icon: p.status === "suspended" ? <Play className="h-3.5 w-3.5" /> : <Pause className="h-3.5 w-3.5" />,
        disabled: blocked,
        onSelect: async () => {
          if (p.status === "suspended") {
            const n = await run(() => api.resumeProcess(refOf(p)));
            if (n !== undefined) toast.success(t("proc.resumed", { name: p.name, n }));
          } else {
            const essential = p.classification.safety === "essential";
            if (!(await confirm({ title: `${t("proc.suspend")}: ${p.name}`, body: t("proc.suspendWarn"), warning: essential ? t("proc.essentialWarn") : undefined, requireAck: essential }))) return;
            const n = await run(() => api.suspendProcess(refOf(p), true));
            if (n !== undefined) toast.success(t("proc.suspended", { name: p.name, n }));
          }
          reload();
        },
      },
      { label: t("proc.setPriority"), icon: <Gauge className="h-3.5 w-3.5" />, disabled: blocked, onSelect: () => setPriority(p), separatorBefore: true },
      {
        label: t("proc.setAffinity"),
        icon: <Cpu className="h-3.5 w-3.5" />,
        disabled: blocked,
        onSelect: async () => {
          const d = await run(() => api.getProcessDetails(refOf(p)));
          if (d && d.affinity != null) setAffinityFor({ p, d });
          else if (d) toast.error(t("proc.noAccess"));
        },
      },
      { label: t("common.openLocation"), icon: <FolderOpen className="h-3.5 w-3.5" />, disabled: !p.exePath, onSelect: () => p.exePath && void run(() => api.openFileLocation(p.exePath!)), separatorBefore: true },
      {
        label: t("proc.verifySignature"),
        icon: <BadgeCheck className="h-3.5 w-3.5" />,
        disabled: !p.exePath,
        onSelect: async () => {
          const s = await run(() => api.verifySignature(p.exePath!));
          if (s) toast.info(`${p.name}: ${t(`signature.${s.state}` as const)}${s.signer ? ` — ${s.signer}` : ""}${s.catalogSigned ? " (catalog)" : ""}`);
          reload();
        },
      },
      {
        label: t("proc.addWhitelist"),
        icon: <ShieldPlus className="h-3.5 w-3.5" />,
        disabled: p.whitelisted || !p.exePath,
        onSelect: () => void run(() => api.addWhitelist({ exePath: p.exePath, exeName: p.name, publisher: p.publisher ?? null, note: "Added from Processes" }, false), t("wl.added")).then(reload),
      },
      {
        label: t("proc.createRule"),
        icon: <Workflow className="h-3.5 w-3.5" />,
        disabled: prot,
        onSelect: () => {
          setHandoff({ exeName: p.name, exePath: p.exePath });
          navigate("automation", "new_rule");
        },
      },
    ];
  };

  const exportCsv = async () => {
    const path = await pickSavePath(`processes-${stamp()}.csv`, "csv", "CSV");
    if (path) await run(() => api.exportProcessesCsv(path), (n) => t("common.exported", { n }));
  };

  const counts = React.useMemo(() => {
    const all = list.data ?? [];
    const c = (f: Filter) => all.filter((p) => matches(p, f)).length;
    return { all: all.length, apps: c("apps"), background: c("background"), heavy: c("heavy"), unknown: c("unknown"), protected: c("protected") };
  }, [list.data]);

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("proc.title")}
        subtitle={t("proc.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={reload}>
              <RefreshCw className="h-4 w-4" />
              {t("common.refresh")}
            </Button>
            <Button variant="secondary" onClick={() => void exportCsv()}>
              <Download className="h-4 w-4" />
              {t("common.exportCsv")}
            </Button>
          </>
        }
      />
      <div className="flex flex-wrap items-center gap-2">
        <Tabs
          value={filter}
          onValueChange={(v) => setFilter(v as Filter)}
          items={(["all", "apps", "background", "heavy", "unknown", "protected"] as Filter[]).map((f) => ({ value: f, label: `${t(`proc.filter.${f}` as const)} (${counts[f]})` }))}
        />
        <div className="relative ml-auto w-72">
          <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-muted" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("common.search")} className="pl-8" aria-label={t("common.search")} />
        </div>
      </div>
      {list.error && <ErrorBox message={errorText(t, list.error)} onRetry={list.reload} retryLabel={t("common.retry")} />}
      {list.loading && !list.data ? (
        <Loading label={t("common.loading")} />
      ) : (
        <DataTable
          rows={rows}
          columns={columns}
          rowKey={key}
          initialSort={{ key: "cpu", desc: true }}
          selectedKey={selected}
          onSelect={(p) => setSelected(key(p))}
          onActivate={(p) => setDetails(p)}
          contextMenu={menu}
          emptyTitle={t("common.noResults")}
          rowClassName={(p) => (p.classification.protected ? "text-muted" : undefined)}
        />
      )}
      <div className="text-xs text-muted">{t("common.items", { n: rows.length })}</div>
      {details && <DetailsDialog proc={details} onClose={() => setDetails(null)} />}
      {priority && <PriorityDialog proc={priority} onClose={() => setPriority(null)} onDone={reload} />}
      {affinityFor && <AffinityDialog proc={affinityFor.p} details={affinityFor.d} onClose={() => setAffinityFor(null)} />}
    </div>
  );
}
