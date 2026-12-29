import * as React from "react";
import { toast } from "sonner";
import { ChevronRight, Play, FolderSearch, Ban, Files, Copy as CopyIcon } from "lucide-react";
import { storageApi } from "@/services/storage";
import { errorText } from "@/hooks/useActions";
import { useT, tryKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Badge, Button, Card, CardBody, CardHeader, Checkbox, EmptyState, ErrorBox, Notice, Select } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { formatBytes, formatTime } from "@/utils/format";
import type { NodeView, TreeLevel } from "@/types/storage";
import { StorageNav } from "./index";
import { PALETTE, ScanProgress, consentFor, fileMenu, useJob } from "./shared";
import { LocationPicker, useDefaultRoots } from "./ScanSetup";

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
  n: NodeView;
}

/** Squarified treemap layout (Bruls et al.) for the children of one folder. */
function squarify(items: NodeView[], x: number, y: number, w: number, h: number): Rect[] {
  const total = items.reduce((s, i) => s + i.size, 0);
  if (!total || w <= 0 || h <= 0) return [];
  const scale = (w * h) / total;
  const areas = items.map((n) => ({ n, a: n.size * scale })).filter((i) => i.a > 0);
  const out: Rect[] = [];
  let row: typeof areas = [];
  let rx = x,
    ry = y,
    rw = w,
    rh = h;
  const worst = (r: typeof areas, side: number) => {
    const s = r.reduce((t, i) => t + i.a, 0);
    const mx = Math.max(...r.map((i) => i.a));
    const mn = Math.min(...r.map((i) => i.a));
    return Math.max((side * side * mx) / (s * s), (s * s) / (side * side * mn));
  };
  const layout = (r: typeof areas) => {
    const s = r.reduce((t, i) => t + i.a, 0);
    if (rw >= rh) {
      const cw = s / rh;
      let cy = ry;
      for (const i of r) {
        const ch = i.a / cw;
        out.push({ x: rx, y: cy, w: cw, h: ch, n: i.n });
        cy += ch;
      }
      rx += cw;
      rw -= cw;
    } else {
      const ch = s / rw;
      let cx = rx;
      for (const i of r) {
        const cw = i.a / ch;
        out.push({ x: cx, y: ry, w: cw, h: ch, n: i.n });
        cx += cw;
      }
      ry += ch;
      rh -= ch;
    }
  };
  for (const it of areas) {
    const side = Math.min(rw, rh);
    if (row.length === 0 || worst([...row, it], side) <= worst(row, side)) row.push(it);
    else {
      layout(row);
      row = [it];
    }
  }
  if (row.length) layout(row);
  return out;
}

