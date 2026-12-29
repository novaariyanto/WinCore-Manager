import * as React from "react";
import { toast } from "sonner";
import { ScanSearch, Sparkles, ShieldCheck, ArrowRight, History } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Badge, Button, Card, CardBody, CardHeader, Checkbox, ErrorBox, Loading, Notice, PageHeader, Spinner } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { confirm } from "@/components/ui/dialog";
import { RiskBadge } from "@/components/badges";
import { formatBytes, formatPct, formatTime } from "@/utils/format";
import type { HistoryRow, Plan, PlanItem, RunResult } from "@/types";

function Delta({ before, after, kind }: { before: number; after: number; kind: "pct" | "bytes" }) {
  const d = after - before;
  const good = d <= 0;
  const fmt = (v: number) => (kind === "pct" ? formatPct(v) : formatBytes(v));
  return (
    <div className="flex items-center gap-2 text-sm tabular">
      <span>{fmt(before)}</span>
      <ArrowRight className="h-3.5 w-3.5 text-muted" />
      <span>{fmt(after)}</span>
      <Badge tone={Math.abs(d) < (kind === "pct" ? 0.5 : 1024 * 1024) ? "neutral" : good ? "green" : "yellow"}>
        {d > 0 ? "+" : ""}
        {kind === "pct" ? `${d.toFixed(1)} pt` : formatBytes(d)}
      </Badge>
    </div>
  );
}

