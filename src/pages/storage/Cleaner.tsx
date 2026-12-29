import * as React from "react";
import { toast } from "sonner";
import { Sparkles, Play, List, ShieldAlert } from "lucide-react";
import { storageApi } from "@/services/storage";
import { errorText } from "@/hooks/useActions";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, Checkbox, EmptyState, ErrorBox, Notice, Select, Tip } from "@/components/ui";
import { Modal, confirm } from "@/components/ui/dialog";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatBytes, formatTime } from "@/utils/format";
import type { CleanCategory, CleanItem, CleanReport, CleanerView } from "@/types/storage";
import { StorageNav } from "./index";
import { ReportModal, ScanProgress, fileMenu, useJob } from "./shared";

const riskTone = { safe: "green", review: "yellow", high: "red" } as const;

export default function Cleaner() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const { arg } = React.useContext(StorageNav);
  const job = useJob("cleaner");
  const [view, setView] = React.useState<CleanerView | null>(null);
  const [sel, setSel] = React.useState<Set<string>>(new Set());
  const [excluded, setExcluded] = React.useState<Set<number>>(new Set());
  const [mode, setMode] = React.useState<"delete" | "quarantine">("delete");
  const [busy, setBusy] = React.useState(false);
  const [report, setReport] = React.useState<CleanReport | null>(null);
  const [items, setItems] = React.useState<{ cat: CleanCategory; rows: CleanItem[] } | null>(null);
  const [err, setErr] = React.useState<string | null>(null);
  const [cleaned, setCleaned] = React.useState(false);
  const done = job.status?.state === "completed";
  const jobId = job.status?.id;

  React.useEffect(() => {
    if (!done || !jobId) {
      setView(null);
      return;
    }
    storageApi
      .cleanerResult(jobId)
      .then((v) => {
        setView(v);
        setCleaned(false);
        setExcluded(new Set());
        // Defaults: only categories the rule marks as default, never the Recycle Bin.
        setSel(new Set(v.categories.filter((c) => c.rule.defaultSelected && c.rule.method !== "recycle_bin" && (c.bytes > 0 || !c.sizeKnown)).map((c) => c.rule.id)));
        setErr(null);
      })
      .catch((e) => setErr(errorText(t, e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [done, jobId]);

  React.useEffect(() => {
    if (arg === "scan" && job.loaded && !job.running) void job.start({});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [arg, job.loaded]);

  const chosen = (view?.categories ?? []).filter((c) => sel.has(c.rule.id));
  const total = chosen.reduce((s, c) => s + c.bytes, 0);

  const showItems = async (cat: CleanCategory) => {
    if (!view) return;
    try {
      setItems({ cat, rows: await storageApi.cleanerItems(view.jobId, cat.rule.id) });
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };

  const clean = async () => {
    if (!view || !chosen.length) return;
    const recycle = chosen.some((c) => c.rule.method === "recycle_bin");
    const high = chosen.some((c) => c.rule.risk !== "safe");
    const admin = chosen.some((c) => c.rule.requiresAdmin);
    const running = chosen.filter((c) => c.running.length > 0);
    const lines = chosen.map((c) => `• ${c.rule.name}: ${c.sizeKnown ? formatBytes(c.bytes) : t("sto.sizeByWindows")}`).join("\n");
    const ok = await confirm({
      title: t("sto.cleanConfirmTitle", { n: chosen.length, size: formatBytes(total) }),
      body: `${lines}\n\n${mode === "quarantine" ? t("sto.cleanQuarantineNote") : t("sto.cleanDeleteNote")}${admin ? `\n\n${t("sto.uacNote")}` : ""}${running.length ? `\n\n${t("sto.runningNote", { apps: [...new Set(running.flatMap((c) => c.running))].join(", ") })}` : ""}`,
      warning: recycle ? t("sto.recycleWarning") : high ? t("sto.reviewWarning") : undefined,
      requireAck: recycle || high,
      danger: recycle,
      confirmLabel: t("sto.cleanNow"),
    });
    if (!ok) return;
    setBusy(true);
    try {
      const r = await storageApi.clean({ jobId: view.jobId, ruleIds: chosen.map((c) => c.rule.id), excludedItems: [...excluded], mode });
      setReport(r);
      setCleaned(true);
      setView(null);
      setSel(new Set());
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const groups = React.useMemo(() => {
    const m = new Map<string, CleanCategory[]>();
    for (const c of view?.categories ?? []) m.set(c.rule.group, [...(m.get(c.rule.group) ?? []), c]);
    return [...m.entries()];
  }, [view]);

  const itemCols: Column<CleanItem>[] = [
    { key: "p", header: t("sto.path"), width: "minmax(300px,2fr)", sortValue: (i) => i.path, render: (i) => <span className={`truncate ${excluded.has(i.id) ? "line-through opacity-60" : ""}`}>{i.path}</span> },
    { key: "s", header: t("sto.size"), width: 90, align: "right", sortValue: (i) => i.size, render: (i) => formatBytes(i.size) },
    { key: "m", header: t("sto.modified"), width: 150, sortValue: (i) => i.modified, render: (i) => formatTime(i.modified, lang) },
  ];

  const s = job.status;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <Card>
        <CardHeader
          title={t("sto.tab.cleaner")}
          subtitle={t("sto.cleanerHint")}
          icon={<Sparkles className="h-4 w-4" />}
          actions={
            <Button onClick={() => void job.start({})} disabled={job.running}>
              <Play className="h-4 w-4" /> {view ? t("sto.rescan") : t("sto.smartCleanScan")}
            </Button>
          }
        />
        <CardBody>
          <Notice>{t("sto.cleanerSafety")}</Notice>
        </CardBody>
      </Card>
      {s && s.state !== "completed" && <ScanProgress status={s} onControl={job.control} />}
      {err && <ErrorBox message={err} />}
      {!s && job.loaded && <EmptyState title={t("sto.noCleanerScan")} detail={t("sto.noCleanerScanDetail")} />}
      {done && !view && !err && cleaned && <EmptyState title={t("sto.cleanedRescan")} detail={t("sto.noCleanerScanDetail")} />}

      {view && (
        <>
          <div className="text-xs text-muted">{t("sto.scannedAt", { time: formatTime(view.createdAt, lang) })}</div>
          {groups.map(([g, cats]) => (
            <Card key={g}>
              <CardHeader title={tryKey(t, `sto.group.${g}`, g)} subtitle={formatBytes(cats.reduce((a, c) => a + c.bytes, 0))} />
              <CardBody className="flex flex-col divide-y divide-border p-0">
                {cats.map((c) => {
                  const empty = c.sizeKnown && c.bytes === 0 && c.rule.method !== "official";
                  return (
                    <div key={c.rule.id} className="flex items-start gap-3 px-[var(--pad)] py-2">
                      <Checkbox
                        checked={sel.has(c.rule.id)}
                        disabled={empty || (c.rule.method === "tool" && c.toolAvailable === false && c.files === 0)}
                        onChange={(v) => {
                          const n = new Set(sel);
                          if (v) n.add(c.rule.id);
                          else n.delete(c.rule.id);
                          setSel(n);
                        }}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-1.5 text-sm font-medium">
                          {c.rule.name}
                          <Badge tone={riskTone[c.rule.risk]}>{t(`sto.risk.${c.rule.risk}`)}</Badge>
                          {c.rule.requiresAdmin && <Badge tone="yellow">UAC</Badge>}
                          {c.rule.method === "official" && <Badge tone="blue">{t("sto.windowsTool")}</Badge>}
                          {c.rule.method === "tool" && <Badge tone="blue">{t("sto.officialCommand")}</Badge>}
                        </div>
                        <div className="text-xs text-muted">{c.rule.description}</div>
                        {c.rule.warning && <div className="text-xs text-warning">{c.rule.warning}</div>}
                        {c.note && <div className="text-xs text-muted">{c.note}</div>}
                        {c.running.length > 0 && (
                          <div className="flex items-center gap-1 text-xs text-warning">
                            <ShieldAlert className="h-3.5 w-3.5" /> {t("sto.appRunning", { apps: c.running.join(", ") })}
                          </div>
                        )}
                        {c.rule.method === "tool" && c.toolAvailable === false && <div className="text-xs text-muted">{t("sto.toolMissing")}</div>}
                      </div>
                      <div className="flex shrink-0 flex-col items-end gap-1">
                        <span className="tabular text-sm font-semibold">{c.sizeKnown ? formatBytes(c.bytes) : <Tip content={t("sto.sizeByWindowsHint")}><span>{t("sto.sizeByWindows")}</span></Tip>}</span>
                        <span className="tabular text-xs text-muted">{c.rule.method === "recycle_bin" ? t("sto.nItems", { n: c.files }) : c.rule.method === "official" ? "" : t("sto.nFilesShort", { n: c.files.toLocaleString() })}</span>
                        {(c.rule.method === "files" || c.rule.method === "tool") && c.files > 0 && (
                          <Button size="sm" variant="ghost" onClick={() => void showItems(c)}>
                            <List className="h-3.5 w-3.5" /> {t("sto.details")}
                          </Button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </CardBody>
            </Card>
          ))}
          <div className="sticky bottom-0 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border bg-surface p-3 shadow-lg">
            <div className="text-sm">
              {t("sto.selectedSummary", { n: chosen.length, size: formatBytes(total) })}
              {excluded.size > 0 && <span className="text-muted"> · {t("sto.excludedItems", { n: excluded.size })}</span>}
            </div>
            <div className="flex items-center gap-2">
              <Select
                value={mode}
                onChange={(v) => setMode(v as typeof mode)}
                options={[
                  { value: "delete", label: t("sto.modeDelete") },
                  { value: "quarantine", label: t("sto.modeQuarantine") },
                ]}
              />
              <Button onClick={() => void clean()} loading={busy} disabled={!chosen.length}>
                <Sparkles className="h-4 w-4" /> {t("sto.cleanNow")}
              </Button>
            </div>
          </div>
        </>
      )}

      {items && (
        <Modal open onOpenChange={(o) => !o && setItems(null)} title={items.cat.rule.name} description={t("sto.itemsHint")} wide footer={<Button onClick={() => setItems(null)}>{t("common.close")}</Button>}>
          <div className="flex h-[420px] flex-col">
            <DataTable
              rows={items.rows}
              columns={itemCols}
              rowKey={(i) => String(i.id)}
              initialSort={{ key: "s", desc: true }}
              checked={new Set(items.rows.filter((i) => !excluded.has(i.id)).map((i) => String(i.id)))}
              onCheckedChange={(keep) => {
                const n = new Set(excluded);
                for (const i of items.rows) {
                  if (keep.has(String(i.id))) n.delete(i.id);
                  else n.add(i.id);
                }
                setExcluded(n);
              }}
              contextMenu={(i) => fileMenu(t, i.path)}
              emptyTitle=""
            />
          </div>
        </Modal>
      )}
      <ReportModal report={report} onClose={() => setReport(null)} />
    </div>
  );
}
