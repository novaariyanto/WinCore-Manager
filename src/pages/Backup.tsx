import * as React from "react";
import { toast } from "sonner";
import { ArchiveRestore, Download, Upload, Plus, ShieldPlus, RotateCcw, RefreshCw } from "lucide-react";
import { api } from "@/services/api";
import { pickOpenPath, pickSavePath, stamp } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText, restoreWithConflict } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Badge, Button, Card, CardHeader, ErrorBox, Loading, Notice, PageHeader } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { confirm } from "@/components/ui/dialog";
import { formatTime } from "@/utils/format";
import type { BackupItem, Snapshot } from "@/types";

const short = (v: unknown) => {
  if (v === null || v === undefined) return "";
  const s = typeof v === "string" ? v : JSON.stringify(v);
  return s.length > 120 ? `${s.slice(0, 117)}…` : s;
};

export default function Backup() {
  const t = useT();
  const run = useRunner();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const snaps = useAsync(() => api.listSnapshots(), []);
  const pending = useAsync(() => api.pendingSystemChanges(), []);
  const [sel, setSel] = React.useState<Snapshot | null>(null);
  const items = useAsync<BackupItem[]>(() => (sel ? api.listBackupItems(sel.id) : Promise.resolve([])), [sel?.id]);
  const [busy, setBusy] = React.useState(false);

  const reloadAll = () => {
    void snaps.reload();
    void items.reload();
    void pending.reload();
  };

  const restoreItem = async (it: BackupItem) => {
    const r = await restoreWithConflict(t, (force) => api.restoreBackupItem(it.id, force), confirm);
    if (r) (r.success ? toast.success : toast.error)(`${it.targetId}: ${r.message}`);
    reloadAll();
  };

  const restoreSnap = async (s: Snapshot) => {
    if (!(await confirm({ title: t("bk.restoreConfirm", { n: s.itemCount }), body: t("bk.restoreBody") }))) return;
    setBusy(true);
    try {
      const res = await api.restoreSnapshot(s.id, false);
      const ok = res.filter((r) => r.success).length;
      const conflicts = res.filter((r) => !r.success && r.code?.toLowerCase() === "conflict");
      const failed = res.filter((r) => !r.success && r.code?.toLowerCase() !== "conflict");
      toast[failed.length ? "warning" : "success"](t("bg.closedResult", { ok, fail: failed.length + conflicts.length }), {
        description: [...conflicts, ...failed].slice(0, 6).map((r) => `${r.target}: ${r.message}`).join("\n") || undefined,
      });
      if (conflicts.length && (await confirm({ title: t("bk.conflict"), body: t("bk.conflictBody", { msg: conflicts.map((c) => `${c.target}: ${c.message}`).join("\n") }), confirmLabel: t("bk.overwrite"), danger: true }))) {
        const res2 = await api.restoreSnapshot(s.id, true);
        toast.info(t("bg.closedResult", { ok: res2.filter((r) => r.success).length, fail: res2.filter((r) => !r.success).length }));
      }
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
      reloadAll();
    }
  };

  const scols: Column<Snapshot>[] = [
    { key: "t", header: t("common.time"), width: 170, sortValue: (s) => s.createdAt, render: (s) => formatTime(s.createdAt, lang) },
    { key: "l", header: t("common.name"), width: "minmax(160px, 2fr)", sortValue: (s) => s.label, render: (s) => s.label },
    { key: "k", header: t("common.type"), width: 90, render: (s) => <Badge>{s.kind}</Badge> },
    { key: "n", header: t("bk.items"), width: 60, align: "right", render: (s) => s.itemCount },
    { key: "p", header: t("common.restore"), width: 70, align: "right", render: (s) => (s.pending ? <Badge tone="yellow">{s.pending}</Badge> : "") },
  ];

  const icols: Column<BackupItem>[] = [
    { key: "t", header: t("common.time"), width: 150, sortValue: (i) => i.createdAt, render: (i) => formatTime(i.createdAt, lang) },
    { key: "k", header: t("common.type"), width: 90, render: (i) => <Badge tone="blue">{i.targetKind}</Badge> },
    { key: "o", header: t("bk.operation"), width: 110, render: (i) => i.operation },
    { key: "tg", header: t("bk.target"), width: 180, render: (i) => i.targetId },
    { key: "pv", header: t("bk.previous"), width: 220, render: (i) => <code className="font-mono text-[11px] text-muted">{short(i.previousValue)}</code> },
    { key: "nv", header: t("bk.current"), width: 200, render: (i) => <code className="font-mono text-[11px] text-muted">{short(i.newValue)}</code> },
    {
      key: "st",
      header: t("bk.status"),
      width: 100,
      render: (i) => <Badge tone={i.restoreStatus === "restored" ? "green" : i.restoreStatus === "conflict" ? "yellow" : i.restoreStatus === "failed" ? "red" : "neutral"}>{i.restoreStatus}</Badge>,
    },
    {
      key: "r",
      header: "",
      width: 100,
      render: (i) => (
        <Button size="sm" variant="secondary" onClick={() => void restoreItem(i)}>
          <RotateCcw className="h-3.5 w-3.5" />
          {t("common.restore")}
        </Button>
      ),
    },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("bk.title")}
        subtitle={t("bk.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={reloadAll}>
              <RefreshCw className="h-4 w-4" />
              {t("common.refresh")}
            </Button>
            <Button
              variant="secondary"
              onClick={async () => {
                const p = await pickOpenPath(["json"], "WinCore backup");
                if (p) {
                  const id = await run(() => api.importBackup(p));
                  if (id !== undefined) toast.success(t("bk.imported", { id }));
                  reloadAll();
                }
              }}
            >
              <Upload className="h-4 w-4" />
              {t("common.import")}
            </Button>
            <Button
              variant="secondary"
              onClick={async () => {
                if (await confirm({ title: t("bk.restorePoint"), body: t("bk.restorePointBody") })) {
                  const r = await run(() => api.createRestorePoint("WinCore Manager manual restore point"));
                  if (r) (r.success ? toast.success : toast.error)(r.message);
                }
              }}
            >
              <ShieldPlus className="h-4 w-4" />
              {t("bk.restorePoint")}
            </Button>
            <Button
              onClick={async () => {
                const r = await run(() => api.createSnapshot(t("bk.createLabel")));
                if (r) toast.success(t("bk.created", { n: r[1] }));
                reloadAll();
              }}
            >
              <Plus className="h-4 w-4" />
              {t("bk.create")}
            </Button>
          </>
        }
      />
      {pending.data ? <Notice tone="yellow">{t("bk.pending", { n: pending.data })}</Notice> : null}
      {snaps.error && <ErrorBox message={errorText(t, snaps.error)} onRetry={snaps.reload} retryLabel={t("common.retry")} />}
      <div className="grid min-h-0 flex-1 gap-3 xl:grid-cols-[minmax(380px,2fr)_3fr]">
        <Card className="flex min-h-[300px] flex-col">
          <CardHeader title={t("bk.snapshots")} icon={<ArchiveRestore className="h-4 w-4" />} />
          <div className="flex min-h-0 flex-1 flex-col p-2">
            {snaps.loading ? <Loading label={t("common.loading")} /> : <DataTable rows={snaps.data ?? []} columns={scols} rowKey={(s) => String(s.id)} initialSort={{ key: "t", desc: true }} selectedKey={sel ? String(sel.id) : null} onSelect={setSel} emptyTitle={t("common.noData")} />}
          </div>
        </Card>
        <Card className="flex min-h-[300px] flex-col">
          <CardHeader
            title={sel ? `${t("bk.items")}: ${sel.label}` : t("bk.items")}
            actions={
              sel && (
                <>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={async () => {
                      const p = await pickSavePath(`wincore-backup-${sel.id}-${stamp()}.json`, "json", "JSON");
                      if (p) await run(() => api.exportBackup(sel.id, p), t("common.exportedFile", { path: p }));
                    }}
                  >
                    <Download className="h-3.5 w-3.5" />
                    {t("common.export")}
                  </Button>
                  <Button size="sm" loading={busy} onClick={() => void restoreSnap(sel)}>
                    <RotateCcw className="h-3.5 w-3.5" />
                    {t("bk.restoreAll")}
                  </Button>
                </>
              )
            }
          />
          <div className="flex min-h-0 flex-1 flex-col p-2">
            {!sel ? (
              <div className="p-6 text-center text-sm text-muted">{t("bk.selectSnapshot")}</div>
            ) : items.error ? (
              <ErrorBox message={errorText(t, items.error)} />
            ) : (
              <DataTable rows={items.data ?? []} columns={icols} rowKey={(i) => String(i.id)} initialSort={{ key: "t", desc: true }} emptyTitle={t("common.noData")} />
            )}
          </div>
        </Card>
      </div>
    </div>
  );
}
