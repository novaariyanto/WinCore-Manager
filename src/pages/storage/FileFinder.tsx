import * as React from "react";
import { toast } from "sonner";
import { Play, Trash2, Archive, Recycle } from "lucide-react";
import { storageApi } from "@/services/storage";
import { errorText } from "@/hooks/useActions";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, EmptyState, ErrorBox, Field, Input, Notice, Select } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatBytes, formatTime } from "@/utils/format";
import type { ActionMode, CleanReport, FileEntry } from "@/types/storage";
import { StorageNav } from "./index";
import { ProtectionTag, ReportModal, ScanProgress, confirmFileAction, consentFor, fileMenu, useJob } from "./shared";
import { LocationPicker, useDefaultRoots } from "./ScanSetup";

/** Large Files and Old Files: real enumeration, nothing is ever selected or removed automatically. */
export function FileFinder({ kind }: { kind: "large" | "old" }) {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const { arg } = React.useContext(StorageNav);
  const job = useJob(kind);
  const [roots, setRoots] = useDefaultRoots();
  const [minMb, setMinMb] = React.useState(kind === "large" ? 500 : 0);
  const [days, setDays] = React.useState(365);
  const [basis, setBasis] = React.useState<"modified" | "accessed" | "created">("modified");
  const [rows, setRows] = React.useState<FileEntry[]>([]);
  const [checked, setChecked] = React.useState<Set<string>>(new Set());
  const [q, setQ] = React.useState("");
  const [type, setType] = React.useState("all");
  const [report, setReport] = React.useState<CleanReport | null>(null);
  const [busy, setBusy] = React.useState(false);
  const [err, setErr] = React.useState<string | null>(null);
  const done = job.status?.state === "completed";
  const jobId = job.status?.id;

  React.useEffect(() => {
    storageApi
      .getSettings()
      .then((s) => {
        if (kind === "large") setMinMb(s.minLargeFileMb);
        else setDays(s.defaultOldFileDays);
      })
      .catch(() => undefined);
  }, [kind]);
  React.useEffect(() => {
    if (arg) setRoots([arg]);
  }, [arg, setRoots]);

  const load = React.useCallback(async () => {
    if (!jobId) return;
    try {
      setRows(await storageApi.files(jobId));
      setChecked(new Set());
      setErr(null);
    } catch (e) {
      setErr(errorText(t, e));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [jobId]);
  React.useEffect(() => {
    if (done) void load();
    else setRows([]);
  }, [done, load]);

  const start = async () => {
    const consent = await consentFor(t, roots, await storageApi.drives());
    if (consent === null) return;
    await job.start({
      roots,
      consentDrives: consent,
      minSize: kind === "large" ? Math.max(1, minMb) * 1024 * 1024 : minMb > 0 ? minMb * 1024 * 1024 : undefined,
      olderThanDays: kind === "old" ? days : undefined,
      timeBasis: kind === "old" ? basis : undefined,
    });
  };

  const types = React.useMemo(() => [...new Set(rows.map((r) => r.fileType))].sort(), [rows]);
  const visible = rows.filter((r) => (type === "all" || r.fileType === type) && (!q || r.path.toLowerCase().includes(q.toLowerCase())));
  const sel = rows.filter((r) => checked.has(String(r.id)));
  const selBytes = sel.reduce((s, r) => s + r.size, 0);

  const act = async (action: ActionMode) => {
    if (!jobId || !sel.length) return;
    const highRisk = sel.some((r) => r.protection === "high_risk");
    if (!(await confirmFileAction(t, action, sel.length, selBytes, { highRisk }))) return;
    setBusy(true);
    try {
      const r = await storageApi.fileAction({ jobId, itemIds: sel.map((x) => x.id), action, ackHighRisk: highRisk, confirmPermanent: action === "delete" });
      setReport(r);
      await load();
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const dateCol = kind === "old" ? basis : "modified";
  const cols: Column<FileEntry>[] = [
    { key: "name", header: t("common.name"), width: "minmax(180px,1.2fr)", sortValue: (r) => r.name.toLowerCase(), render: (r) => <span className="truncate">{r.name}</span> },
    { key: "path", header: t("sto.location"), width: "minmax(240px,2fr)", sortValue: (r) => r.path, render: (r) => <span className="truncate text-muted">{r.path.slice(0, r.path.length - r.name.length - 1)}</span> },
    { key: "size", header: t("sto.size"), width: 95, align: "right", sortValue: (r) => r.size, render: (r) => formatBytes(r.size) },
    { key: "alloc", header: t("sto.onDisk"), width: 95, align: "right", sortValue: (r) => r.allocated ?? 0, render: (r) => (r.allocated != null ? formatBytes(r.allocated) : "") },
    { key: "type", header: t("common.type"), width: 100, sortValue: (r) => r.fileType, render: (r) => tryKey(t, `sto.ftype.${r.fileType}`, r.fileType) },
    { key: "date", header: t(`sto.basis.${dateCol}`), width: 150, sortValue: (r) => r[dateCol], render: (r) => formatTime(r[dateCol], lang) },
    { key: "drive", header: t("sto.drive"), width: 60, sortValue: (r) => r.drive, render: (r) => r.drive },
    {
      key: "prot",
      header: t("sto.protection"),
      width: 110,
      sortValue: (r) => r.protection,
      render: (r) => (
        <span className="flex gap-1">
          <ProtectionTag level={r.protection} reason={r.protectionReason} />
          {r.cloud && <Badge tone="blue">{t("sto.cloud")}</Badge>}
        </span>
      ),
    },
  ];

  const s = job.status;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <Card>
        <CardHeader title={t(kind === "large" ? "sto.tab.large" : "sto.tab.old")} subtitle={t(kind === "large" ? "sto.largeHint" : "sto.oldHint")} />
        <CardBody className="flex flex-col gap-2.5">
          <LocationPicker roots={roots} onChange={setRoots} />
          <div className="flex flex-wrap items-end gap-3">
            {kind === "large" ? (
              <Field label={t("sto.minSizeMb")}>
                <Input type="number" min={1} className="w-32" value={minMb} onChange={(e) => setMinMb(Number(e.target.value))} />
              </Field>
            ) : (
              <>
                <Field label={t("sto.olderThanDays")}>
                  <Input type="number" min={1} className="w-28" value={days} onChange={(e) => setDays(Number(e.target.value))} />
                </Field>
                <Field label={t("sto.basis")}>
                  <Select
                    value={basis}
                    onChange={(v) => setBasis(v as typeof basis)}
                    options={(["modified", "accessed", "created"] as const).map((b) => ({ value: b, label: t(`sto.basis.${b}`) }))}
                  />
                </Field>
                <Field label={t("sto.minSizeMbOpt")}>
                  <Input type="number" min={0} className="w-28" value={minMb} onChange={(e) => setMinMb(Number(e.target.value))} />
                </Field>
              </>
            )}
            <Button onClick={() => void start()} disabled={job.running || !roots.length}>
              <Play className="h-4 w-4" /> {t("sto.startScan")}
            </Button>
          </div>
          {kind === "old" && basis === "accessed" && <Notice tone="yellow">{t("sto.accessTimeNote")}</Notice>}
        </CardBody>
      </Card>
      {s && s.state !== "completed" && <ScanProgress status={s} onControl={job.control} />}
      {err && <ErrorBox message={err} />}
      {!s && job.loaded && <EmptyState title={t("sto.noResultsYet")} />}
      {done && (
        <>
          <div className="flex flex-wrap items-center gap-2">
            <Input className="w-64" placeholder={t("common.search")} value={q} onChange={(e) => setQ(e.target.value)} />
            <Select value={type} onChange={setType} options={[{ value: "all", label: t("sto.allTypes") }, ...types.map((x) => ({ value: x, label: tryKey(t, `sto.ftype.${x}`, x) }))]} />
            <span className="text-xs text-muted">
              {t("sto.foundN", { n: rows.length.toLocaleString(), size: formatBytes(rows.reduce((a, r) => a + r.size, 0)) })}
            </span>
            <div className="ml-auto flex gap-1.5">
              <Button size="sm" variant="secondary" disabled={!sel.length || busy} onClick={() => void act("recycle")}>
                <Recycle className="h-3.5 w-3.5" /> {t("sto.action.recycle")}
              </Button>
              <Button size="sm" variant="secondary" disabled={!sel.length || busy} onClick={() => void act("quarantine")}>
                <Archive className="h-3.5 w-3.5" /> {t("sto.action.quarantine")}
              </Button>
              <Button size="sm" variant="danger" disabled={!sel.length || busy} onClick={() => void act("delete")}>
                <Trash2 className="h-3.5 w-3.5" /> {t("sto.action.delete")}
              </Button>
            </div>
          </div>
          {sel.length > 0 && <div className="text-xs text-muted">{t("sto.selectedFiles", { n: sel.length, size: formatBytes(selBytes) })}</div>}
          <div className="flex min-h-[320px] flex-1 flex-col">
            <DataTable
              rows={visible}
              columns={cols}
              rowKey={(r) => String(r.id)}
              initialSort={{ key: kind === "large" ? "size" : "date", desc: kind === "large" }}
              checked={checked}
              onCheckedChange={setChecked}
              canCheck={(r) => r.protection !== "protected" && !r.cloud}
              contextMenu={(r) => fileMenu(t, r.path)}
              emptyTitle={t("sto.nothingFound")}
            />
          </div>
        </>
      )}
      <ReportModal report={report} onClose={() => setReport(null)} />
    </div>
  );
}
