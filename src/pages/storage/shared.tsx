import * as React from "react";
import { toast } from "sonner";
import { listen } from "@tauri-apps/api/event";
import { Pause, Play, Square, FolderOpen, Copy } from "lucide-react";
import { storageApi } from "@/services/storage";
import { isTauri } from "@/services/api";
import { errorText } from "@/hooks/useActions";
import { useT, tryKey, type TFn } from "@/locales";
import { Badge, Button, Card, CardBody, Meter, Notice, Tip, type Tone } from "@/components/ui";
import { Modal, confirm } from "@/components/ui/dialog";
import { DataTable, type Column, type MenuItem } from "@/components/ui/data-table";
import { formatBytes, formatDuration } from "@/utils/format";
import type { ActionMode, CleanItemRow, CleanReport, Drive, JobKind, JobStatus, Protection, ScanRequest } from "@/types/storage";

export const RUNNING = (s?: JobStatus | null) => !!s && (s.state === "running" || s.state === "paused");

/** Tracks the latest scan job of one kind: survives tab switches, polls while it runs. */
export function useJob(kind: JobKind) {
  const t = useT();
  const [status, setStatus] = React.useState<JobStatus | null>(null);
  const [loaded, setLoaded] = React.useState(false);

  React.useEffect(() => {
    let alive = true;
    storageApi
      .jobs()
      .then((all) => {
        if (!alive) return;
        const mine = all.filter((j) => j.kind === kind).sort((a, b) => b.startedAt - a.startedAt)[0];
        setStatus(mine ?? null);
      })
      .catch(() => undefined)
      .finally(() => alive && setLoaded(true));
    return () => {
      alive = false;
    };
  }, [kind]);

  const id = status?.id;
  const running = RUNNING(status);
  React.useEffect(() => {
    if (!id || !running) return;
    const timer = setInterval(() => {
      if (document.visibilityState !== "visible") return;
      storageApi
        .jobStatus(id)
        .then(setStatus)
        .catch(() => undefined);
    }, 700);
    return () => clearInterval(timer);
  }, [id, running]);

  React.useEffect(() => {
    if (!isTauri()) return;
    const un = listen<JobStatus>("wincore://storage-job", (e) => {
      if (e.payload.kind === kind) setStatus((cur) => (!cur || cur.id === e.payload.id ? e.payload : cur));
    });
    return () => void un.then((u) => u());
  }, [kind]);

  const start = async (req: Omit<ScanRequest, "kind">) => {
    try {
      const s = await storageApi.startScan({ ...req, kind });
      setStatus(s);
      return s;
    } catch (e) {
      toast.error(errorText(t, e));
      return null;
    }
  };
  const control = async (action: "pause" | "resume" | "cancel") => {
    if (!status) return;
    try {
      setStatus(await storageApi.jobControl(status.id, action));
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };
  return { status, loaded, running, start, control, setStatus };
}

export function phaseLabel(t: TFn, phase: string) {
  return tryKey(t, `sto.phase.${phase}`, phase.replace(/_/g, " "));
}

/** Real progress only: determinate when the backend knows the total, otherwise counters. */
export function ScanProgress({ status, onControl }: { status: JobStatus; onControl: (a: "pause" | "resume" | "cancel") => void }) {
  const t = useT();
  const paused = status.state === "paused";
  const running = RUNNING(status);
  const pct = status.percent;
  return (
    <Card>
      <CardBody className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Badge tone={running ? (paused ? "yellow" : "cyan") : status.state === "completed" ? "green" : status.state === "failed" ? "red" : "neutral"}>{tryKey(t, `sto.state.${status.state}`, status.state)}</Badge>
            <span>{phaseLabel(t, status.phase)}</span>
            {pct != null && (
              <span className="tabular text-muted">
                {pct.toFixed(1)}%{status.percentIsEstimate ? ` (${t("sto.estimate")})` : ""}
              </span>
            )}
          </div>
          {running && (
            <div className="flex gap-1.5">
              {paused ? (
                <Button size="sm" variant="secondary" onClick={() => onControl("resume")}>
                  <Play className="h-3.5 w-3.5" /> {t("sto.resume")}
                </Button>
              ) : (
                <Button size="sm" variant="secondary" onClick={() => onControl("pause")}>
                  <Pause className="h-3.5 w-3.5" /> {t("sto.pause")}
                </Button>
              )}
              <Button size="sm" variant="outline" onClick={() => onControl("cancel")}>
                <Square className="h-3.5 w-3.5" /> {t("common.cancel")}
              </Button>
            </div>
          )}
        </div>
        {running &&
          (pct != null ? (
            <Meter value={pct} tone="cyan" />
          ) : (
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-surface-2">
              <div className="h-full w-1/3 animate-pulse rounded-full bg-accent/60" />
            </div>
          ))}
        <div className="flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted tabular">
          <span>
            {t("sto.files")}: <b className="text-fg">{status.files.toLocaleString()}</b>
          </span>
          <span>
            {t("sto.folders")}: <b className="text-fg">{status.folders.toLocaleString()}</b>
          </span>
          <span>
            {t("sto.size")}: <b className="text-fg">{formatBytes(status.bytes)}</b>
          </span>
          {status.phaseTotal > 0 && (
            <span>
              {t("sto.step")}: {status.phaseDone.toLocaleString()} / {status.phaseTotal.toLocaleString()}
            </span>
          )}
          <span>
            {t("sto.elapsed")}: {formatDuration(Math.round(status.elapsedMs / 1000))}
          </span>
          {status.etaSecs != null && running && (
            <span>
              {t("sto.eta")}: {formatDuration(status.etaSecs)}
            </span>
          )}
          {status.errors > 0 && <span className="text-warning">{t("sto.unreadable", { n: status.errors })}</span>}
          {status.skipped > 0 && <span>{t("sto.skippedN", { n: status.skipped })}</span>}
        </div>
        {running && status.current && <div className="selectable truncate text-[11px] text-muted">{status.current}</div>}
        {status.error && <Notice tone="red">{status.error}</Notice>}
        {status.warnings.length > 0 && (
          <Notice tone="yellow">
            {status.warnings.slice(0, 5).map((w, i) => (
              <div key={i}>{w}</div>
            ))}
          </Notice>
        )}
      </CardBody>
    </Card>
  );
}

export const kindLabel = (t: TFn, k: string) => tryKey(t, `sto.kind.${k}`, k);

export function DriveBar({ d, compact }: { d: Drive; compact?: boolean }) {
  const t = useT();
  const freePct = d.total ? (d.free * 100) / d.total : 0;
  const tone: Tone = d.usagePct >= 95 ? "red" : d.usagePct >= 85 ? "yellow" : "cyan";
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between gap-2 text-sm">
        <div className="flex min-w-0 items-center gap-1.5">
          <span className="font-semibold">{d.letter}</span>
          <span className="truncate text-muted">{d.label || kindLabel(t, d.kind)}</span>
          {!compact && <Badge>{kindLabel(t, d.kind)}</Badge>}
          {d.isSystem && <Badge tone="blue">{t("sto.system")}</Badge>}
        </div>
        <span className="tabular text-xs text-muted">{d.ready ? t("sto.freeOf", { free: formatBytes(d.free), total: formatBytes(d.total) }) : t("sto.notReady")}</span>
      </div>
      {d.ready && <Meter value={d.usagePct} tone={tone} />}
      {!compact && d.ready && (
        <div className="flex flex-wrap gap-x-4 text-[11px] text-muted tabular">
          <span>{t("sto.usedPct", { pct: d.usagePct.toFixed(1) })}</span>
          <span>{t("sto.freePct", { pct: freePct.toFixed(1) })}</span>
          {d.fileSystem && <span>{d.fileSystem}</span>}
          {d.busType && <span>{d.busType}</span>}
          {d.model && <span className="truncate">{d.model}</span>}
        </div>
      )}
    </div>
  );
}

