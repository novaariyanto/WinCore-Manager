import * as React from "react";
import { toast } from "sonner";
import { ArchiveRestore, Trash2, FolderInput } from "lucide-react";
import { storageApi } from "@/services/storage";
import { pickFolder } from "@/services/files";
import { errorText } from "@/hooks/useActions";
import { useAsync } from "@/hooks/useAsync";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, ErrorBox, Input, Notice, Select } from "@/components/ui";
import { confirm } from "@/components/ui/dialog";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatBytes, formatTime } from "@/utils/format";
import type { BulkOutcome, QItem } from "@/types/storage";
import { Stat, fileMenu } from "./shared";

export default function Quarantine() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const [search, setSearch] = React.useState("");
  const [status, setStatus] = React.useState("quarantined");
  const list = useAsync(() => storageApi.quarantineList({ search, status: status === "all" ? undefined : status }), [search, status]);
  const sum = useAsync(() => storageApi.quarantineSummary(), []);
  const [checked, setChecked] = React.useState<Set<string>>(new Set());
  const [busy, setBusy] = React.useState(false);
  const rows = list.data ?? [];
  const sel = rows.filter((r) => checked.has(String(r.id)) && r.status === "quarantined");

  const report = (o: BulkOutcome, okKey: "sto.restoredN" | "sto.deletedN") => {
    if (o.ok.length) toast.success(t(okKey, { n: o.ok.length }));
    if (o.failed.length) toast.error(`${t("sto.failedN", { n: o.failed.length })}: ${o.failed[0][1]}`);
    setChecked(new Set());
    void list.reload();
    void sum.reload();
  };

  const restore = async (mode: "original" | "rename" | "folder") => {
    if (!sel.length) return;
    let folder: string | undefined;
    if (mode === "folder") {
      folder = (await pickFolder()) ?? undefined;
      if (!folder) return;
    }
    if (!(await confirm({ title: t("sto.restoreTitle", { n: sel.length }), body: t(`sto.restoreBody.${mode}`), confirmLabel: t("sto.restore") }))) return;
    setBusy(true);
    try {
      report(await storageApi.quarantineRestore(sel.map((r) => r.id), mode, folder), "sto.restoredN");
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const del = async () => {
    if (!sel.length) return;
    const bytes = sel.reduce((s, r) => s + r.size, 0);
    const ok = await confirm({
      title: t("sto.qDeleteTitle", { n: sel.length, size: formatBytes(bytes) }),
      body: t("sto.qDeleteBody"),
      warning: t("sto.permanentWarning"),
      requireAck: true,
      danger: true,
      confirmLabel: t("sto.action.delete"),
    });
    if (!ok) return;
    setBusy(true);
    try {
      report(await storageApi.quarantineDelete(sel.map((r) => r.id)), "sto.deletedN");
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<QItem>[] = [
    { key: "n", header: t("common.name"), width: "minmax(160px,1fr)", sortValue: (r) => r.fileName.toLowerCase(), render: (r) => <span className="truncate">{r.fileName}</span> },
    { key: "o", header: t("sto.originalPath"), width: "minmax(260px,2fr)", sortValue: (r) => r.originalPath, render: (r) => <span className="truncate text-muted">{r.originalPath}</span> },
    { key: "s", header: t("sto.size"), width: 90, align: "right", sortValue: (r) => r.size, render: (r) => formatBytes(r.size) },
    { key: "c", header: t("sto.category"), width: 130, sortValue: (r) => r.category, render: (r) => r.category },
    { key: "q", header: t("sto.quarantinedAt"), width: 150, sortValue: (r) => r.quarantinedAt, render: (r) => formatTime(r.quarantinedAt, lang) },
    { key: "e", header: t("sto.expires"), width: 150, sortValue: (r) => r.retentionUntil, render: (r) => formatTime(r.retentionUntil, lang) },
    { key: "st", header: t("common.status"), width: 110, sortValue: (r) => r.status, render: (r) => <Badge tone={r.status === "quarantined" ? "blue" : r.status === "restored" ? "green" : "neutral"}>{tryKey(t, `sto.qs.${r.status}`, r.status)}</Badge> },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      {sum.data && (
        <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
          <Stat label={t("sto.qItems")} value={sum.data.items.toLocaleString()} />
          <Stat label={t("sto.qSize")} value={formatBytes(sum.data.bytes)} />
          <Stat label={t("sto.qExpiring")} value={sum.data.expiring7d.toLocaleString()} />
          <Stat label={t("sto.qLocation")} value={<span className="selectable block truncate text-xs font-normal">{sum.data.root}</span>} />
        </div>
      )}
      <Notice>{t("sto.qIntro")}</Notice>
      <div className="flex flex-wrap items-center gap-2">
        <Input className="w-64" placeholder={t("common.search")} value={search} onChange={(e) => setSearch(e.target.value)} />
        <Select
          value={status}
          onChange={setStatus}
          options={[
            { value: "quarantined", label: t("sto.qs.quarantined") },
            { value: "restored", label: t("sto.qs.restored") },
            { value: "deleted", label: t("sto.qs.deleted") },
            { value: "all", label: t("sto.all") },
          ]}
        />
        <div className="ml-auto flex flex-wrap gap-1.5">
          <Button size="sm" disabled={!sel.length || busy} onClick={() => void restore("original")}>
            <ArchiveRestore className="h-3.5 w-3.5" /> {t("sto.restore")}
          </Button>
          <Button size="sm" variant="secondary" disabled={!sel.length || busy} onClick={() => void restore("rename")}>
            {t("sto.restoreRename")}
          </Button>
          <Button size="sm" variant="secondary" disabled={!sel.length || busy} onClick={() => void restore("folder")}>
            <FolderInput className="h-3.5 w-3.5" /> {t("sto.restoreTo")}
          </Button>
          <Button size="sm" variant="danger" disabled={!sel.length || busy} onClick={() => void del()}>
            <Trash2 className="h-3.5 w-3.5" /> {t("sto.deletePermanently")}
          </Button>
        </div>
      </div>
      {list.error && <ErrorBox message={list.error.message} onRetry={list.reload} />}
      <div className="flex min-h-[320px] flex-1 flex-col">
        <DataTable
          rows={rows}
          columns={cols}
          rowKey={(r) => String(r.id)}
          initialSort={{ key: "q", desc: true }}
          checked={checked}
          onCheckedChange={setChecked}
          canCheck={(r) => r.status === "quarantined"}
          contextMenu={(r) => fileMenu(t, r.status === "restored" && typeof r.restoredPath === "string" ? r.restoredPath : r.originalPath)}
          emptyTitle={t("sto.qEmpty")}
        />
      </div>
    </div>
  );
}
