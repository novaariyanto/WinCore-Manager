import { Download, RefreshCw, Monitor, Cpu, HardDrive, Network, MonitorSmartphone, ShieldCheck } from "lucide-react";
import { api } from "@/services/api";
import { pickSavePath, stamp } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Badge, Button, Card, CardBody, CardHeader, ErrorBox, KV, Loading, Meter, PageHeader } from "@/components/ui";
import { formatBytes, formatTime, pct } from "@/utils/format";

export default function SystemInfo() {
  const t = useT();
  const run = useRunner();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const info = useAsync(() => api.getSystemInfo(), []);
  const na = t("common.na");

  const exp = async (format: "json" | "txt" | "csv") => {
    const path = await pickSavePath(`system-info-${stamp()}.${format}`, format, format.toUpperCase());
    if (path) await run(() => api.exportSystemInfo(path, format), t("common.exportedFile", { path }));
  };

  if (info.loading) return <Loading label={t("common.loading")} />;
  if (info.error || !info.data) return <ErrorBox message={info.error ? errorText(t, info.error) : na} onRetry={info.reload} retryLabel={t("common.retry")} />;
  const s = info.data;

  return (
    <div className="flex flex-col gap-[var(--pad)]">
      <PageHeader
        title={t("sys.title")}
        subtitle={t("sys.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={() => void info.reload()}>
              <RefreshCw className="h-4 w-4" />
              {t("common.refresh")}
            </Button>
            {(["txt", "json", "csv"] as const).map((f) => (
              <Button key={f} variant="secondary" onClick={() => void exp(f)}>
                <Download className="h-4 w-4" />
                {f.toUpperCase()}
              </Button>
            ))}
          </>
        }
      />
      <div className="grid gap-[var(--pad)] lg:grid-cols-2">
        <Card>
          <CardHeader title={t("sys.os")} icon={<Monitor className="h-4 w-4" />} />
          <CardBody>
            <KV
              rows={[
                [t("sys.computer"), s.computerName ?? na],
                [t("sys.edition"), s.windowsEdition ?? na],
                [t("sys.version"), s.windowsVersion ?? na],
                [t("sys.build"), s.windowsBuild ?? na],
                [t("sys.arch"), s.architecture],
                [t("sys.bootTime"), s.bootTime ? formatTime(s.bootTime * 1000, lang) : na],
                [t("common.admin"), s.isAdmin ? t("common.yes") : t("common.no")],
              ]}
            />
          </CardBody>
        </Card>
        <Card>
          <CardHeader title={t("sys.cpu")} icon={<Cpu className="h-4 w-4" />} />
          <CardBody>
            <KV
              rows={[
                [t("sys.cpu"), s.processor ?? na],
                [t("sys.cores"), `${s.physicalCores ?? na} / ${s.logicalProcessors}`],
                [t("sys.ram"), `${formatBytes(s.totalRam)} (${formatBytes(s.availableRam)} free)`],
                [t("sys.board"), s.motherboard ?? na],
                [t("sys.model"), s.systemModel ?? na],
                [t("sys.bios"), [s.biosVendor, s.biosVersion, s.biosDate].filter(Boolean).join(" · ") || na],
              ]}
            />
          </CardBody>
        </Card>
        <Card>
          <CardHeader title={t("set.security")} icon={<ShieldCheck className="h-4 w-4" />} />
          <CardBody>
            <KV
              rows={[
                [t("sys.firmware"), s.firmwareType ?? na],
                [t("sys.secureBoot"), s.secureBoot == null ? na : <Badge key="sb" tone={s.secureBoot ? "green" : "yellow"}>{s.secureBoot ? t("common.enabled") : t("common.disabled")}</Badge>],
                [t("sys.tpm"), s.tpm ?? na],
                [t("dash.battery"), s.batteryPresent ? `${s.batteryPercent ?? na}%` : t("dash.noBattery")],
              ]}
            />
          </CardBody>
        </Card>
        <Card>
          <CardHeader title={t("sys.gpu")} icon={<MonitorSmartphone className="h-4 w-4" />} />
          <CardBody className="flex flex-col gap-2">
            {s.gpus.length === 0 && <div className="text-sm text-muted">{na}</div>}
            {s.gpus.map((g, i) => (
              <div key={i} className="text-sm">
                <div className="font-medium">{g.name}</div>
                <div className="text-xs text-muted">
                  {t("sys.vram")}: {formatBytes(g.dedicatedMemory)} · Shared: {formatBytes(g.sharedMemory)} · Vendor 0x{g.vendorId.toString(16).toUpperCase()}
                </div>
              </div>
            ))}
          </CardBody>
        </Card>
      </div>
      <Card>
        <CardHeader title={t("sys.storage")} icon={<HardDrive className="h-4 w-4" />} />
        <CardBody className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
          {s.storage.map((d, i) => {
            const used = pct(d.total - d.available, d.total);
            return (
              <div key={i} className="rounded-lg border border-border p-3">
                <div className="flex items-center justify-between text-sm">
                  <span className="font-medium">
                    {d.mountPoint} {d.name && <span className="text-muted">({d.name})</span>}
                  </span>
                  <span className="flex gap-1">
                    <Badge>{d.kind}</Badge>
                    <Badge>{d.fileSystem}</Badge>
                    {d.removable && <Badge tone="yellow">USB</Badge>}
                  </span>
                </div>
                <div className="my-2">
                  <Meter value={used} />
                </div>
                <div className="text-xs text-muted">{t("sys.free", { free: formatBytes(d.available), total: formatBytes(d.total) })}</div>
              </div>
            );
          })}
        </CardBody>
      </Card>
      <Card>
        <CardHeader title={t("sys.network")} icon={<Network className="h-4 w-4" />} />
        <CardBody className="grid gap-3 md:grid-cols-2">
          {s.network.map((n, i) => (
            <div key={i} className="rounded-lg border border-border p-3 text-sm">
              <div className="flex items-center justify-between">
                <span className="font-medium">{n.name}</span>
                <Badge tone={n.up ? "green" : "neutral"}>{n.up ? "Up" : "Down"}</Badge>
              </div>
              <div className="text-xs text-muted">{n.description}</div>
              <div className="selectable mt-1 text-xs">
                {n.mac && <div>MAC: {n.mac}</div>}
                {n.ipv4.length > 0 && <div>IPv4: {n.ipv4.join(", ")}</div>}
                {n.ipv6.length > 0 && <div className="truncate">IPv6: {n.ipv6.join(", ")}</div>}
                {n.speedMbps != null && <div>{n.speedMbps} Mbps</div>}
              </div>
            </div>
          ))}
        </CardBody>
      </Card>
    </div>
  );
}
