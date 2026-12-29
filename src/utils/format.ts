// Pure formatting helpers (unit-tested in tests/format.test.ts).

export function formatBytes(n: number | null | undefined, digits = 1): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return "N/A";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = Math.abs(n);
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${n < 0 ? "-" : ""}${v.toFixed(i === 0 ? 0 : digits)} ${units[i]}`;
}

export function formatRate(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return "N/A";
  return `${formatBytes(n)}/s`;
}

export function formatPct(n: number | null | undefined, digits = 1): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return "N/A";
  return `${n.toFixed(digits)}%`;
}

export function formatDuration(secs: number | null | undefined): string {
  if (secs === null || secs === undefined || !Number.isFinite(secs) || secs < 0) return "N/A";
  const s = Math.floor(secs);
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s % 60}s`;
  return `${s % 60}s`;
}

export function formatTime(ms: number | null | undefined, locale = "en"): string {
  if (!ms) return "N/A";
  return new Date(ms).toLocaleString(locale === "id" ? "id-ID" : "en-US", { dateStyle: "medium", timeStyle: "medium" });
}

export function formatClock(ms: number, withSeconds = true): string {
  const d = new Date(ms);
  const z = (n: number) => String(n).padStart(2, "0");
  return withSeconds ? `${z(d.getHours())}:${z(d.getMinutes())}:${z(d.getSeconds())}` : `${z(d.getHours())}:${z(d.getMinutes())}`;
}

export function pct(part: number, total: number): number {
  if (!total || !Number.isFinite(part) || !Number.isFinite(total)) return 0;
  return Math.min(100, Math.max(0, (part / total) * 100));
}

/** Parses a CPU list like "0,1,4-6" into an affinity mask string. Returns null if invalid. */
export function cpuListToMask(list: string, cpuCount: number): string | null {
  let mask = 0n;
  const parts = list.split(",").map((s) => s.trim()).filter(Boolean);
  if (parts.length === 0) return null;
  for (const p of parts) {
    const m = /^(\d+)(?:-(\d+))?$/.exec(p);
    if (!m) return null;
    const a = Number(m[1]);
    const b = m[2] !== undefined ? Number(m[2]) : a;
    if (a > b || b >= cpuCount || b >= 64) return null;
    for (let i = a; i <= b; i++) mask |= 1n << BigInt(i);
  }
  return mask === 0n ? null : mask.toString();
}

export function maskToCpuList(mask: number | bigint | null | undefined): number[] {
  if (mask === null || mask === undefined) return [];
  const m = BigInt(mask);
  const out: number[] = [];
  for (let i = 0; i < 64; i++) if ((m >> BigInt(i)) & 1n) out.push(i);
  return out;
}

export function compareValues(a: unknown, b: unknown): number {
  if (a === b) return 0;
  if (a === null || a === undefined) return 1;
  if (b === null || b === undefined) return -1;
  if (typeof a === "number" && typeof b === "number") return a - b;
  if (typeof a === "boolean" && typeof b === "boolean") return Number(a) - Number(b);
  return String(a).localeCompare(String(b), undefined, { sensitivity: "base", numeric: true });
}