export function ProtectionTag({ level, reason }: { level: Protection; reason?: string | null }) {
  const t = useT();
  const tone: Tone = level === "protected" ? "red" : level === "high_risk" ? "yellow" : level === "review" ? "blue" : "green";
  return (
    <Tip content={reason ?? undefined}>
      <span>
        <Badge tone={tone}>{t(`sto.prot.${level}`)}</Badge>
      </span>
    </Tip>
  );
}

export function fileMenu(t: TFn, path: string): MenuItem[] {
  return [
    { label: t("sto.openLocation"), icon: <FolderOpen className="h-3.5 w-3.5" />, onSelect: () => void storageApi.reveal(path).catch((e) => toast.error(errorText(t, e))) },
    {
      label: t("sto.copyPath"),
      icon: <Copy className="h-3.5 w-3.5" />,
      onSelect: () => {
        void navigator.clipboard.writeText(path).then(() => toast.success(t("sto.copied")));
      },
    },
  ];
}

/** Confirmation for actions on found files: what, how many, how much, and how to undo. */
export async function confirmFileAction(t: TFn, action: ActionMode, count: number, bytes: number, opts: { highRisk?: boolean; folders?: boolean } = {}) {
  const what = opts.folders ? t("sto.nFolders", { n: count }) : t("sto.nFiles", { n: count, size: formatBytes(bytes) });
  const body =
    action === "delete"
      ? opts.folders
        ? t("sto.confirmEmptyBody")
        : t("sto.confirmDeleteBody")
      : action === "recycle"
        ? t("sto.confirmRecycleBody")
        : t("sto.confirmQuarantineBody");
  return confirm({
    title: t(`sto.confirm.${action}`, { what }),
    body,
    warning: opts.highRisk ? t("sto.highRiskWarning") : action === "delete" && !opts.folders ? t("sto.permanentWarning") : undefined,
    requireAck: action === "delete" && !opts.folders ? true : !!opts.highRisk,
    danger: action === "delete",
    confirmLabel: t(`sto.action.${action}`),
  });
}

