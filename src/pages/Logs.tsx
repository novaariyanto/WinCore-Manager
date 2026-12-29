import * as React from "react";
import { RefreshCw, Download, Trash2, Search } from "lucide-react";
import { api } from "@/services/api";
import { pickSavePath, stamp } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Badge, Button, ErrorBox, Input, KV, Loading, PageHeader, Select } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { Modal, confirm } from "@/components/ui/dialog";
import { RiskBadge } from "@/components/badges";
import { formatTime } from "@/utils/format";
import type { ActivityLog, LogQuery } from "@/types";

const MODULES = ["", "processes", "services", "startup", "tasks", "optimizer", "profiles", "automation", "whitelist", "backup", "settings", "data", "security"];
const PAGE = 500;

export default function Logs() {
  const t = useT();
  const run = useRunner();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const [search, setSearch] = React.useState("");
  const [debounced, setDebounced] = React.useState("");
  const [module, setModule] = React.useState("");
  const [result, setResult] = React.useState("");
  const [from, setFrom] = React.useState("");
  const [to, setTo] = React.useState("");
  const [limit, setLimit] = React.useState(PAGE);
  const [open, setOpen] = React.useState<ActivityLog | null>(null);

  React.useEffect(() => {
    const id = setTimeout(() => setDebounced(search), 250);
    return () => clearTimeout(id);
  }, [search]);

  const query: LogQuery = {
    search: debounced || null,
    module: module || null,
    result: result || null,
    fromTs: from ? new Date(from).getTime() : null,
    toTs: to ? new Date(to).getTime() + 86_399_999 : null,
    limit,
    offset: 0,
  };
  const logs = useAsync(() => api.queryLogs(query), [debounced, module, result, from, to, limit], 10_000);

  const exp = async (format: "csv" | "json") => {
    const path = await pickSavePath(`activity-log-${stamp()}.${format}`, format, format.toUpperCase());
    if (path) await run(() => api.exportLogs(path, format, { ...query, limit: null }), (n) => t("common.exported", { n }));
  };

  const cols: Column<ActivityLog>[] = [
    { key: "ts", header: t("common.time"), width: 170, sortValue: (l) => l.ts, render: (l) => formatTime(l.ts, lang) },
    { key: "mod", header: t("log.module"), width: 100, sortValue: (l) => l.module, render: (l) => <Badge>{l.module}</Badge> },
    { key: "act", header: t("log.action"), width: 170, sortValue: (l) => l.action, render: (l) => l.action },
    { key: "tg", header: t("log.target"), width: "minmax(180px, 1.5fr)", sortValue: (l) => l.target, render: (l) => `${l.target ?? ""}${l.targetPid ? ` (${l.targetPid})` : ""}` },
    {
      key: "res",
      header: t("common.result"),
      width: 90,
      sortValue: (l) => l.result,
      render: (l) => <Badge tone={l.result === "success" ? "green" : l.result === "blocked" ? "yellow" : "red"}>{l.result === "success" || l.result === "failed" || l.result === "blocked" ? t(`log.result.${l.result}`) : l.result}</Badge>,
    },
    { key: "risk", header: t("common.risk"), width: 80, sortValue: (l) => l.riskLevel, render: (l) => <RiskBadge risk={l.riskLevel} /> },
    { key: "by", header: t("log.by"), width: 100, sortValue: (l) => l.executedBy, render: (l) => l.executedBy },
    { key: "err", header: t("log.error"), width: "minmax(200px, 2fr)", render: (l) => <span className="text-danger">{l.errorMessage ?? ""}</span> },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("log.title")}
        subtitle={t("log.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={() => void logs.reload()}>
              <RefreshCw className="h-4 w-4" />
              {t("common.refresh")}
            </Button>
            <Button variant="secondary" onClick={() => void exp("csv")}>
              <Download className="h-4 w-4" />
              CSV
            </Button>
            <Button variant="secondary" onClick={() => void exp("json")}>
              <Download className="h-4 w-4" />
              JSON
            </Button>
            <Button
              variant="danger"
              onClick={async () => {
                if (await confirm({ title: t("log.clear"), body: t("log.clearConfirm"), danger: true, confirmLabel: t("common.delete") })) {
                  await run(() => api.clearLogs(), (n) => t("log.cleared", { n }));
                  void logs.reload();
                }
              }}
            >
              <Trash2 className="h-4 w-4" />
              {t("log.clear")}
            </Button>
          </>
        }
      />
      <div className="flex flex-wrap items-center gap-2">
        <div className="relative w-64">
          <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-muted" />
          <Input value={search} onChange={(e) => setSearch(e.target.value)} placeholder={t("common.search")} className="pl-8" />
        </div>
        <Select label={t("log.module")} value={module} onChange={setModule} options={MODULES.map((m) => ({ value: m, label: m || `${t("log.module")}: ${t("common.all")}` }))} />
        <Select
          label={t("common.result")}
          value={result}
          onChange={setResult}
          options={[
            { value: "", label: `${t("common.result")}: ${t("common.all")}` },
            { value: "success", label: t("log.result.success") },
            { value: "failed", label: t("log.result.failed") },
            { value: "blocked", label: t("log.result.blocked") },
          ]}
        />
        <label className="flex items-center gap-1 text-xs text-muted">
          {t("common.from")}
          <Input type="date" value={from} onChange={(e) => setFrom(e.target.value)} className="w-36" />
        </label>
        <label className="flex items-center gap-1 text-xs text-muted">
          {t("common.to")}
          <Input type="date" value={to} onChange={(e) => setTo(e.target.value)} className="w-36" />
        </label>
      </div>
      {logs.error && <ErrorBox message={errorText(t, logs.error)} onRetry={logs.reload} retryLabel={t("common.retry")} />}
      {logs.loading && !logs.data ? (
        <Loading label={t("common.loading")} />
      ) : (
        <DataTable rows={logs.data?.rows ?? []} columns={cols} rowKey={(l) => String(l.id)} initialSort={{ key: "ts", desc: true }} onActivate={setOpen} onSelect={undefined} emptyTitle={t("common.noData")} />
      )}
      <div className="flex items-center justify-between text-xs text-muted">
        <span>
          {t("log.total", { n: logs.data?.total ?? 0 })} · {t("common.items", { n: logs.data?.rows.length ?? 0 })}
        </span>
        {logs.data && logs.data.total > logs.data.rows.length && (
          <Button size="sm" variant="secondary" onClick={() => setLimit((l) => l + PAGE)}>
            +{PAGE}
          </Button>
        )}
      </div>
      {open && (
        <Modal open onOpenChange={(o) => !o && setOpen(null)} title={`${open.module} · ${open.action}`} wide>
          <KV
            rows={[
              [t("common.time"), formatTime(open.ts, lang)],
              [t("log.target"), open.target ?? t("common.na")],
              ["PID", open.targetPid ? String(open.targetPid) : t("common.na")],
              [t("log.by"), open.executedBy],
              [t("common.result"), open.result],
              [t("common.risk"), open.riskLevel],
              [t("log.prev"), open.previousValue ?? t("common.na")],
              [t("log.new"), open.newValue ?? t("common.na")],
              [t("log.error"), open.errorCode ? `${open.errorCode}: ${open.errorMessage ?? ""}` : (open.errorMessage ?? t("common.na"))],
            ]}
          />
        </Modal>
      )}
    </div>
  );
}
