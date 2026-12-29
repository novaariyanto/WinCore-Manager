import { Area, AreaChart, CartesianGrid, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { formatClock } from "@/utils/format";

export interface Series {
  key: string;
  label: string;
  color: string;
}

export function MetricChart<T extends { ts: number }>({
  data,
  series,
  height = 160,
  max,
  format,
  showSeconds = true,
}: {
  data: T[];
  series: Series[];
  height?: number;
  max?: number;
  format: (v: number) => string;
  showSeconds?: boolean;
}) {
  return (
    <div style={{ height }} className="w-full">
      <ResponsiveContainer width="100%" height="100%">
        <AreaChart data={data} margin={{ top: 6, right: 8, bottom: 0, left: 0 }}>
          <defs>
            {series.map((s) => (
              <linearGradient key={s.key} id={`g-${s.key}`} x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor={s.color} stopOpacity={0.35} />
                <stop offset="100%" stopColor={s.color} stopOpacity={0.02} />
              </linearGradient>
            ))}
          </defs>
          <CartesianGrid strokeDasharray="3 3" stroke="var(--wc-border)" vertical={false} />
          <XAxis dataKey="ts" tickFormatter={(v: number) => formatClock(v, showSeconds)} stroke="var(--wc-muted)" fontSize={10} tickLine={false} axisLine={false} minTickGap={40} />
          <YAxis domain={[0, max ?? "auto"]} tickFormatter={(v: number) => format(v)} stroke="var(--wc-muted)" fontSize={10} tickLine={false} axisLine={false} width={62} />
          <Tooltip
            isAnimationActive={false}
            contentStyle={{ background: "var(--wc-surface)", border: "1px solid var(--wc-border)", borderRadius: 8, fontSize: 12, color: "var(--wc-fg)" }}
            labelFormatter={(v) => new Date(Number(v)).toLocaleTimeString()}
            formatter={(v, name) => [format(Number(v)), series.find((s) => s.key === name)?.label ?? String(name)]}
          />
          {series.map((s) => (
            <Area key={s.key} type="monotone" dataKey={s.key} stroke={s.color} strokeWidth={1.6} fill={`url(#g-${s.key})`} isAnimationActive={false} dot={false} />
          ))}
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}

export const chartColors = {
  cpu: "#22d3ee",
  ram: "#3b82f6",
  read: "#22c55e",
  write: "#f59e0b",
  rx: "#06b6d4",
  tx: "#8b5cf6",
  gpu: "#10b981",
  active: "#f97316",
};
