import * as React from "react";
import { toast } from "sonner";
import { RefreshCw, Download, Undo2, FolderOpen, Search } from "lucide-react";
import { api } from "@/services/api";
import { pickSavePath, stamp } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText, restoreWithConflict } from "@/hooks/useActions";
import { useT } from "@/locales";
import { Badge, Button, ErrorBox, Input, Loading, Notice, PageHeader, Switch, Tip } from "@/components/ui";
import { DataTable, type Column, type MenuItem } from "@/components/ui/data-table";
import { confirm } from "@/components/ui/dialog";
import { ProcessIcon } from "@/components/process-icon";
import type { StartupEntry } from "@/types";

export default function Startup() {
  const t = useT();
  const run = useRunner();
  const list = useAsync(() => api.listStartup(), []);
  const [q, setQ] = React.useState("");
  const [selected, setSelected] = React.useState<string | null>(null);
  const [busy, setBusy] = React.useState<string | null>(null);

  const rows = React.useMemo(() => {
    const s = q.trim().toLowerCase();
    return (list.data ?? []).filter((e) => !s || e.name.toLowerCase().includes(s) || e.command.toLowerCase().includes(s) || (e.publisher ?? "").toLowerCase().includes(s));
  }, [list.data, q]);

  const toggle = async (e: StartupEntry, enabled: boolean) => {
    if (e.protected) return;
    if (!enabled && !(await confirm({ title: t("su.disableConfirm", { name: e.name }), body: `${e.command}\n\n${t("su.reversible")}`, warning: e.requiresAdmin ? t("common.requiresAdmin") : undefined }))) return;
    setBusy(e.id);
    try {
      const r = await api.setStartupEnabled(e.id, enabled);
      (r.success ? toast.success : toast.error)(r.success ? t("su.toggled", { name: e.name, state: enabled ? t("common.enabled") : t("common.disabled") }) : r.message);
      await list.reload();
    } catch (err) {
      toast.error(errorText(t, err));
    } finally {
      setBusy(null);
    }
  };

  const columns: Column<StartupEntry>[] = [
    {
      key: "on",
      header: t("common.status"),
      width: 80,
      sortValue: (e) => e.enabled,
      render: (e) => (
        <span onClick={(ev) => ev.stopPropagation()}>
          <Switch checked={e.enabled} disabled={e.protected || busy === e.id} onCheckedChange={(v) => void toggle(e, v)} label={e.name} />
        </span>
      ),
    },
    {
      key: "name",
      header: t("common.name"),
      width: "minmax(200px, 1.4fr)",
      sortValue: (e) => e.name,
      render: (e) => (
        <span className="flex items-center gap-2">
          <ProcessIcon path={e.executable} />
          <span className="truncate">{e.name}</span>
          {!e.exists && <Badge tone="red">{t("su.missing")}</Badge>}
          {e.protected && <Badge tone="blue">{t("common.protected")}</Badge>}
        </span>
      ),
    },
    { key: "pub", header: t("common.publisher"), width: 170, sortValue: (e) => e.publisher, render: (e) => e.publisher ?? <span className="text-muted">{t("common.na")}</span> },
    { key: "loc", header: t("common.location"), width: 190, sortValue: (e) => e.locationLabel, render: (e) => <span className="text-muted">{e.locationLabel}</span> },
    { key: "type", header: t("common.type"), width: 110, sortValue: (e) => e.startupType, render: (e) => e.startupType },
    { key: "impact", header: t("su.impact"), width: 90, sortValue: (e) => e.impact, render: (e) => e.impact ?? <Tip content="Windows does not expose a startup impact measurement for this entry."><span className="text-muted">{t("common.na")}</span></Tip> },
    { key: "admin", header: "UAC", width: 60, sortValue: (e) => e.requiresAdmin, render: (e) => (e.requiresAdmin ? <Badge tone="yellow">UAC</Badge> : null) },
    { key: "rec", header: t("common.recommendation"), width: 220, render: (e) => <span className="text-muted">{e.recommendation}</span> },
    { key: "cmd", header: t("su.command"), width: 420, sortValue: (e) => e.command, render: (e) => <code className="font-mono text-xs text-muted">{e.command}</code> },
  ];

  const menu = (e: StartupEntry): MenuItem[] => [
    { label: e.enabled ? t("common.disable") : t("common.enable"), disabled: e.protected, onSelect: () => void toggle(e, !e.enabled) },
    {
      label: t("su.restoreOriginal"),
      icon: <Undo2 className="h-3.5 w-3.5" />,
      onSelect: async () => {
        const r = await restoreWithConflict(t, (force) => api.restoreStartup(e.id, force), confirm);
        if (r) (r.success ? toast.success : toast.error)(r.message);
        void list.reload();
      },
    },
    { label: t("common.openLocation"), icon: <FolderOpen className="h-3.5 w-3.5" />, disabled: !e.executable || !e.exists, onSelect: () => e.executable && void run(() => api.openFileLocation(e.executable!)) },
  ];

  const exportCsv = async () => {
    const path = await pickSavePath(`startup-${stamp()}.csv`, "csv", "CSV");
    if (path) await run(() => api.exportStartupCsv(path), (n) => t("common.exported", { n }));
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("su.title")}
        subtitle={t("su.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={() => void list.reload()}>
              <RefreshCw className="h-4 w-4" />
              {t("common.refresh")}
            </Button>
            <Button variant="secondary" onClick={() => void exportCsv()}>
              <Download className="h-4 w-4" />
              {t("common.exportCsv")}
            </Button>
          </>
        }
      />
      <Notice tone="green">{t("su.reversible")}</Notice>
      <div className="flex items-center">
        <div className="relative ml-auto w-72">
          <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-muted" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("common.search")} className="pl-8" />
        </div>
      </div>
      {list.error && <ErrorBox message={errorText(t, list.error)} onRetry={list.reload} retryLabel={t("common.retry")} />}
      {list.loading && !list.data ? (
        <Loading label={t("common.loading")} />
      ) : (
        <DataTable rows={rows} columns={columns} rowKey={(e) => e.id} initialSort={{ key: "name", desc: false }} selectedKey={selected} onSelect={(e) => setSelected(e.id)} contextMenu={menu} emptyTitle={t("common.noResults")} />
      )}
      <div className="text-xs text-muted">{t("common.items", { n: rows.length })}</div>
    </div>
  );
}