export default function Optimizer() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const consumeAction = useAppStore((s) => s.consumeAction);
  const [plan, setPlan] = React.useState<Plan | null>(null);
  const [sel, setSel] = React.useState<Set<string>>(new Set());
  const [scanning, setScanning] = React.useState(false);
  const [executing, setExecuting] = React.useState(false);
  const [allowForce, setAllowForce] = React.useState(false);
  const [result, setResult] = React.useState<RunResult | null>(null);
  const [error, setError] = React.useState<string | null>(null);
  const history = useAsync(() => api.optimizerHistory(20), []);

  const scan = React.useCallback(async () => {
    setScanning(true);
    setError(null);
    setResult(null);
    try {
      const p = await api.optimizerScan();
      setPlan(p);
      setSel(new Set(p.items.filter((i) => i.selected).map((i) => i.id)));
    } catch (e) {
      setError(errorText(t, e));
    } finally {
      setScanning(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  React.useEffect(() => {
    const a = consumeAction("optimizer");
    if (a === "quick_scan" || a === "smart_optimize") void scan();
  }, [consumeAction, scan]);

  const chosen = (plan?.items ?? []).filter((i) => sel.has(i.id));
  const estRam = chosen.reduce((s, i) => s + i.estRamBytes, 0);

  const execute = async () => {
    if (!plan || !chosen.length) return;
    const highRisk = chosen.some((i) => i.risk === "high" || i.risk === "critical");
    const ok = await confirm({
      title: t("opt.confirmTitle", { n: chosen.length }),
      body: `${t("opt.confirmBody")}\n\n${chosen.map((i) => `• ${t(`opt.kind.${i.kind}`)}: ${i.title}`).join("\n")}`,
      warning: allowForce ? t("proc.needsForceBody") : undefined,
      requireAck: highRisk || allowForce,
      danger: allowForce,
    });
    if (!ok) return;
    setExecuting(true);
    try {
      const r = await api.optimizerExecute({ items: chosen, allowForce, profile: plan.profile });
      setResult(r);
      setPlan(null);
      toast.success(t("common.done"));
      void history.reload();
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setExecuting(false);
    }
  };

  const columns: Column<PlanItem>[] = [
    { key: "kind", header: t("common.type"), width: 140, sortValue: (i) => i.kind, render: (i) => <Badge tone={i.kind === "close_app" ? "cyan" : "blue"}>{t(`opt.kind.${i.kind}`)}</Badge> },
    { key: "title", header: t("common.name"), width: "minmax(200px, 1.3fr)", sortValue: (i) => i.title, render: (i) => i.title },
    { key: "reason", header: t("common.recommendation"), width: "minmax(240px, 2fr)", render: (i) => <span className="text-muted">{i.reason}</span> },
    { key: "impact", header: t("svc.impact"), width: 200, render: (i) => <span className="text-muted">{i.impact}</span> },
    { key: "ram", header: t("proc.memory"), width: 90, align: "right", sortValue: (i) => i.estRamBytes, render: (i) => (i.estRamBytes ? formatBytes(i.estRamBytes) : "") },
    { key: "risk", header: t("common.risk"), width: 80, sortValue: (i) => i.risk, render: (i) => <RiskBadge risk={i.risk} /> },
    { key: "uac", header: "UAC", width: 60, render: (i) => (i.requiresAdmin ? <Badge tone="yellow">UAC</Badge> : null) },
  ];

  const histCols: Column<HistoryRow>[] = [
    { key: "t", header: t("common.time"), width: 180, sortValue: (h) => h.startedAt, render: (h) => formatTime(h.startedAt, lang) },
    { key: "p", header: t("topbar.profile"), width: 110, render: (h) => h.profileKey ?? "" },
    { key: "cpu", header: t("opt.cpuChange"), width: 150, render: (h) => (h.cpuBefore != null && h.cpuAfter != null ? `${formatPct(h.cpuBefore)} → ${formatPct(h.cpuAfter)}` : t("common.na")) },
    { key: "ram", header: t("opt.ramFreed"), width: 190, render: (h) => (h.ramBefore != null && h.ramAfter != null ? `${formatBytes(h.ramBefore)} → ${formatBytes(h.ramAfter)}` : t("common.na")) },
    { key: "c", header: t("opt.reportClosed"), width: 90, align: "right", render: (h) => h.processesClosed },
    { key: "s", header: t("opt.reportServices"), width: 90, align: "right", render: (h) => h.servicesChanged },
    { key: "u", header: t("opt.reportStartup"), width: 90, align: "right", render: (h) => h.startupChanged },
    { key: "k", header: t("opt.reportTasks"), width: 90, align: "right", render: (h) => h.tasksChanged },
    { key: "f", header: t("opt.reportFailed"), width: 70, align: "right", render: (h) => <span className={h.failedActions ? "text-danger" : ""}>{h.failedActions}</span> },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("opt.title")}
        subtitle={t("opt.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={() => void scan()} loading={scanning} disabled={executing}>
              <ScanSearch className="h-4 w-4" />
              {t("opt.scan")}
            </Button>
            <Button onClick={() => void execute()} disabled={!plan || !chosen.length || scanning} loading={executing}>
              <Sparkles className="h-4 w-4" />
              {t("opt.execute")} {chosen.length > 0 && `(${chosen.length})`}
            </Button>
          </>
        }
      />
      <Notice tone="green" icon={<ShieldCheck className="h-4 w-4 text-success" />}>
        {t("about.safety1")} {t("about.safety3")}
      </Notice>
      {error && <ErrorBox message={error} onRetry={() => void scan()} retryLabel={t("common.retry")} />}
      {scanning && (
        <Card>
          <CardBody className="flex items-center gap-2 text-sm text-muted">
            <Spinner /> {t("opt.scanning")}
          </CardBody>
        </Card>
      )}
      {executing && (
        <Card>
          <CardBody className="flex items-center gap-2 text-sm text-muted">
            <Spinner /> {t("opt.executing")}
          </CardBody>
        </Card>
      )}

      {result && (
        <Card>
          <CardHeader title={t("opt.measured")} icon={<Sparkles className="h-4 w-4" />} subtitle={`${t("opt.duration")}: ${(result.durationMs / 1000).toFixed(1)} s`} />
          <CardBody className="flex flex-col gap-3">
            <div className="grid gap-3 md:grid-cols-2">
              <div>
                <div className="mb-1 text-xs text-muted">{t("opt.cpuChange")}</div>
                <Delta before={result.cpuBefore} after={result.cpuAfter} kind="pct" />
              </div>
              <div>
                <div className="mb-1 text-xs text-muted">{t("opt.ramFreed")}</div>
                <Delta before={result.ramBefore} after={result.ramAfter} kind="bytes" />
              </div>
            </div>
            <div className="flex flex-wrap gap-2 text-xs">
              <Badge tone="cyan">
                {t("opt.reportClosed")}: {result.processesClosed}
              </Badge>
              <Badge tone="blue">
                {t("opt.reportServices")}: {result.servicesChanged}
              </Badge>
              <Badge tone="blue">
                {t("opt.reportStartup")}: {result.startupChanged}
              </Badge>
              <Badge tone="blue">
                {t("opt.reportTasks")}: {result.tasksChanged}
              </Badge>
              <Badge tone={result.failed ? "red" : "neutral"}>
                {t("opt.reportFailed")}: {result.failed}
              </Badge>
              <Badge>
                {t("common.protected")}: {result.skippedProtected}
              </Badge>
            </div>
            <div className="flex flex-col gap-1">
              {result.actions.map((a) => (
                <div key={a.id} className="flex items-start gap-2 text-sm">
                  <Badge tone={a.result === "success" ? "green" : a.result === "skipped" ? "neutral" : "red"}>{a.result}</Badge>
                  <span className="font-medium">{a.target}</span>
                  <span className="text-muted">{a.message}</span>
                </div>
              ))}
            </div>
            <Notice>{t("opt.undoHint")}</Notice>
          </CardBody>
        </Card>
      )}

      {plan && (
        <>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted">
            <span>{t("opt.summary", { p: plan.scannedProcesses, s: plan.scannedServices, u: plan.scannedStartup, t: plan.scannedTasks })}</span>
            <span>{t("opt.skipped", { protected: plan.skippedProtected, whitelisted: plan.skippedWhitelisted })}</span>
            <span>
              {t("opt.estimate")}: <b className="text-fg">{formatBytes(estRam)}</b> — {t("opt.estimateNote")}
            </span>
          </div>
          {plan.notes.map((n, i) => (
            <Notice key={i} tone="yellow">
              {n}
            </Notice>
          ))}
          <Checkbox checked={allowForce} onChange={setAllowForce} label={t("opt.allowForce")} />
          {plan.items.length === 0 ? (
            <Notice tone="green">{t("opt.noItems")}</Notice>
          ) : (
            <DataTable rows={plan.items} columns={columns} rowKey={(i) => i.id} checked={sel} onCheckedChange={setSel} emptyTitle={t("opt.noItems")} className="min-h-[220px]" />
          )}
        </>
      )}

      {!plan && !scanning && (
        <Card className="min-h-[220px] flex-1">
          <CardHeader title={t("opt.history")} icon={<History className="h-4 w-4" />} />
          {history.loading ? (
            <Loading label={t("common.loading")} />
          ) : history.error ? (
            <CardBody>
              <ErrorBox message={errorText(t, history.error)} />
            </CardBody>
          ) : (
            <div className="flex h-[300px] flex-col p-2">
              <DataTable rows={history.data ?? []} columns={histCols} rowKey={(h) => String(h.id)} initialSort={{ key: "t", desc: true }} emptyTitle={t("common.noData")} />
            </div>
          )}
        </Card>
      )}
    </div>
  );
}
