import * as React from "react";
import { toast } from "sonner";
import { RefreshCw, ShieldAlert, Thermometer } from "lucide-react";
import { LineChart, Line, XAxis, YAxis, CartesianGrid, Tooltip, ResponsiveContainer, Legend } from "recharts";
import { storageApi } from "@/services/storage";
import { api } from "@/services/api";
import { errorText } from "@/hooks/useActions";
import { useAsync } from "@/hooks/useAsync";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, EmptyState, ErrorBox, KV, Loading, Notice } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatBytes, formatTime } from "@/utils/format";
import type { DiskHealth, HealthReport, SmartAttr } from "@/types/storage";
import { PALETTE } from "./shared";

const tone = (s: string) => (s === "healthy" ? "green" : s === "warning" ? "yellow" : s === "critical" ? "red" : "neutral") as "green" | "yellow" | "red" | "neutral";

function DiskCard({ d }: { d: DiskHealth }) {
  const t = useT();
  const na = t("common.na");
  const num = (v: number | null | undefined, suffix = "") => (v == null ? na : `${v.toLocaleString()}${suffix}`);
  const rows: [React.ReactNode, React.ReactNode][] = [
    [t("sto.hModel"), d.model ?? na],
    [t("sto.hVolumes"), d.volumes.join(", ") || na],
    [t("sto.hMedia"), [d.mediaType, d.busType].filter(Boolean).join(" · ") || na],
    [t("sto.hFirmware"), d.firmware ?? na],
    [t("sto.hCapacity"), d.size ? formatBytes(d.size) : na],
    [t("sto.hWindows"), d.windowsHealth ? tryKey(t, `sto.health.${d.windowsHealth}`, d.windowsHealth) : na],
    [t("sto.hTemp"), d.temperatureC != null ? `${d.temperatureC.toFixed(0)} °C${d.temperatureWarningC ? ` (${t("sto.hLimit")} ${d.temperatureWarningC} / ${d.temperatureCriticalC ?? "?"} °C)` : ""}` : na],
    [t("sto.hPowerOn"), num(d.powerOnHours, " h")],
    [t("sto.hPowerCycles"), num(d.powerCycles)],
  ];
  if (d.wearPct != null) rows.push([t("sto.hWear"), `${d.wearPct}%`]);
  if (d.readErrorsUncorrected != null) rows.push([t("sto.hReadErr"), `${num(d.readErrorsTotal)} / ${num(d.readErrorsUncorrected)}`]);
  if (d.writeErrorsUncorrected != null) rows.push([t("sto.hWriteErr"), `${num(d.writeErrorsTotal)} / ${num(d.writeErrorsUncorrected)}`]);
  if (d.reallocatedSectors != null) rows.push([t("sto.hRealloc"), num(d.reallocatedSectors)]);
  if (d.pendingSectors != null) rows.push([t("sto.hPending"), num(d.pendingSectors)]);
  if (d.uncorrectableSectors != null) rows.push([t("sto.hUncorrectable"), num(d.uncorrectableSectors)]);
  const n = d.nvme;
  if (n) {
    rows.push(
      [t("sto.hPctUsed"), `${n.percentageUsed}% ${t("sto.hPctUsedHint")}`],
      [t("sto.hSpare"), `${n.availableSpare}% (${t("sto.hThreshold")} ${n.availableSpareThreshold}%)`],
      [t("sto.hWritten"), formatBytes(n.dataWrittenBytes)],
      [t("sto.hRead"), formatBytes(n.dataReadBytes)],
      [t("sto.hMediaErrors"), n.mediaErrors.toLocaleString()],
      [t("sto.hUnsafe"), n.unsafeShutdowns.toLocaleString()],
      [t("sto.hErrLog"), n.errorLogEntries.toLocaleString()],
      [t("sto.hTempTime"), `${n.warningTempMinutes} / ${n.criticalTempMinutes} min`],
    );
  }
  const smartCols: Column<SmartAttr>[] = [
    { key: "id", header: "ID", width: 50, sortValue: (a) => a.id, render: (a) => a.id },
    { key: "n", header: t("common.name"), width: "minmax(180px,1fr)", render: (a) => a.name },
    { key: "c", header: t("sto.hCurrent"), width: 70, align: "right", render: (a) => a.current },
    { key: "w", header: t("sto.hWorst"), width: 70, align: "right", render: (a) => a.worst },
    { key: "r", header: t("sto.hRaw"), width: 140, render: (a) => <span className="font-mono text-[11px]">{a.rawHex}</span> },
  ];
  return (
    <Card>
      <CardHeader
        title={`${d.model ?? `Disk ${d.diskNumber}`}`}
        subtitle={t("sto.hDisk", { n: d.diskNumber })}
        actions={<Badge tone={tone(d.status)}>{tryKey(t, `sto.health.${d.status}`, d.status)}</Badge>}
      />
      <CardBody className="flex flex-col gap-2">
        {d.statusReasons.length > 0 && (
          <Notice tone={d.status === "critical" ? "red" : "yellow"} icon={<ShieldAlert className="h-4 w-4" />}>
            {d.statusReasons.map((r, i) => (
              <div key={i}>{r}</div>
            ))}
            <div className="mt-1">{t("sto.backupAdvice")}</div>
          </Notice>
        )}
        <KV rows={rows} />
        {d.smart.length > 0 && (
          <div className="flex h-56 flex-col">
            <DataTable rows={d.smart} columns={smartCols} rowKey={(a) => String(a.id)} emptyTitle="" />
          </div>
        )}
        {d.notes.map((x, i) => (
          <div key={i} className="text-xs text-muted">
            {x}
          </div>
        ))}
        <div className="text-[11px] text-muted">
          {t("sto.hSources")}: {d.sources.join(", ") || t("sto.hNoSource")}
        </div>
      </CardBody>
    </Card>
  );
}

