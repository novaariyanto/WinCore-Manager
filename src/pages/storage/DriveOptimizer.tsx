import * as React from "react";
import { toast } from "sonner";
import { Gauge, Square } from "lucide-react";
import { storageApi } from "@/services/storage";
import { errorText } from "@/hooks/useActions";
import { useAsync } from "@/hooks/useAsync";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, ErrorBox, KV, Loading, Meter, Notice } from "@/components/ui";
import { confirm } from "@/components/ui/dialog";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatDuration, formatTime } from "@/utils/format";
import type { DriveOptInfo, OpKind, OpStatus, OptRecord } from "@/types/storage";
import { kindLabel } from "./shared";

export default function DriveOptimizer() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const ov = useAsync(() => storageApi.optimizeOverview(), []);
  const hist = useAsync(() => storageApi.optimizeHistory(), []);
  const [run, setRun] = React.useState<OpStatus | null>(null);

  React.useEffect(() => {
    if (ov.data?.running) setRun(ov.data.running);
  }, [ov.data]);
  const active = run && !run.finishedAt;
  React.useEffect(() => {
    if (!active) return;
    const timer = setInterval(() => {
      storageApi
        .optimizeStatus()
        .then((s) => {
          setRun(s);
          if (s?.finishedAt) {
            void ov.reload();
            void hist.reload();
          }
        })
        .catch(() => undefined);
    }, 1000);
    return () => clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  const start = async (d: DriveOptInfo, op: OpKind) => {
    const ok = await confirm({
      title: t("sto.opConfirmTitle", { op: t(`sto.op.${op}`), drive: d.letter }),
      body: `${t(`sto.opExplain.${op}`)}${!ov.data?.elevated ? `\n\n${t("sto.opUac")}` : ""}`,
      warning: op === "chkdsk_schedule" ? t("sto.opScheduleRisk") : op === "optimize" && d.kind === "hdd" ? t("sto.opHddLong") : undefined,
      requireAck: op === "chkdsk_schedule",
      confirmLabel: t(`sto.op.${op}`),
    });
    if (!ok) return;
    try {
      setRun(await storageApi.optimizeStart(d.letter, op));
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };

  if (ov.loading && !ov.data) return <Loading label={t("common.loading")} />;
  if (ov.error && !ov.data) return <ErrorBox message={ov.error.message} onRetry={ov.reload} />;
  const o = ov.data!;
  const histCols: Column<OptRecord>[] = [
    { key: "ts", header: t("common.time"), width: 160, sortValue: (r) => r.ts, render: (r) => formatTime(r.ts, lang) },
    { key: "d", header: t("sto.drive"), width: 60, render: (r) => r.drive },
    { key: "o", header: t("sto.operation"), width: 170, render: (r) => tryKey(t, `sto.op.${r.operation}`, r.operation) },
    { key: "r", header: t("sto.result"), width: 90, render: (r) => <Badge tone={r.result === "success" ? "green" : r.result === "cancelled" ? "neutral" : "red"}>{tryKey(t, `sto.state.${r.result}`, r.result)}</Badge> },
    { key: "m", header: t("sto.message"), width: "minmax(240px,2fr)", render: (r) => <span className="truncate text-muted">{r.message}</span> },
    { key: "t", header: t("sto.duration"), width: 90, align: "right", render: (r) => formatDuration(Math.round(r.durationMs / 1000)) },
  ];

  return (
    <div className="flex flex-col gap-3">
      <Notice>{t("sto.optIntro")}</Notice>
      <Card>
        <CardHeader title={t("sto.optWindows")} />
        <CardBody>
          <KV
            rows={[
              [t("sto.trimGlobal"), o.trimGlobalNtfs == null ? t("common.na") : o.trimGlobalNtfs ? t("sto.enabled") : t("sto.disabled")],
              [t("sto.schedOpt"), o.scheduledOptimizationEnabled == null ? t("common.na") : o.scheduledOptimizationEnabled ? t("sto.enabled") : t("sto.disabled")],
              [t("sto.schedLast"), o.scheduledOptimizationLastRun ?? t("common.na")],
              [t("sto.schedNext"), o.scheduledOptimizationNextRun ?? t("common.na")],
            ]}
          />
        </CardBody>
      </Card>

      {run && (
        <Card>
          <CardHeader
            title={`${tryKey(t, `sto.op.${run.op}`, run.op)} — ${run.drive}`}
            subtitle={run.viaHelper ? t("sto.viaHelper") : undefined}
            actions={
              <>
                <Badge tone={run.state === "success" ? "green" : run.state === "running" ? "cyan" : run.state === "cancelled" ? "neutral" : "red"}>{tryKey(t, `sto.state.${run.state}`, run.state)}</Badge>
                {run.cancellable && (
                  <Button size="sm" variant="outline" onClick={() => void storageApi.optimizeCancel().catch((e) => toast.error(errorText(t, e)))}>
                    <Square className="h-3.5 w-3.5" /> {t("common.cancel")}
                  </Button>
                )}
              </>
            }
          />
          <CardBody className="flex flex-col gap-2">
            {run.state === "running" &&
              (run.progress != null ? (
                <Meter value={run.progress} tone="cyan" />
              ) : (
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-surface-2">
                  <div className="h-full w-1/3 animate-pulse rounded-full bg-accent/60" />
                </div>
              ))}
            {run.message && <div className="text-sm">{run.message}</div>}
            {run.fragmentationPct != null && <div className="text-sm">{t("sto.fragmentation", { pct: run.fragmentationPct })}</div>}
            {run.output && <pre className="selectable max-h-64 overflow-auto rounded-lg bg-surface-2 p-2 text-[11px] leading-snug">{run.output}</pre>}
          </CardBody>
        </Card>
      )}

      <div className="grid gap-3 xl:grid-cols-2">
        {o.drives.map((d) => (
          <Card key={d.letter}>
            <CardHeader
              title={`${d.letter} ${d.label}`}
              subtitle={`${kindLabel(t, d.kind)} · ${d.fileSystem ?? "?"}`}
              icon={<Gauge className="h-4 w-4" />}
              actions={d.recommended && <Badge tone="blue">{t("sto.recommended", { op: t(`sto.op.${d.recommended}`) })}</Badge>}
            />
            <CardBody className="flex flex-col gap-2">
              <KV
                rows={[
                  [t("sto.trimDevice"), d.trimEnabled == null ? t("common.na") : d.trimEnabled ? t("sto.enabled") : t("sto.disabled")],
                  [
                    t("sto.lastWindowsRun"),
                    d.lastWindowsRuns.length ? d.lastWindowsRuns.map(([op, ts]) => `${tryKey(t, `sto.op.${op}`, op)}: ${formatTime(ts, lang)}`).join(" · ") : t("sto.noEvents"),
                  ],
                  [t("sto.lastAppRun"), d.lastAppRun ? `${tryKey(t, `sto.op.${d.lastAppRun.operation}`, d.lastAppRun.operation)} · ${formatTime(d.lastAppRun.ts, lang)} · ${d.lastAppRun.result}` : t("sto.never")],
                  [t("sto.lastFrag"), d.lastFragmentationPct != null ? `${d.lastFragmentationPct}%` : t("common.na")],
                ]}
              />
              <div className="flex flex-wrap gap-1.5">
                {d.supportedOps.map((op) => (
                  <Button key={op} size="sm" variant={op === d.recommended ? "default" : op === "chkdsk_schedule" ? "outline" : "secondary"} disabled={!!active} onClick={() => void start(d, op)}>
                    {t(`sto.op.${op}`)}
                  </Button>
                ))}
              </div>
            </CardBody>
          </Card>
        ))}
      </div>

      <Card>
        <CardHeader title={t("sto.optHistory")} />
        <div className="flex h-64 flex-col">
          <DataTable rows={hist.data ?? []} columns={histCols} rowKey={(r) => String(r.id)} initialSort={{ key: "ts", desc: true }} emptyTitle={t("sto.noHistory")} />
        </div>
      </Card>
    </div>
  );
}
