import * as React from "react";
import { PieChart, Pie, Cell, Tooltip, ResponsiveContainer, LineChart, Line, XAxis, YAxis, CartesianGrid, Legend } from "recharts";
import { ScanSearch, Sparkles, ArrowRight, AlertTriangle, ShieldCheck, Activity } from "lucide-react";
import { storageApi } from "@/services/storage";
import { useAsync } from "@/hooks/useAsync";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, EmptyState, ErrorBox, Loading, Notice } from "@/components/ui";
import { formatBytes, formatRate, formatTime } from "@/utils/format";
import { StorageNav, type StorageTab } from "./index";
import { DriveBar, PALETTE, Stat } from "./shared";

export default function Overview() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const { go } = React.useContext(StorageNav);
  const ov = useAsync(() => storageApi.overview(), [], 4000);
  const hist = useAsync(() => storageApi.driveHistory(30), []);

  if (ov.loading && !ov.data) return <Loading label={t("common.loading")} />;
  if (ov.error && !ov.data) return <ErrorBox message={ov.error.message} onRetry={ov.reload} retryLabel={t("common.retry")} />;
  const d = ov.data!;
  const fixed = d.drives.filter((x) => x.ready && x.driveType === "fixed");
  const total = fixed.reduce((s, x) => s + x.total, 0);
  const free = fixed.reduce((s, x) => s + x.free, 0);
  const cats = d.categories?.[1].filter((c) => c.bytes > 0).sort((a, b) => b.bytes - a.bytes) ?? [];
  const io = new Map(d.volumeIo.map((v) => [v.volume.toUpperCase(), v]));

  // Drive usage trend: one series per drive (used space), only from recorded samples.
  const series = [...new Set((hist.data ?? []).map((p) => p.drive))];
  const byTs = new Map<number, Record<string, number>>();
  for (const p of hist.data ?? []) {
    const row = byTs.get(p.ts) ?? { ts: p.ts };
    row[p.drive] = (p.total - p.free) / 1024 ** 3;
    byTs.set(p.ts, row);
  }
  const trend = [...byTs.values()].sort((a, b) => a.ts - b.ts);

  return (
    <div className="flex flex-col gap-3">
      <div className="grid grid-cols-2 gap-2 md:grid-cols-3 xl:grid-cols-6">
        <Stat label={t("sto.capacity")} value={formatBytes(total)} hint={t("sto.fixedDrives", { n: fixed.length })} />
        <Stat label={t("sto.used")} value={formatBytes(total - free)} />
        <Stat label={t("sto.free")} value={formatBytes(free)} tone={total && free / total < 0.1 ? "red" : undefined} />
        <Stat
          label={t("sto.cleanableSafe")}
          value={d.cleanableSafe == null ? t("sto.notScanned") : formatBytes(d.cleanableSafe)}
          hint={d.cleanerScannedAt ? formatTime(d.cleanerScannedAt, lang) : undefined}
        />
        <Stat label={t("sto.inQuarantine")} value={formatBytes(d.quarantine.bytes)} hint={t("sto.nItems", { n: d.quarantine.items })} />
        <Stat label={t("sto.totalCleaned")} value={formatBytes(d.totalCleaned)} hint={d.totalReclaimed != null ? t("sto.measuredReclaim", { size: formatBytes(Math.max(0, d.totalReclaimed)) }) : undefined} />
      </div>

      <div className="flex flex-wrap gap-2">
        <Button onClick={() => go("analyzer", "quick")}>
          <ScanSearch className="h-4 w-4" /> {t("sto.quickAnalyze")}
        </Button>
        <Button variant="secondary" onClick={() => go("cleaner", "scan")}>
          <Sparkles className="h-4 w-4" /> {t("sto.smartCleanScan")}
        </Button>
        <Button variant="secondary" onClick={() => go("health")}>
          <ShieldCheck className="h-4 w-4" /> {t("sto.tab.health")}
        </Button>
      </div>

      {d.running.length > 0 && (
        <Notice>
          {d.running.map((j) => (
            <div key={j.id}>
              {t("sto.runningScan", { kind: tryKey(t, `sto.job.${j.kind}`, j.kind), target: j.target, files: j.files.toLocaleString() })}
            </div>
          ))}
        </Notice>
      )}

      {d.alerts.length > 0 && (
        <div className="flex flex-col gap-1.5">
          {d.alerts.map((a) => (
            <Notice key={a.key} tone={a.level === "critical" ? "red" : a.level === "warning" ? "yellow" : "blue"} icon={<AlertTriangle className="h-4 w-4" />}>
              <b>{a.title}</b> — {a.body}
            </Notice>
          ))}
        </div>
      )}

      <div className="grid gap-3 xl:grid-cols-[1.2fr_1fr]">
        <Card>
          <CardHeader title={t("sto.drives")} icon={<Activity className="h-4 w-4" />} subtitle={t("sto.drivesHint")} />
          <CardBody className="flex flex-col gap-3">
            {d.drives.map((x) => {
              const v = io.get(x.letter.toUpperCase());
              return (
                <div key={x.letter} className="flex flex-col gap-1">
                  <DriveBar d={x} />
                  {v && (
                    <div className="text-[11px] text-muted tabular">
                      {t("sto.liveIo", { read: formatRate(v.readBps), write: formatRate(v.writeBps) })}
                    </div>
                  )}
                </div>
              );
            })}
          </CardBody>
        </Card>
        <Card>
          <CardHeader
            title={t("sto.categories")}
            subtitle={d.categories ? t("sto.fromAnalyzer", { target: d.categories[0].target, time: formatTime(d.categories[0].finishedAt ?? d.categories[0].startedAt, lang) }) : undefined}
          />
          <CardBody>
            {cats.length === 0 ? (
              <EmptyState title={t("sto.noAnalyzer")} detail={t("sto.noAnalyzerDetail")} />
            ) : (
              <div className="grid grid-cols-[180px_1fr] items-center gap-3">
                <div className="h-44">
                  <ResponsiveContainer>
                    <PieChart>
                      <Pie data={cats} dataKey="bytes" nameKey="category" innerRadius={48} outerRadius={80} strokeWidth={1} isAnimationActive={false}>
                        {cats.map((c, i) => (
                          <Cell key={c.category} fill={PALETTE[i % PALETTE.length]} />
                        ))}
                      </Pie>
                      <Tooltip formatter={(v, n) => [formatBytes(Number(v)), tryKey(t, `sto.cat.${String(n)}`, String(n))]} />
                    </PieChart>
                  </ResponsiveContainer>
                </div>
                <div className="flex flex-col gap-1 text-xs">
                  {cats.slice(0, 12).map((c, i) => (
                    <div key={c.category} className="flex items-center justify-between gap-2">
                      <span className="flex items-center gap-1.5">
                        <span className="h-2.5 w-2.5 rounded-sm" style={{ background: PALETTE[i % PALETTE.length] }} />
                        {tryKey(t, `sto.cat.${c.category}`, c.category)}
                      </span>
                      <span className="tabular text-muted">{formatBytes(c.bytes)}</span>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </CardBody>
        </Card>
      </div>

      <div className="grid gap-3 xl:grid-cols-2">
        <Card>
          <CardHeader title={t("sto.recommendations")} />
          <CardBody className="flex flex-col gap-2">
            {d.recommendations.length === 0 && <div className="text-sm text-muted">{t("sto.noRecommendations")}</div>}
            {d.recommendations.map((r) => (
              <div key={r.id} className="flex items-start justify-between gap-3 rounded-lg border border-border p-2">
                <div>
                  <div className="flex items-center gap-2 text-sm font-medium">
                    <Badge tone={r.level === "critical" ? "red" : r.level === "warning" ? "yellow" : "blue"}>{tryKey(t, `sto.level.${r.level}`, r.level)}</Badge>
                    {r.title}
                  </div>
                  <div className="text-xs text-muted">{r.detail}</div>
                </div>
                <Button size="sm" variant="ghost" onClick={() => go(r.tab as StorageTab)}>
                  {t("sto.open")} <ArrowRight className="h-3.5 w-3.5" />
                </Button>
              </div>
            ))}
          </CardBody>
        </Card>
        <Card>
          <CardHeader title={t("sto.healthSummary")} />
          <CardBody className="flex flex-col gap-2 text-sm">
            {!d.health ? (
              <div className="text-muted">{t("sto.healthNotChecked")}</div>
            ) : (
              d.health.disks.map((h) => (
                <div key={h.diskNumber} className="flex items-center justify-between gap-2">
                  <span className="truncate">
                    {h.model ?? `Disk ${h.diskNumber}`} <span className="text-muted">({h.volumes.join(", ") || "—"})</span>
                  </span>
                  <span className="flex items-center gap-2">
                    {h.temperatureC != null && <span className="tabular text-xs text-muted">{h.temperatureC.toFixed(0)} °C</span>}
                    <Badge tone={h.status === "healthy" ? "green" : h.status === "warning" ? "yellow" : h.status === "critical" ? "red" : "neutral"}>{tryKey(t, `sto.health.${h.status}`, h.status)}</Badge>
                  </span>
                </div>
              ))
            )}
            <div className="mt-1 border-t border-border pt-2 text-xs text-muted">
              {(["analyzer", "cleaner", "duplicates", "large"] as const).map((k) => {
                const s = d.lastScans[k];
                return (
                  <div key={k} className="flex justify-between gap-2">
                    <span>{tryKey(t, `sto.job.${k}`, k)}</span>
                    <span className="tabular">{s ? `${formatTime(s.finishedAt ?? s.startedAt, lang)} · ${tryKey(t, `sto.state.${s.status}`, s.status)}` : t("sto.never")}</span>
                  </div>
                );
              })}
            </div>
          </CardBody>
        </Card>
      </div>

      <Card>
        <CardHeader title={t("sto.usageTrend")} subtitle={t("sto.usageTrendHint")} />
        <CardBody>
          {trend.length < 2 ? (
            <div className="text-sm text-muted">{t("sto.trendCollecting")}</div>
          ) : (
            <div className="h-56">
              <ResponsiveContainer>
                <LineChart data={trend}>
                  <CartesianGrid strokeOpacity={0.15} />
                  <XAxis dataKey="ts" type="number" domain={["dataMin", "dataMax"]} tickFormatter={(v) => new Date(v).toLocaleDateString()} fontSize={11} />
                  <YAxis fontSize={11} unit=" GB" />
                  <Tooltip labelFormatter={(v) => formatTime(Number(v), lang)} formatter={(v) => `${Number(v).toFixed(1)} GB`} />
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
