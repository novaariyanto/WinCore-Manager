import * as React from "react";
import { Cpu, MemoryStick, HardDrive, Network, Gauge, BatteryCharging, Clock, Sparkles, ScanSearch, Layers, Cog, Rocket, AlertTriangle, CheckCircle2, Info } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Button, Card, CardBody, CardHeader, ErrorBox, Loading, Meter, PageHeader, Tip } from "@/components/ui";
import { MetricChart, chartColors } from "@/components/charts";
import { SafetyBadge } from "@/components/badges";
import { ProcessIcon } from "@/components/process-icon";
import { formatBytes, formatDuration, formatPct, formatRate, pct } from "@/utils/format";
import type { Point, TopProcess, PageKey } from "@/types";
import { errorText } from "@/hooks/useActions";

function Stat({ icon, label, value, sub, meter, na }: { icon: React.ReactNode; label: string; value: string; sub?: React.ReactNode; meter?: number; na?: string | null }) {
  return (
    <Card className="p-[var(--pad)]">
      <div className="flex items-center justify-between text-xs text-muted">
        <span className="flex items-center gap-1.5">
          <span className="text-accent">{icon}</span>
          {label}
        </span>
      </div>
      <Tip content={na ?? undefined}>
        <div className="mt-1.5 text-2xl font-semibold tabular">{value}</div>
      </Tip>
      {sub && <div className="mt-0.5 truncate text-xs text-muted">{sub}</div>}
      {meter !== undefined && (
        <div className="mt-2">
          <Meter value={meter} />
        </div>
      )}
    </Card>
  );
}

function TopList({ rows, mode }: { rows: TopProcess[]; mode: "cpu" | "ram" }) {
  return (
    <div className="flex flex-col">
      {rows.map((p) => (
        <div key={p.pid} className="flex items-center gap-2 border-b border-border/60 py-1.5 text-sm last:border-0">
          <ProcessIcon path={p.exePath} />
          <span className="min-w-0 flex-1 truncate">{p.name}</span>
          <SafetyBadge safety={p.safety} />
          <span className="w-20 text-right tabular text-muted">{mode === "cpu" ? formatPct(p.cpu) : formatBytes(p.workingSet)}</span>
        </div>
      ))}
    </div>
  );
}

const recPage: Record<string, PageKey> = { background: "background", memory: "optimizer", commit: "processes", startup: "startup", battery: "profiles" };