export function ReportModal({ report, onClose }: { report: CleanReport | null; onClose: () => void }) {
  const t = useT();
  if (!report) return null;
  const r = report.record;
  const cols: Column<CleanItemRow>[] = [
    { key: "p", header: t("sto.path"), width: "minmax(260px,2fr)", render: (i) => <span className="selectable truncate">{i.path}</span>, sortValue: (i) => i.path },
    { key: "s", header: t("sto.size"), width: 90, align: "right", render: (i) => formatBytes(i.size), sortValue: (i) => i.size },
    { key: "r", header: t("sto.result"), width: 90, render: (i) => <Badge tone={i.result === "cleaned" ? "green" : i.result === "skipped" ? "yellow" : "red"}>{tryKey(t, `sto.res.${i.result}`, i.result)}</Badge> },
    { key: "m", header: t("sto.reason"), width: "minmax(200px,1.5fr)", render: (i) => <span className="text-muted">{i.message ?? ""}</span> },
  ];
  return (
    <Modal open onOpenChange={(o) => !o && onClose()} title={t("sto.reportTitle")} wide footer={<Button onClick={onClose}>{t("common.close")}</Button>}>
      <div className="flex flex-col gap-3">
        <div className="grid grid-cols-2 gap-2 text-sm sm:grid-cols-4">
          <Stat label={t("sto.cleaned")} value={`${r.filesCleaned.toLocaleString()} · ${formatBytes(r.bytesCleaned)}`} />
          <Stat label={t("sto.reclaimedMeasured")} value={r.reclaimed == null ? t("common.na") : formatBytes(Math.max(0, r.reclaimed))} />
          <Stat label={t("sto.skipped")} value={r.filesSkipped.toLocaleString()} />
          <Stat label={t("sto.failed")} value={r.filesFailed.toLocaleString()} tone={r.filesFailed ? "red" : undefined} />
        </div>
        <div className="flex flex-wrap gap-2 text-xs text-muted">
          {r.filesDeleted > 0 && <Badge>{t("sto.deletedN", { n: r.filesDeleted })}</Badge>}
          {r.filesRecycled > 0 && <Badge>{t("sto.recycledN", { n: r.filesRecycled })}</Badge>}
          {r.filesQuarantined > 0 && <Badge>{t("sto.quarantinedN", { n: r.filesQuarantined })}</Badge>}
          {report.elevationUsed && <Badge tone="yellow">UAC</Badge>}
          <span>{formatDuration(Math.round(r.durationMs / 1000))}</span>
        </div>
        {report.notes.map((n, i) => (
          <Notice key={i}>{n}</Notice>
        ))}
        {report.items.length > 0 && (
          <div className="flex h-64 flex-col">
            <DataTable rows={report.items} columns={cols} rowKey={(i) => i.path + i.result} emptyTitle="" />
          </div>
        )}
      </div>
    </Modal>
  );
}

export function Stat({ label, value, tone, hint }: { label: string; value: React.ReactNode; tone?: "red" | "green" | "yellow"; hint?: string }) {
  return (
    <div className="rounded-lg border border-border bg-surface-2/50 px-3 py-2">
      <div className="text-[11px] text-muted">{label}</div>
      <div className={`tabular text-base font-semibold ${tone === "red" ? "text-danger" : tone === "green" ? "text-success" : tone === "yellow" ? "text-warning" : ""}`}>{value}</div>
      {hint && <div className="text-[11px] text-muted">{hint}</div>}
    </div>
  );
}

/** Consent dialog for drives that are never scanned without permission. */
export async function consentFor(t: TFn, roots: string[], drives: Drive[]): Promise<string[] | null> {
  const need = drives.filter((d) => d.requiresConsent && roots.some((r) => r.toUpperCase().startsWith(d.letter)));
  if (!need.length) return [];
  const ok = await confirm({
    title: t("sto.consentTitle"),
    body: t("sto.consentBody", { drives: need.map((d) => `${d.letter} (${kindLabel(t, d.kind)})`).join(", ") }),
    confirmLabel: t("sto.scanAnyway"),
  });
  return ok ? need.map((d) => d.letter) : null;
}

export const PALETTE = ["#22d3ee", "#3b82f6", "#a78bfa", "#f472b6", "#f59e0b", "#10b981", "#ef4444", "#84cc16", "#14b8a6", "#e879f9", "#fb923c", "#94a3b8"];
