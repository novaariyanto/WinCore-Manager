import * as React from "react";
import { toast } from "sonner";
import { Play, FolderX } from "lucide-react";
import { storageApi } from "@/services/storage";
import { errorText } from "@/hooks/useActions";
import { useT } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, EmptyState, ErrorBox, Notice, Tip } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatTime } from "@/utils/format";
import type { CleanReport, EmptyFolder } from "@/types/storage";
import { ProtectionTag, ReportModal, ScanProgress, confirmFileAction, consentFor, fileMenu, useJob } from "./shared";
import { LocationPicker, useDefaultRoots } from "./ScanSetup";

export default function EmptyFolders() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const job = useJob("empty");
  const [roots, setRoots] = useDefaultRoots();
  const [rows, setRows] = React.useState<EmptyFolder[]>([]);
  const [checked, setChecked] = React.useState<Set<string>>(new Set());
  const [report, setReport] = React.useState<CleanReport | null>(null);
  const [busy, setBusy] = React.useState(false);
  const [err, setErr] = React.useState<string | null>(null);
  const done = job.status?.state === "completed";
  const jobId = job.status?.id;

  const load = React.useCallback(async () => {
    if (!jobId) return;
    try {
      setRows(await storageApi.emptyFolders(jobId));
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
    await job.start({ roots, consentDrives: consent });
  };

  const sel = rows.filter((r) => checked.has(String(r.id)));
  const remove = async () => {
    if (!jobId || !sel.length) return;
    const highRisk = sel.some((r) => r.protection === "high_risk");
    if (!(await confirmFileAction(t, "delete", sel.length, 0, { highRisk, folders: true }))) return;
    setBusy(true);
    try {
      const r = await storageApi.fileAction({ jobId, itemIds: sel.map((x) => x.id), action: "delete", ackHighRisk: highRisk, confirmPermanent: true });
      setReport(r);
      await load();
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<EmptyFolder>[] = [
    { key: "name", header: t("common.name"), width: "minmax(160px,1fr)", sortValue: (r) => r.name.toLowerCase(), render: (r) => <span className="truncate">{r.name}</span> },
    { key: "parent", header: t("sto.location"), width: "minmax(260px,2fr)", sortValue: (r) => r.parent, render: (r) => <span className="truncate text-muted">{r.parent}</span> },
    {
      key: "nested",
      header: t("sto.nested"),
      width: 90,
      align: "right",
      sortValue: (r) => r.nested.length,
      render: (r) =>
        r.nested.length ? (
          <Tip content={r.nested.slice(0, 20).join("\n")}>
            <span>
              <Badge>{r.nested.length}</Badge>
            </span>
          </Tip>
        ) : (
          ""
        ),
    },
    { key: "mod", header: t("sto.modified"), width: 150, sortValue: (r) => r.modified, render: (r) => formatTime(r.modified, lang) },
    { key: "prot", header: t("sto.protection"), width: 110, sortValue: (r) => r.protection, render: (r) => <ProtectionTag level={r.protection} reason={r.protectionReason} /> },
  ];

  const s = job.status;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <Card>
        <CardHeader title={t("sto.tab.empty")} subtitle={t("sto.emptyHint")} />
        <CardBody className="flex flex-col gap-2.5">
          <LocationPicker roots={roots} onChange={setRoots} />
          <div>
            <Button onClick={() => void start()} disabled={job.running || !roots.length}>
              <Play className="h-4 w-4" /> {t("sto.startScan")}
            </Button>
          </div>
          <Notice>{t("sto.emptyRules")}</Notice>
        </CardBody>
      </Card>
      {s && s.state !== "completed" && <ScanProgress status={s} onControl={job.control} />}
      {err && <ErrorBox message={err} />}
      {!s && job.loaded && <EmptyState title={t("sto.noResultsYet")} />}
      {done && (
        <>
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs text-muted">{t("sto.emptyFound", { n: rows.length.toLocaleString() })}</span>
            <Button size="sm" variant="danger" disabled={!sel.length || busy} onClick={() => void remove()}>
              <FolderX className="h-3.5 w-3.5" /> {t("sto.removeFolders", { n: sel.length })}
            </Button>
          </div>
          <div className="flex min-h-[320px] flex-1 flex-col">
            <DataTable
              rows={rows}
              columns={cols}
              rowKey={(r) => String(r.id)}
              checked={checked}
              onCheckedChange={setChecked}
              canCheck={(r) => r.protection !== "protected"}
              contextMenu={(r) => fileMenu(t, r.path)}
              emptyTitle={t("sto.noEmptyFolders")}
            />
          </div>
        </>
      )}
      <ReportModal report={report} onClose={() => setReport(null)} />
    </div>
  );
}
