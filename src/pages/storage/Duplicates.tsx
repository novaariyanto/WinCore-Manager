import * as React from "react";
import { toast } from "sonner";
import { Play, Trash2, Archive, Recycle, Wand2 } from "lucide-react";
import { storageApi } from "@/services/storage";
import { errorText } from "@/hooks/useActions";
import { useT } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, EmptyState, ErrorBox, Field, Input, Notice, Select, Tip } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatBytes, formatTime } from "@/utils/format";
import type { ActionMode, CleanReport, DupFile, DupGroup } from "@/types/storage";
import { StorageNav } from "./index";
import { ProtectionTag, ReportModal, ScanProgress, Stat, confirmFileAction, consentFor, fileMenu, useJob } from "./shared";
import { LocationPicker, useDefaultRoots } from "./ScanSetup";

type Row = DupFile & { group: DupGroup; gi: number };

export default function Duplicates() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const { arg } = React.useContext(StorageNav);
  const job = useJob("duplicates");
  const [roots, setRoots] = useDefaultRoots();
  const [minKb, setMinKb] = React.useState(1024);
  const [groups, setGroups] = React.useState<DupGroup[]>([]);
  const [checked, setChecked] = React.useState<Set<string>>(new Set());
  const [rule, setRule] = React.useState("newest");
  const [report, setReport] = React.useState<CleanReport | null>(null);
  const [busy, setBusy] = React.useState(false);
  const [err, setErr] = React.useState<string | null>(null);
  const done = job.status?.state === "completed";
  const jobId = job.status?.id;

  React.useEffect(() => {
    storageApi
      .getSettings()
      .then((s) => setMinKb(s.duplicateMinSizeKb))
      .catch(() => undefined);
  }, []);
  React.useEffect(() => {
    if (arg) setRoots([arg]);
  }, [arg, setRoots]);

  const load = React.useCallback(async () => {
    if (!jobId) return;
    try {
      setGroups(await storageApi.duplicates(jobId));
      setChecked(new Set());
      setErr(null);
    } catch (e) {
      setErr(errorText(t, e));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [jobId]);
  React.useEffect(() => {
    if (done) void load();
    else setGroups([]);
  }, [done, load]);

  const rows: Row[] = React.useMemo(() => groups.flatMap((g, gi) => g.files.map((f) => ({ ...f, group: g, gi }))), [groups]);
  const reclaimable = groups.reduce((s, g) => s + g.reclaimable, 0);
  const sel = rows.filter((r) => checked.has(String(r.id)));
  const selBytes = sel.reduce((s, r) => s + r.group.size, 0);
  // A group where every copy is selected would lose the file: never allowed.
  const unsafeGroups = groups.filter((g) => g.files.every((f) => checked.has(String(f.id))));

  const autoSelect = () => {
    const n = new Set<string>();
    for (const g of groups) {
      const eligible = g.files.filter((f) => f.protection !== "protected");
      if (eligible.length < 1) continue;
      const sorted = [...g.files].sort((a, b) => {
        if (rule === "newest") return b.modified - a.modified;
        if (rule === "oldest") return a.modified - b.modified;
        return a.path.length - b.path.length;
      });
      // Keep the first by the chosen rule (and any protected copy); select the rest.
      const keep = sorted[0];
      for (const f of g.files) if (f.id !== keep.id && f.protection !== "protected" && f.protection !== "high_risk") n.add(String(f.id));
    }
    setChecked(n);
  };

  const start = async () => {
    const consent = await consentFor(t, roots, await storageApi.drives());
    if (consent === null) return;
    await job.start({ roots, consentDrives: consent, minSize: Math.max(1, minKb) * 1024 });
  };

  const act = async (action: ActionMode) => {
    if (!jobId || !sel.length) return;
    if (unsafeGroups.length) {
      toast.error(t("sto.keepOneCopy"));
      return;
    }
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

  const cols: Column<Row>[] = [
    { key: "g", header: t("sto.group"), width: 70, sortValue: (r) => r.gi, render: (r) => <span className="tabular text-muted">#{r.gi + 1}</span> },
    { key: "path", header: t("sto.path"), width: "minmax(320px,2.5fr)", sortValue: (r) => r.path, render: (r) => <span className="truncate">{r.path}</span> },
    { key: "size", header: t("sto.size"), width: 95, align: "right", sortValue: (r) => r.group.size, render: (r) => formatBytes(r.group.size) },
    { key: "copies", header: t("sto.copies"), width: 70, align: "right", sortValue: (r) => r.group.files.length, render: (r) => r.group.files.length },
    { key: "mod", header: t("sto.modified"), width: 150, sortValue: (r) => r.modified, render: (r) => formatTime(r.modified, lang) },
    {
      key: "p",
      header: t("sto.protection"),
      width: 150,
      sortValue: (r) => r.protection,
      render: (r) => (
        <span className="flex gap-1">
          <ProtectionTag level={r.protection} reason={r.protectionReason} />
          {r.hardLinks.length > 0 && (
            <Tip content={r.hardLinks.join("\n")}>
              <span>
                <Badge tone="blue">{t("sto.hardLinks", { n: r.hardLinks.length })}</Badge>
              </span>
            </Tip>
          )}
        </span>
      ),
    },
    { key: "h", header: "SHA-256", width: 110, render: (r) => <span className="truncate font-mono text-[11px] text-muted">{r.group.sha256.slice(0, 12)}…</span> },
  ];

  const s = job.status;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <Card>
        <CardHeader title={t("sto.tab.duplicates")} subtitle={t("sto.dupHint")} />
        <CardBody className="flex flex-col gap-2.5">
          <LocationPicker roots={roots} onChange={setRoots} />
          <div className="flex flex-wrap items-end gap-3">
            <Field label={t("sto.minSizeKb")}>
              <Input type="number" min={1} className="w-32" value={minKb} onChange={(e) => setMinKb(Number(e.target.value))} />
            </Field>
            <Button onClick={() => void start()} disabled={job.running || !roots.length}>
              <Play className="h-4 w-4" /> {t("sto.startScan")}
            </Button>
          </div>
          <Notice>{t("sto.dupMethod")}</Notice>
        </CardBody>
      </Card>
      {s && s.state !== "completed" && <ScanProgress status={s} onControl={job.control} />}
      {err && <ErrorBox message={err} />}
      {!s && job.loaded && <EmptyState title={t("sto.noResultsYet")} />}
      {done && (
        <>
          <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
            <Stat label={t("sto.dupGroups")} value={groups.length.toLocaleString()} />
            <Stat label={t("sto.dupFiles")} value={rows.length.toLocaleString()} />
            <Stat label={t("sto.reclaimable")} value={formatBytes(reclaimable)} />
            <Stat label={t("sto.selected")} value={`${sel.length} · ${formatBytes(selBytes)}`} />
          </div>
          {unsafeGroups.length > 0 && <Notice tone="red">{t("sto.keepOneCopy")}</Notice>}
          <div className="flex flex-wrap items-center gap-2">
            <Select
              value={rule}
              onChange={setRule}
              options={[
                { value: "newest", label: t("sto.keepNewest") },
                { value: "oldest", label: t("sto.keepOldest") },
                { value: "shortest", label: t("sto.keepShortest") },
              ]}
            />
            <Button size="sm" variant="secondary" onClick={autoSelect} disabled={!groups.length}>
              <Wand2 className="h-3.5 w-3.5" /> {t("sto.autoSelect")}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setChecked(new Set())}>
              {t("sto.clearSelection")}
            </Button>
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
          <div className="flex min-h-[320px] flex-1 flex-col">
            <DataTable
              rows={rows}
              columns={cols}
              rowKey={(r) => String(r.id)}
              checked={checked}
              onCheckedChange={setChecked}
              canCheck={(r) => r.protection !== "protected"}
              rowClassName={(r) => (r.gi % 2 ? "bg-surface-2/40" : undefined)}
              contextMenu={(r) => fileMenu(t, r.path)}
              emptyTitle={t("sto.noDuplicates")}
            />
          </div>
        </>
      )}
      <ReportModal report={report} onClose={() => setReport(null)} />
    </div>
  );
}
