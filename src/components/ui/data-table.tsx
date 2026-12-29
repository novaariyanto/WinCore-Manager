import * as React from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import * as ContextMenu from "@radix-ui/react-context-menu";
import { ArrowDown, ArrowUp } from "lucide-react";
import { cn } from "@/utils/cn";
import { compareValues } from "@/utils/format";
import { EmptyState } from "./index";
import { useAppStore } from "@/stores/app";

export interface Column<T> {
  key: string;
  header: React.ReactNode;
  width: number | string;
  render: (row: T) => React.ReactNode;
  sortValue?: (row: T) => unknown;
  align?: "left" | "right" | "center";
  title?: string;
}

export interface MenuItem {
  label: string;
  icon?: React.ReactNode;
  onSelect: () => void;
  disabled?: boolean;
  danger?: boolean;
  separatorBefore?: boolean;
}

interface Props<T> {
  rows: T[];
  columns: Column<T>[];
  rowKey: (row: T) => string;
  initialSort?: { key: string; desc: boolean };
  selectedKey?: string | null;
  onSelect?: (row: T) => void;
  onActivate?: (row: T) => void;
  contextMenu?: (row: T) => MenuItem[];
  checked?: Set<string>;
  onCheckedChange?: (s: Set<string>) => void;
  canCheck?: (row: T) => boolean;
  emptyTitle: string;
  className?: string;
  rowClassName?: (row: T) => string | undefined;
}

