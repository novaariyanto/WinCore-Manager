import * as React from "react";
import { Trash2, Cpu, MemoryStick, HardDrive, Network, Gauge, ListTree } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Button, Card, CardBody, CardHeader, ErrorBox, Meter, Notice, PageHeader, Tabs } from "@/components/ui";
import { confirm } from "@/components/ui/dialog";
import { MetricChart, chartColors } from "@/components/charts";
import { formatBytes, formatPct, formatRate } from "@/utils/format";

const RANGES: { key: string; secs: number }[] = [
  { key: "1m", secs: 60 },
  { key: "5m", secs: 300 },
  { key: "15m", secs: 900 },
  { key: "1h", secs: 3600 },
  { key: "24h", secs: 86400 },
];

export default function Performance() {
  const t = useT();
  const run = useRunner();
  const refresh = useAppStore((s) => s.settings?.refreshIntervalMs ?? 1000);
  const [range, setRange] = React.useState("5m");
  const secs = RANGES.find((r) => r.key === range)!.secs;
  const hist = useAsync(() => api.getHistory(secs, 400), [secs], secs <= 300 ? Math.max(1000, refresh) : 30_000);
  const live = useAsync(() => api.getDashboard(), [], Math.max(1000, refresh));
  const data = hist.data ?? [];
  const m = live.data?.metrics;
  const av = live.data?.availability;
  const longRange = secs > 3600;

  const clear = async () => {
    if (!(await confirm({ title: t("perf.clearHistory"), body: t("perf.clearConfirm"), danger: true, confirmLabel: t("common.delete") }))) return;
    await run(() => api.clearPerformanceHistory(), (n) => t("perf.cleared", { n }));
    void hist.reload();
  };

  const chart = (title: string, icon: React.ReactNode, series: { key: string; label: string; color: string }[], format: (v: number) => string, max?: number, note?: string | null) => (
    <Card>
      <CardHeader title={title} icon={icon} />
      <CardBody>
        {note ? <Notice tone="yellow">{note}</Notice> : <MetricChart data={data} series={series} format={format} max={max} showSeconds={!longRange} height={170} />}
      </CardBody>
    </Card>
  );

  return (
    <div className="flex flex-col gap-[var(--pad)]">
      <PageHeader
        title={t("perf.title")}
        subtitle={t("perf.subtitle")}
        actions={
          <>
            <Tabs value={range} onValueChange={setRange} items={RANGES.map((r) => ({ value: r.key, label: r.key }))} />
            <Button variant="secondary" onClick={() => void clear()}>
              <Trash2 className="h-4 w-4" />
              {t("perf.clearHistory")}
            </Button>
          </>
        }
      />
      {hist.error && <ErrorBox message={errorText(t, hist.error)} onRetry={hist.reload} retryLabel={t("common.retry")} />}
      <div className="grid gap-[var(--pad)] xl:grid-cols-2">
        {chart(`${t("dash.cpu")} ${m ? `· ${formatPct(m.cpu)}` : ""}`, <Cpu className="h-4 w-4" />, [{ key: "cpu", label: t("dash.cpu"), color: chartColors.cpu }], (v) => `${v.toFixed(0)}%`, 100)}
        {chart(`${t("dash.ram")} ${m ? `· ${formatBytes(m.ramUsed)}` : ""}`, <MemoryStick className="h-4 w-4" />, [
          { key: "ramUsed", label: t("dash.ram"), color: chartColors.ram },
          { key: "commitUsed", label: t("dash.commit"), color: chartColors.tx },
        ], (v) => formatBytes(v, 0))}
        {chart(
          t("dash.disk"),
          <HardDrive className="h-4 w-4" />,
          [
            { key: "diskRead", label: t("dash.read"), color: chartColors.read },
            { key: "diskWrite", label: t("dash.write"), color: chartColors.write },
          ],
          (v) => formatRate(v),
          undefined,
          av?.diskCounters,
        )}
        {chart(t("dash.network"), <Network className="h-4 w-4" />, [
          { key: "netRx", label: t("dash.down"), color: chartColors.rx },
          { key: "netTx", label: t("dash.up"), color: chartColors.tx },
        ], (v) => formatRate(v))}
        {chart(t("dash.gpu"), <Gauge className="h-4 w-4" />, [{ key: "gpu", label: t("dash.gpu"), color: chartColors.gpu }], (v) => `${v.toFixed(0)}%`, 100, av?.gpu)}
        {chart(t("dash.processes"), <ListTree className="h-4 w-4" />, [{ key: "processCount", label: t("dash.processes"), color: chartColors.active }], (v) => v.toFixed(0))}
      </div>
      {m && (
        <Card>
          <CardHeader title={t("perf.cpuCores")} icon={<Cpu className="h-4 w-4" />} subtitle={m.cpuTempC != null ? `${t("dash.temp")}: ${m.cpuTempC.toFixed(0)}°C` : `${t("dash.temp")}: ${t("common.na")} — ${av?.cpuTemp ?? ""}`} />
          <CardBody className="grid grid-cols-2 gap-x-6 gap-y-2 sm:grid-cols-4 xl:grid-cols-8">
            {m.cpuCores.map((c, i) => (
              <div key={i}>
                <div className="flex justify-between text-xs text-muted">
                  <span>CPU {i}</span>
                  <span className="tabular">{formatPct(c, 0)}</span>
                </div>
                <Meter value={c} />
              </div>
            ))}
          </CardBody>
        </Card>
      )}
      {av && (
        <Card>
          <CardHeader title={t("perf.notAvailable")} />
          <CardBody className="flex flex-col gap-1 text-xs text-muted">
            {[av.cpuTemp, av.gpu, av.gpuTemp, av.diskCounters, av.battery, av.processNetwork].filter(Boolean).map((s, i) => (
              <div key={i}>• {s}</div>
            ))}
          </CardBody>
        </Card>
      )}
    </div>
  );
}
