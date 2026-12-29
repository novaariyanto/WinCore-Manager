import * as React from "react";
import { toast } from "sonner";
import { Download, Trash2 } from "lucide-react";
import { storageApi } from "@/services/storage";
import { pickSavePath, stamp } from "@/services/files";
import { errorText } from "@/hooks/useActions";
import { useAsync } from "@/hooks/useAsync";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, ErrorBox, Input, Select } from "@/components/ui";
import { confirm } from "@/components/ui/dialog";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatBytes, formatDuration, formatTime } from "@/utils/format";
import type { CleanRecord, CleanReport, HistoryQuery } from "@/types/storage";
import { ReportModal } from "./shared";

export default function History() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const [search, setSearch] = React.useState("");
  const [status, setStatus] = React.useState("");
  const [from, setFrom] = React.useState("");
  const [to, setTo] = React.useState("");
  const query: HistoryQuery = {
    search: search || undefined,
    status: status || undefined,
    fromTs: from ? new Date(from).getTime() : undefined,
    toTs: to ? new Date(to).getTime() + 86_400_000 - 1 : undefined,
    limit: 5000,
  };
  const list = useAsync(() => storageApi.history(query), [search, status, from, to]);
  const [detail, setDetail] = React.useState<CleanReport | null>(null);

  const open = async (r: CleanRecord) => {
    try {
      const items = await storageApi.historyItems(r.id);
      setDetail({ record: r, items, notes: r.details?.notes ?? [], elevationUsed: false });
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };

  const exportAs = async (ext: "csv" | "json") => {
    const p = await pickSavePath(`storage-history-${stamp()}.${ext}`, ext, ext.toUpperCase());
    if (!p) return;
    try {
      const n = await storageApi.historyExport(p, query);
      toast.success(t("sto.exportedN", { n }));
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };

  const clear = async () => {
    if (!(await confirm({ title: t("sto.clearHistoryTitle"), body: t("sto.clearHistoryBody"), danger: true, requireAck: true, confirmLabel: t("sto.clearHistory") }))) return;
    try {
      const n = await storageApi.historyClear();
      toast.success(t("sto.clearedN", { n }));
      void list.reload();
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };

  const cols: Column<CleanRecord>[] = [
    { key: "t", header: t("common.time"), width: 160, sortValue: (r) => r.startedAt, render: (r) => formatTime(r.startedAt, lang) },
    { key: "type", header: t("common.type"), width: 110, sortValue: (r) => r.scanType, render: (r) => tryKey(t, `sto.job.${r.scanType}`, r.scanType) },
    { key: "cat", header: t("sto.category"), width: "minmax(180px,1.5fr)", render: (r) => <span className="truncate text-muted">{r.categories}</span> },
    { key: "files", header: t("sto.cleaned"), width: 90, align: "right", sortValue: (r) => r.filesCleaned, render: (r) => r.filesCleaned.toLocaleString() },
    { key: "bytes", header: t("sto.size"), width: 95, align: "right", sortValue: (r) => r.bytesCleaned, render: (r) => formatBytes(r.bytesCleaned) },
    { key: "rec", header: t("sto.reclaimedMeasured"), width: 110, align: "right", sortValue: (r) => r.reclaimed ?? -1, render: (r) => (r.reclaimed == null ? "—" : formatBytes(Math.max(0, r.reclaimed))) },
    { key: "skip", header: t("sto.skipped"), width: 70, align: "right", render: (r) => r.filesSkipped },
    { key: "fail", header: t("sto.failed"), width: 60, align: "right", render: (r) => <span className={r.filesFailed ? "text-danger" : ""}>{r.filesFailed}</span> },
    { key: "src", header: t("sto.source"), width: 90, render: (r) => tryKey(t, `sto.src.${r.source}`, r.source) },
    { key: "st", header: t("common.status"), width: 90, sortValue: (r) => r.status, render: (r) => <Badge tone={r.status === "success" ? "green" : r.status === "partial" ? "yellow" : r.status === "failed" ? "red" : "neutral"}>{tryKey(t, `sto.hs.${r.status}`, r.status)}</Badge> },
    { key: "d", header: t("sto.duration"), width: 80, align: "right", render: (r) => formatDuration(Math.round(r.durationMs / 1000)) },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <Input className="w-56" placeholder={t("common.search")} value={search} onChange={(e) => setSearch(e.target.value)} />
        <Select
          value={status}
          onChange={setStatus}
          options={[
            { value: "", label: t("sto.all") },
            ...["success", "partial", "failed", "skipped"].map((s) => ({ value: s, label: tryKey(t, `sto.hs.${s}`, s) })),
          ]}
        />
        <Input type="date" className="w-40" value={from} onChange={(e) => setFrom(e.target.value)} aria-label={t("sto.from")} />
        <Input type="date" className="w-40" value={to} onChange={(e) => setTo(e.target.value)} aria-label={t("sto.to")} />
        <div className="ml-auto flex gap-1.5">
          <Button size="sm" variant="secondary" onClick={() => void exportAs("csv")}>
            <Download className="h-3.5 w-3.5" /> CSV
          </Button>
          <Button size="sm" variant="secondary" onClick={() => void exportAs("json")}>
            <Download className="h-3.5 w-3.5" /> JSON
          </Button>
          <Button size="sm" variant="outline" onClick={() => void clear()}>
            <Trash2 className="h-3.5 w-3.5" /> {t("sto.clearHistory")}
          </Button>
        </div>
      </div>
      {list.error && <ErrorBox message={list.error.message} onRetry={list.reload} />}
      <div className="flex min-h-[320px] flex-1 flex-col">
        <DataTable rows={list.data ?? []} columns={cols} rowKey={(r) => String(r.id)} initialSort={{ key: "t", desc: true }} onActivate={(r) => void open(r)} contextMenu={(r) => [{ label: t("sto.details"), onSelect: () => void open(r) }]} emptyTitle={t("sto.noHistory")} />
      </div>
      <ReportModal report={detail} onClose={() => setDetail(null)} />
    </div>
  );
}