export default function Dashboard() {
  const t = useT();
  const navigate = useAppStore((s) => s.navigate);
  const refresh = useAppStore((s) => s.settings?.refreshIntervalMs ?? 1000);
  const dash = useAsync(() => api.getDashboard(), [], Math.max(1000, refresh));
  const [hist, setHist] = React.useState<Point[]>([]);

  React.useEffect(() => {
    let alive = true;
    const load = () => api.getHistory(300, 300).then((h) => alive && setHist(h)).catch(() => undefined);
    void load();
    const id = setInterval(() => document.visibilityState === "visible" && void load(), Math.max(2000, refresh * 2));
    return () => {
      alive = false;
      clearInterval(id);
    };
  }, [refresh]);

  if (dash.loading && !dash.data) return <Loading label={t("common.loading")} />;
  if (dash.error && !dash.data) return <ErrorBox message={errorText(t, dash.error)} onRetry={dash.reload} retryLabel={t("common.retry")} />;
  const d = dash.data!;
  const m = d.metrics;
  const av = d.availability;
  const ramPct = pct(m.ramUsed, m.ramTotal);
  const histData = hist.map((p) => ({ ts: p.ts, cpu: p.cpu, ram: p.ramUsed }));

  return (
    <div className="flex flex-col gap-[var(--pad)]">
      <PageHeader
        title={t("dash.title")}
        subtitle={t("dash.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={() => navigate("optimizer", "quick_scan")}>
              <ScanSearch className="h-4 w-4" />
              {t("dash.quickScan")}
            </Button>
            <Button onClick={() => navigate("optimizer", "smart_optimize")}>
              <Sparkles className="h-4 w-4" />
              {t("dash.smartOptimize")}
            </Button>
          </>
        }
      />
      <div className="grid grid-cols-2 gap-[var(--pad)] lg:grid-cols-4">
        <Stat
          icon={<Cpu className="h-4 w-4" />}
          label={t("dash.cpu")}
          value={formatPct(m.cpu)}
          meter={m.cpu}
          sub={[m.cpuFreqMhz ? `${t("dash.freq")} ${(m.cpuFreqMhz / 1000).toFixed(2)} GHz` : null, m.cpuTempC != null ? `${t("dash.temp")} ${m.cpuTempC.toFixed(0)}°C` : `${t("dash.temp")} ${t("common.na")}`].filter(Boolean).join(" · ")}
          na={m.cpuTempC == null ? av.cpuTemp : null}
        />
        <Stat icon={<MemoryStick className="h-4 w-4" />} label={t("dash.ram")} value={formatPct(ramPct)} meter={ramPct} sub={`${formatBytes(m.ramUsed)} / ${formatBytes(m.ramTotal)} · ${t("dash.commit")} ${formatBytes(m.commitUsed)}`} />
        <Stat
          icon={<HardDrive className="h-4 w-4" />}
          label={t("dash.disk")}
          value={m.diskActivePct != null ? formatPct(m.diskActivePct) : t("common.na")}
          meter={m.diskActivePct ?? undefined}
          sub={`${t("dash.read")} ${formatRate(m.diskReadBps)} · ${t("dash.write")} ${formatRate(m.diskWriteBps)}`}
          na={av.diskCounters}
        />
        <Stat icon={<Network className="h-4 w-4" />} label={t("dash.network")} value={formatRate(m.netRxBps)} sub={`${t("dash.down")} ${formatRate(m.netRxBps)} · ${t("dash.up")} ${formatRate(m.netTxBps)}`} />
        <Stat
          icon={<Gauge className="h-4 w-4" />}
          label={t("dash.gpu")}
          value={m.gpuUsage != null ? formatPct(m.gpuUsage) : t("common.na")}
          meter={m.gpuUsage ?? undefined}
          sub={m.gpu[0]?.name ?? av.gpu ?? t("common.na")}
          na={m.gpuUsage == null ? av.gpu : null}
        />
        <Stat
          icon={<BatteryCharging className="h-4 w-4" />}
          label={t("dash.battery")}
          value={m.battery.present && m.battery.percent != null ? `${m.battery.percent}%` : t("common.na")}
          meter={m.battery.present ? (m.battery.percent ?? undefined) : undefined}
          sub={!m.battery.present ? t("dash.noBattery") : [m.battery.charging ? t("dash.charging") : t("dash.onBattery"), m.battery.saverOn ? t("dash.saverOn") : null].filter(Boolean).join(" · ")}
          na={av.battery}
        />
        <Stat icon={<Clock className="h-4 w-4" />} label={t("dash.uptime")} value={formatDuration(m.uptimeSecs)} sub={`${t("dash.activeProfile")}: ${d.activeProfile}`} />
        <Stat icon={<Cpu className="h-4 w-4" />} label={t("dash.processes")} value={String(d.counts.processes)} sub={`${t("dash.background")}: ${d.counts.background}`} />
      </div>

      <div className="grid gap-[var(--pad)] lg:grid-cols-2">
        <Card>
          <CardHeader title={t("dash.cpuHistory")} icon={<Cpu className="h-4 w-4" />} />
          <CardBody>
            <MetricChart data={histData} series={[{ key: "cpu", label: t("dash.cpu"), color: chartColors.cpu }]} max={100} format={(v) => `${v.toFixed(0)}%`} />
          </CardBody>
        </Card>
        <Card>
          <CardHeader title={t("dash.ramHistory")} icon={<MemoryStick className="h-4 w-4" />} />
          <CardBody>
            <MetricChart data={histData} series={[{ key: "ram", label: t("dash.ram"), color: chartColors.ram }]} max={m.ramTotal} format={(v) => formatBytes(v, 0)} />
          </CardBody>
        </Card>
      </div>

      <div className="grid gap-[var(--pad)] lg:grid-cols-3">
        <Card>
          <CardHeader title={t("dash.topCpu")} icon={<Cpu className="h-4 w-4" />} actions={<Button size="sm" variant="ghost" onClick={() => navigate("processes")}>{t("nav.processes")}</Button>} />
          <CardBody className="py-1">
            <TopList rows={d.topCpu} mode="cpu" />
          </CardBody>
        </Card>
        <Card>
          <CardHeader title={t("dash.topRam")} icon={<MemoryStick className="h-4 w-4" />} actions={<Button size="sm" variant="ghost" onClick={() => navigate("processes")}>{t("nav.processes")}</Button>} />
          <CardBody className="py-1">
            <TopList rows={d.topRam} mode="ram" />
          </CardBody>
        </Card>
        <Card>
          <CardHeader title={t("dash.recommendations")} icon={<Sparkles className="h-4 w-4" />} />
          <CardBody className="flex flex-col gap-2">
            {d.recommendations.length === 0 && <div className="text-sm text-muted">{t("dash.noRecommendations")}</div>}
            {d.recommendations.map((r, i) => {
              const target = recPage[r.kind];
              const Icon = r.severity === "critical" ? AlertTriangle : r.severity === "warning" ? AlertTriangle : r.kind === "ok" ? CheckCircle2 : Info;
              const color = r.severity === "critical" ? "text-danger" : r.severity === "warning" ? "text-warning" : r.kind === "ok" ? "text-success" : "text-primary";
              return (
                <button
                  key={i}
                  type="button"
                  disabled={!target}
                  onClick={() => target && navigate(target)}
                  className="flex items-start gap-2 rounded-lg border border-border p-2 text-left hover:bg-surface-2 disabled:hover:bg-transparent"
                >
                  <Icon className={`mt-0.5 h-4 w-4 shrink-0 ${color}`} />
                  <span>
                    <span className="block text-sm font-medium">{r.title}</span>
                    <span className="block text-xs text-muted">{r.detail}</span>
                  </span>
                </button>
              );
            })}
          </CardBody>
        </Card>
      </div>

      <div className="grid grid-cols-2 gap-[var(--pad)] lg:grid-cols-4">
        <Stat icon={<Layers className="h-4 w-4" />} label={t("dash.background")} value={String(d.counts.background)} />
        <Stat icon={<Cog className="h-4 w-4" />} label={t("dash.servicesRunning")} value={String(d.counts.servicesRunning)} />
        <Stat icon={<Cog className="h-4 w-4" />} label={t("dash.servicesStopped")} value={String(d.counts.servicesStopped)} />
        <Stat icon={<Rocket className="h-4 w-4" />} label={t("dash.startup")} value={String(d.counts.startupApps)} sub={t("dash.startupEnabled", { n: d.counts.startupEnabled })} />
      </div>
    </div>
  );
}