export default function Health() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const [report, setReport] = React.useState<HealthReport | null>(null);
  const [loading, setLoading] = React.useState(true);
  const [err, setErr] = React.useState<string | null>(null);
  const hist = useAsync(() => storageApi.healthHistory(90), []);

  const load = async (refresh: boolean) => {
    setLoading(true);
    try {
      setReport(await storageApi.health(refresh));
      setErr(null);
      if (refresh) void hist.reload();
    } catch (e) {
      setErr(errorText(t, e));
    } finally {
      setLoading(false);
    }
  };
  React.useEffect(() => {
    void load(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const series = [...new Set((hist.data ?? []).filter((p) => p.temperatureC != null).map((p) => p.diskId))];
  const byTs = new Map<number, Record<string, number>>();
  for (const p of hist.data ?? []) {
    if (p.temperatureC == null) continue;
    const row = byTs.get(p.ts) ?? { ts: p.ts };
    row[p.diskId] = p.temperatureC;
    byTs.set(p.ts, row);
  }
  const trend = [...byTs.values()].sort((a, b) => a.ts - b.ts);

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <Button onClick={() => void load(true)} loading={loading}>
          <RefreshCw className="h-4 w-4" /> {t("sto.checkNow")}
        </Button>
        {report && <span className="text-xs text-muted">{t("sto.checkedAt", { time: formatTime(report.checkedAt, lang) })}</span>}
      </div>
      <Notice>{t("sto.healthDisclaimer")}</Notice>
      {report && !report.elevated && (
        <Notice tone="yellow">
          {t("sto.healthNeedsAdmin")}{" "}
          <Button size="sm" variant="outline" onClick={() => void api.relaunchAsAdmin().catch((e) => toast.error(errorText(t, e)))}>
            {t("sto.restartAsAdmin")}
          </Button>
        </Notice>
      )}
      {report?.notes.map((n, i) => (
        <div key={i} className="text-xs text-muted">
          {n}
        </div>
      ))}
      {err && <ErrorBox message={err} />}
      {loading && !report && <Loading label={t("sto.checkingHealth")} />}
      {report && report.disks.length === 0 && <EmptyState title={t("sto.noDisks")} />}
      <div className="grid gap-3 xl:grid-cols-2">{report?.disks.map((d) => <DiskCard key={d.diskNumber} d={d} />)}</div>
      <Card>
        <CardHeader title={t("sto.tempHistory")} icon={<Thermometer className="h-4 w-4" />} />
        <CardBody>
          {trend.length < 2 ? (
            <div className="text-sm text-muted">{t("sto.trendCollecting")}</div>
          ) : (
            <div className="h-52">
              <ResponsiveContainer>
                <LineChart data={trend}>
                  <CartesianGrid strokeOpacity={0.15} />
                  <XAxis dataKey="ts" type="number" domain={["dataMin", "dataMax"]} tickFormatter={(v) => new Date(v).toLocaleDateString()} fontSize={11} />
                  <YAxis fontSize={11} unit=" °C" />
                  <Tooltip labelFormatter={(v) => formatTime(Number(v), lang)} />
                  <Legend />
                  {series.map((s, i) => (
                    <Line key={s} dataKey={s} dot={false} stroke={PALETTE[i % PALETTE.length]} isAnimationActive={false} />
                  ))}
                </LineChart>
              </ResponsiveContainer>
            </div>
          )}
        </CardBody>
      </Card>
    </div>
  );
}