/** Virtualized, sortable, keyboard-navigable table with a right-click menu. */
export function DataTable<T>({ rows, columns, rowKey, initialSort, selectedKey, onSelect, onActivate, contextMenu, checked, onCheckedChange, canCheck, emptyTitle, className, rowClassName }: Props<T>) {
  const [sort, setSort] = React.useState(initialSort ?? null);
  const parentRef = React.useRef<HTMLDivElement>(null);
  const [menuRow, setMenuRow] = React.useState<T | null>(null);

  const sorted = React.useMemo(() => {
    if (!sort) return rows;
    const col = columns.find((c) => c.key === sort.key);
    if (!col?.sortValue) return rows;
    const sv = col.sortValue;
    const out = [...rows].sort((a, b) => compareValues(sv(a), sv(b)));
    return sort.desc ? out.reverse() : out;
  }, [rows, columns, sort]);

  // Must match --row-h in styles/index.css (36px normal, 28px compact).
  const compact = useAppStore((s) => s.settings?.compactMode ?? false);
  const rowH = compact ? 28 : 36;

  const virt = useVirtualizer({ count: sorted.length, getScrollElement: () => parentRef.current, estimateSize: () => rowH, overscan: 12 });
  React.useEffect(() => virt.measure(), [rowH, virt]);

  const template = [checked ? "34px" : null, ...columns.map((c) => (typeof c.width === "number" ? `${c.width}px` : c.width))].filter(Boolean).join(" ");
  const selectedIndex = sorted.findIndex((r) => rowKey(r) === selectedKey);

  const onKey = (e: React.KeyboardEvent) => {
    if (!sorted.length) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next = Math.max(0, Math.min(sorted.length - 1, (selectedIndex < 0 ? -1 : selectedIndex) + (e.key === "ArrowDown" ? 1 : -1)));
      onSelect?.(sorted[next]);
      virt.scrollToIndex(next);
    } else if (e.key === "Enter" && selectedIndex >= 0) {
      onActivate?.(sorted[selectedIndex]);
    } else if (e.key === " " && checked && onCheckedChange && selectedIndex >= 0) {
      e.preventDefault();
      toggle(sorted[selectedIndex]);
    }
  };

  const toggle = (r: T) => {
    if (!checked || !onCheckedChange) return;
    if (canCheck && !canCheck(r)) return;
    const k = rowKey(r);
    const n = new Set(checked);
    if (n.has(k)) n.delete(k);
    else n.add(k);
    onCheckedChange(n);
  };

  const checkable = checked ? sorted.filter((r) => !canCheck || canCheck(r)) : [];
  const allChecked = checked && checkable.length > 0 && checkable.every((r) => checked.has(rowKey(r)));

  const items = menuRow && contextMenu ? contextMenu(menuRow) : [];

  return (
    <div className={cn("flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-border bg-surface", className)}>
      <div className="overflow-x-auto">
        <div className="min-w-max">
          <div role="row" className="grid items-center border-b border-border bg-surface-2 text-[11px] font-semibold uppercase tracking-wide text-muted" style={{ gridTemplateColumns: template }}>
            {checked && (
              <div className="flex justify-center">
                <input
                  type="checkbox"
                  aria-label="Select all"
                  className="h-3.5 w-3.5 accent-[var(--wc-primary)]"
                  checked={!!allChecked}
                  onChange={(e) => onCheckedChange?.(e.target.checked ? new Set(checkable.map(rowKey)) : new Set())}
                />
              </div>
            )}
            {columns.map((c) => (
              <button
                key={c.key}
                type="button"
                title={c.title}
                disabled={!c.sortValue}
                className={cn("flex h-8 items-center gap-1 truncate px-2 text-left", c.align === "right" && "justify-end", c.sortValue && "hover:text-fg")}
                onClick={() => c.sortValue && setSort((s) => (s?.key === c.key ? { key: c.key, desc: !s.desc } : { key: c.key, desc: true }))}
              >
                <span className="truncate">{c.header}</span>
                {sort?.key === c.key && (sort.desc ? <ArrowDown className="h-3 w-3" /> : <ArrowUp className="h-3 w-3" />)}
              </button>
            ))}
          </div>
        </div>
      </div>
      {sorted.length === 0 ? (
        <EmptyState title={emptyTitle} />
      ) : (
        <ContextMenu.Root onOpenChange={(o) => !o && setMenuRow(null)}>
          <ContextMenu.Trigger asChild disabled={!contextMenu}>
            <div ref={parentRef} tabIndex={0} onKeyDown={onKey} className="min-h-0 flex-1 overflow-auto outline-none" role="grid">
              <div className="relative min-w-max" style={{ height: virt.getTotalSize() }}>
                {virt.getVirtualItems().map((vi) => {
                  const r = sorted[vi.index];
                  const k = rowKey(r);
                  const sel = k === selectedKey;
                  return (
                    <div
                      key={k}
                      role="row"
                      aria-selected={sel}
                      onClick={() => onSelect?.(r)}
                      onDoubleClick={() => onActivate?.(r)}
                      onContextMenu={() => {
                        onSelect?.(r);
                        setMenuRow(r);
                      }}
                      className={cn("absolute left-0 grid w-full items-center border-b border-border/60 text-sm", sel ? "bg-primary/12" : "hover:bg-surface-2", rowClassName?.(r))}
                      style={{ gridTemplateColumns: template, height: vi.size, transform: `translateY(${vi.start}px)` }}
                    >
                      {checked && (
                        <div className="flex justify-center" onClick={(e) => e.stopPropagation()}>
                          <input
                            type="checkbox"
                            aria-label="Select row"
                            className="h-3.5 w-3.5 accent-[var(--wc-primary)]"
                            checked={checked.has(k)}
                            disabled={!!canCheck && !canCheck(r)}
                            onChange={() => toggle(r)}
                          />
                        </div>
                      )}
                      {columns.map((c) => (
                        <div key={c.key} className={cn("min-w-0 truncate px-2", c.align === "right" && "text-right tabular", c.align === "center" && "text-center")}>
                          {c.render(r)}
                        </div>
                      ))}
                    </div>
                  );
                })}
              </div>
            </div>
          </ContextMenu.Trigger>
          {items.length > 0 && (
            <ContextMenu.Portal>
              <ContextMenu.Content className="z-50 min-w-[210px] rounded-lg border border-border bg-surface p-1 text-sm shadow-xl">
                {items.map((it, i) => (
                  <React.Fragment key={i}>
                    {it.separatorBefore && <ContextMenu.Separator className="my-1 h-px bg-border" />}
                    <ContextMenu.Item
                      disabled={it.disabled}
                      onSelect={it.onSelect}
                      className={cn("flex items-center gap-2 rounded-md px-2 py-1.5 outline-none data-[disabled]:opacity-40 data-[highlighted]:bg-surface-2", it.danger && "text-danger")}
                    >
                      <span className="w-4">{it.icon}</span>
                      {it.label}
                    </ContextMenu.Item>
                  </React.Fragment>
                ))}
              </ContextMenu.Content>
            </ContextMenu.Portal>
          )}
        </ContextMenu.Root>
      )}
    </div>
  );
}
