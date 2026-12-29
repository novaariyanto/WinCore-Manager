import * as React from "react";
import { toast } from "sonner";
import { RefreshCw, XCircle, ShieldPlus, FolderOpen, Search } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useT } from "@/locales";
import { Badge, Button, Checkbox, ErrorBox, Input, Loading, Notice, PageHeader, Tip } from "@/components/ui";
import { DataTable, type Column, type MenuItem } from "@/components/ui/data-table";
import { confirm } from "@/components/ui/dialog";
import { RiskBadge, SafetyBadge } from "@/components/badges";
import { ProcessIcon } from "@/components/process-icon";
import { formatBytes, formatDuration, formatPct } from "@/utils/format";
import type { BackgroundApp } from "@/types";

export default function BackgroundApps() {
  const t = useT();
  const run = useRunner();
  const list = useAsync(() => api.getBackgroundApps(), [], 5000);
  const [checked, setChecked] = React.useState<Set<string>>(new Set());
  const [selected, setSelected] = React.useState<string | null>(null);
  const [q, setQ] = React.useState("");
  const [force, setForce] = React.useState(false);
  const [busy, setBusy] = React.useState(false);

  const rows = React.useMemo(() => {
    const s = q.trim().toLowerCase();
    return (list.data ?? []).filter((a) => !s || a.name.toLowerCase().includes(s) || (a.publisher ?? "").toLowerCase().includes(s));
  }, [list.data, q]);

  const closable = (a: BackgroundApp) => !a.protected && a.safety !== "protected";

  const close = async (apps: BackgroundApp[]) => {
    const targets = apps.filter(closable);
    if (!targets.length) return;
    const risky = targets.some((a) => a.safety === "essential" || a.safety === "unknown");
    const ok = await confirm({
      title: t("bg.closeConfirm", { n: targets.length }),
      body: `${t("bg.closeBody")}\n\n${targets.map((a) => `• ${a.name} (${a.processCount})`).join("\n")}`,
      warning: risky ? t("proc.unknownWarn") : undefined,
      requireAck: risky,
      danger: true,
    });
    if (!ok) return;
    setBusy(true);
    try {
      const res = await api.closeBackgroundApps(
        targets.flatMap((a) => a.processes),
        force,
      );
      const okN = res.filter((r) => r.success).length;
      const fail = res.filter((r) => !r.success);
      (fail.length ? toast.warning : toast.success)(t("bg.closedResult", { ok: okN, fail: fail.length }), {
        description: fail.slice(0, 6).map((f) => `${f.target}: ${f.message}`).join("\n") || undefined,
      });
      setChecked(new Set());
      await list.reload();
    } catch (e) {
      toast.error(errorText(t, e));
    } finally {
      setBusy(false);
    }
  };

  const columns: Column<BackgroundApp>[] = [
    {
      key: "name",
      header: t("common.name"),
      width: "minmax(220px, 2fr)",
      sortValue: (a) => a.name,
      render: (a) => (
        <span className="flex items-center gap-2">
          <ProcessIcon path={a.exePath} />
          <span className="truncate">{a.name}</span>
          {a.whitelisted && <Badge tone="green">{t("common.whitelisted")}</Badge>}
        </span>
      ),
    },
    { key: "pub", header: t("common.publisher"), width: 170, sortValue: (a) => a.publisher, render: (a) => a.publisher ?? <span className="text-muted">{t("common.na")}</span> },
    { key: "n", header: t("bg.processCount"), width: 80, align: "right", sortValue: (a) => a.processCount, render: (a) => a.processCount },
    { key: "cpu", header: t("proc.cpu"), width: 70, align: "right", sortValue: (a) => a.cpu, render: (a) => formatPct(a.cpu) },
    { key: "ram", header: t("proc.memory"), width: 90, align: "right", sortValue: (a) => a.workingSet, render: (a) => formatBytes(a.workingSet) },
    { key: "bg", header: t("bg.backgroundFor"), width: 110, align: "right", sortValue: (a) => a.backgroundSecs, render: (a) => formatDuration(a.backgroundSecs) },
    { key: "cat", header: t("proc.category"), width: 100, sortValue: (a) => a.category, render: (a) => t(`category.${a.category}` as const) },
    { key: "safety", header: t("proc.safety"), width: 130, sortValue: (a) => a.safety, render: (a) => <SafetyBadge safety={a.safety} tooltip={a.reasons.join("; ")} /> },
    { key: "risk", header: t("common.risk"), width: 80, sortValue: (a) => a.risk, render: (a) => <RiskBadge risk={a.risk} /> },
    {
      key: "rec",
      header: t("common.recommendation"),
      width: "minmax(220px, 2fr)",
      render: (a) => (
        <Tip content={a.recommendation}>
          <span className="text-muted">{a.recommendation}</span>
        </Tip>
      ),
    },
  ];

  const menu = (a: BackgroundApp): MenuItem[] => [
    { label: t("common.close"), icon: <XCircle className="h-3.5 w-3.5" />, danger: true, disabled: !closable(a), onSelect: () => void close([a]) },
    {
      label: t("proc.addWhitelist"),
      icon: <ShieldPlus className="h-3.5 w-3.5" />,
      disabled: a.whitelisted || !a.exePath,
      onSelect: () => void run(() => api.addWhitelist({ exePath: a.exePath, exeName: a.name, publisher: a.publisher ?? null, note: "Added from Background Apps" }, false), t("wl.added")).then(list.reload),
    },
    { label: t("common.openLocation"), icon: <FolderOpen className="h-3.5 w-3.5" />, disabled: !a.exePath, onSelect: () => a.exePath && void run(() => api.openFileLocation(a.exePath!)) },
  ];

  const selApps = rows.filter((a) => checked.has(a.key));

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <PageHeader
        title={t("bg.title")}
        subtitle={t("bg.subtitle")}
        actions={
          <>
            <Button variant="secondary" onClick={() => void list.reload()}>
              <RefreshCw className="h-4 w-4" />
              {t("common.refresh")}
            </Button>
            <Button variant="danger" disabled={!selApps.length} loading={busy} onClick={() => void close(selApps)}>
              <XCircle className="h-4 w-4" />
              {t("bg.closeSelected")} {selApps.length > 0 && `(${selApps.length})`}
            </Button>
          </>
        }
      />
      <Notice>{t("bg.closeBody")}</Notice>
      <div className="flex flex-wrap items-center gap-3">
        <Checkbox checked={force} onChange={setForce} label={t("bg.forceRemaining")} />
        <div className="relative ml-auto w-72">
          <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-muted" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("common.search")} className="pl-8" />
        </div>
      </div>
      {list.error && <ErrorBox message={errorText(t, list.error)} onRetry={list.reload} retryLabel={t("common.retry")} />}
      {list.loading && !list.data ? (
        <Loading label={t("common.loading")} />
      ) : (
        <DataTable
          rows={rows}
          columns={columns}
          rowKey={(a) => a.key}
          initialSort={{ key: "ram", desc: true }}
          selectedKey={selected}
          onSelect={(a) => setSelected(a.key)}
          contextMenu={menu}
          checked={checked}
          onCheckedChange={setChecked}
          canCheck={closable}
          emptyTitle={t("bg.empty")}
        />
      )}
      <div className="text-xs text-muted">
        {t("common.items", { n: rows.length })} · {t("common.selected", { n: selApps.length })}
      </div>
    </div>
  );
}