function Treemap({ nodes, onOpen }: { nodes: NodeView[]; onOpen: (n: NodeView) => void }) {
  const ref = React.useRef<HTMLDivElement>(null);
  const [size, setSize] = React.useState({ w: 800, h: 260 });
  React.useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setSize({ w: el.clientWidth, h: 260 }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const rects = React.useMemo(() => squarify(nodes.filter((n) => n.size > 0).slice(0, 300), 0, 0, size.w, size.h), [nodes, size]);
  return (
    <div ref={ref} className="relative h-[260px] w-full overflow-hidden rounded-lg border border-border">
      <svg width={size.w} height={size.h} role="img">
        {rects.map((r, i) => (
          <g key={r.n.id} onClick={() => r.n.hasChildren && onOpen(r.n)} style={{ cursor: r.n.hasChildren ? "pointer" : "default" }}>
            <rect x={r.x} y={r.y} width={Math.max(0, r.w - 1)} height={Math.max(0, r.h - 1)} fill={PALETTE[i % PALETTE.length]} fillOpacity={r.n.id === 0 ? 0.2 : 0.55} rx={2}>
              <title>{`${r.n.path || r.n.name}\n${formatBytes(r.n.size)} (${r.n.percent.toFixed(1)}%)`}</title>
            </rect>
            {r.w > 70 && r.h > 28 && (
              <text x={r.x + 5} y={r.y + 15} fontSize={11} className="fill-current" style={{ pointerEvents: "none" }}>
                {r.n.name.length > r.w / 7 ? `${r.n.name.slice(0, Math.max(3, Math.floor(r.w / 7) - 1))}…` : r.n.name}
                <tspan x={r.x + 5} dy={13} fontSize={10} opacity={0.75}>
                  {formatBytes(r.n.size)}
                </tspan>
              </text>
            )}
          </g>
        ))}
      </svg>
    </div>
  );
}

export default function Analyzer() {
  const t = useT();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const { go, arg } = React.useContext(StorageNav);
  const job = useJob("analyzer");
  const [scanType, setScanType] = React.useState<"quick" | "full" | "custom">("full");
  const [roots, setRoots] = useDefaultRoots();
  const [alloc, setAlloc] = React.useState(false);
  const [level, setLevel] = React.useState<TreeLevel | null>(null);
  const [err, setErr] = React.useState<string | null>(null);
  const done = job.status?.state === "completed";
  const jobId = job.status?.id;

  const load = React.useCallback(
    async (nodeId?: number) => {
      if (!jobId) return;
      try {
        setLevel(await storageApi.tree(jobId, nodeId));
        setErr(null);
      } catch (e) {
        setErr(errorText(t, e));
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [jobId],
  );
  React.useEffect(() => {
    if (done) void load();
    else setLevel(null);
  }, [done, load]);

  const start = async (type = scanType) => {
    const drives = await storageApi.drives();
    const r = type === "quick" ? [] : roots;
    const consent = await consentFor(t, r, drives);
    if (consent === null) return;
    await job.start({ scanType: type, roots: r, consentDrives: consent, withAllocated: alloc });
  };
  React.useEffect(() => {
    if (arg === "quick" && job.loaded && !job.running) {
      setScanType("quick");
      void start("quick");
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [arg, job.loaded]);

  const exclude = async (n: NodeView) => {
    try {
      await storageApi.addExclusion("folder", n.path);
      toast.success(t("sto.excluded", { path: n.path }));
    } catch (e) {
      toast.error(errorText(t, e));
    }
  };

  const cols: Column<NodeView>[] = [
    {
      key: "name",
      header: t("common.name"),
      width: "minmax(240px,2fr)",
      sortValue: (n) => n.name.toLowerCase(),
      render: (n) => (
        <span className="flex min-w-0 items-center gap-1.5">
          {n.hasChildren ? <ChevronRight className="h-3.5 w-3.5 shrink-0 text-muted" /> : <span className="w-3.5" />}
          <span className="truncate">{n.name}</span>
          {n.status !== "ok" && <Badge tone="yellow">{tryKey(t, `sto.node.${n.status}`, n.status)}</Badge>}
          {n.cloudFiles > 0 && <Badge tone="blue">{t("sto.cloudN", { n: n.cloudFiles })}</Badge>}
        </span>
      ),
    },
    { key: "size", header: t("sto.size"), width: 100, align: "right", sortValue: (n) => n.size, render: (n) => formatBytes(n.size) },
    ...(level?.withAllocated ? [{ key: "alloc", header: t("sto.onDisk"), width: 100, align: "right" as const, sortValue: (n: NodeView) => n.allocated ?? 0, render: (n: NodeView) => formatBytes(n.allocated ?? 0) }] : []),
    {
      key: "pct",
      header: "%",
      width: 120,
      sortValue: (n) => n.percent,
      render: (n) => (
        <div className="flex w-full items-center gap-1.5">
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-surface-2">
            <div className="h-full bg-accent" style={{ width: `${Math.min(100, n.percent)}%` }} />
          </div>
          <span className="tabular w-10 text-right text-xs">{n.percent.toFixed(1)}</span>
        </div>
      ),
    },
    { key: "files", header: t("sto.files"), width: 90, align: "right", sortValue: (n) => n.files, render: (n) => n.files.toLocaleString() },
    { key: "folders", header: t("sto.folders"), width: 80, align: "right", sortValue: (n) => n.folders, render: (n) => n.folders.toLocaleString() },
    { key: "mod", header: t("sto.modified"), width: 150, sortValue: (n) => n.modified, render: (n) => (n.modified ? formatTime(n.modified, lang) : "") },
  ];

  const s = job.status;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <Card>
        <CardHeader title={t("sto.tab.analyzer")} subtitle={t("sto.analyzerHint")} />
        <CardBody className="flex flex-col gap-2.5">
          <div className="flex flex-wrap items-center gap-2">
            <Select
              value={scanType}
              onChange={(v) => setScanType(v as typeof scanType)}
              options={[
                { value: "quick", label: t("sto.scanQuick") },
                { value: "full", label: t("sto.scanFull") },
                { value: "custom", label: t("sto.scanCustom") },
              ]}
            />
            <Checkbox checked={alloc} onChange={setAlloc} label={t("sto.withAllocated")} />
            <Button onClick={() => void start()} disabled={job.running || (scanType !== "quick" && roots.length === 0)}>
              <Play className="h-4 w-4" /> {t("sto.startScan")}
            </Button>
          </div>
          {scanType === "quick" ? <div className="text-xs text-muted">{t("sto.quickHint")}</div> : <LocationPicker roots={roots} onChange={setRoots} />}
        </CardBody>
      </Card>

      {s && <ScanProgress status={s} onControl={job.control} />}
      {err && <ErrorBox message={err} />}

      {level && (
        <>
          <div className="flex flex-wrap items-center gap-1 text-sm">
            {level.ancestors.map((a, i) => (
              <React.Fragment key={a.id}>
                {i > 0 && <ChevronRight className="h-3.5 w-3.5 text-muted" />}
                <button type="button" className="rounded px-1 hover:bg-surface-2" onClick={() => void load(a.id)}>
                  {a.id === 0 ? t("sto.scanRoot") : a.name}
                </button>
              </React.Fragment>
            ))}
            <span className="ml-auto text-xs text-muted tabular">
              {formatBytes(level.node.size)} · {t("sto.nFilesShort", { n: level.node.files.toLocaleString() })}
              {level.withAllocated && ` · ${t("sto.onDisk")}: ${formatBytes(level.node.allocated ?? 0)}`}
            </span>
          </div>
          {level.node.status !== "ok" && <Notice tone="yellow">{t("sto.partialFolder")}</Notice>}
          <Treemap nodes={level.children} onOpen={(n) => void load(n.id)} />
          <div className="flex flex-wrap gap-1.5">
            {level.categories
              .filter((c) => c.bytes > 0)
              .sort((a, b) => b.bytes - a.bytes)
              .map((c) => (
                <Badge key={c.category}>
                  {tryKey(t, `sto.cat.${c.category}`, c.category)}: {formatBytes(c.bytes)}
                </Badge>
              ))}
          </div>
          <div className="flex min-h-[320px] flex-1 flex-col">
            <DataTable
              rows={level.children}
              columns={cols}
              rowKey={(n) => String(n.id)}
              initialSort={{ key: "size", desc: true }}
              onActivate={(n) => n.hasChildren && void load(n.id)}
              contextMenu={(n) => [
                ...(n.hasChildren ? [{ label: t("sto.openFolder"), icon: <FolderSearch className="h-3.5 w-3.5" />, onSelect: () => void load(n.id) }] : []),
                ...fileMenu(t, n.path),
                { label: t("sto.findLargeHere"), icon: <Files className="h-3.5 w-3.5" />, onSelect: () => go("large", n.path), separatorBefore: true },
                { label: t("sto.findDupHere"), icon: <CopyIcon className="h-3.5 w-3.5" />, onSelect: () => go("duplicates", n.path) },
                { label: t("sto.addExclusion"), icon: <Ban className="h-3.5 w-3.5" />, onSelect: () => void exclude(n), separatorBefore: true },
              ]}
              emptyTitle={t("sto.emptyFolderView")}
            />
          </div>
        </>
      )}
      {!s && job.loaded && <EmptyState title={t("sto.noAnalyzer")} detail={t("sto.noAnalyzerDetail")} />}
    </div>
  );
}
