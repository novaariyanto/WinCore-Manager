// Small shadcn-style UI kit built on Radix primitives + Tailwind.
import * as React from "react";
import * as SwitchPrimitive from "@radix-ui/react-switch";
import * as TooltipPrimitive from "@radix-ui/react-tooltip";
import * as TabsPrimitive from "@radix-ui/react-tabs";
import { cva, type VariantProps } from "class-variance-authority";
import { Loader2, Inbox, AlertTriangle, ShieldCheck, ShieldAlert } from "lucide-react";
import { cn } from "@/utils/cn";

export const buttonVariants = cva(
  "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-lg text-sm font-medium transition-colors disabled:pointer-events-none disabled:opacity-50 cursor-default",
  {
    variants: {
      variant: {
        default: "bg-primary text-primary-fg hover:bg-primary/90",
        secondary: "bg-surface-2 text-fg hover:bg-border border border-border",
        outline: "border border-border bg-transparent hover:bg-surface-2",
        ghost: "hover:bg-surface-2",
        danger: "bg-danger text-white hover:bg-danger/90",
        success: "bg-success text-white hover:bg-success/90",
      },
      size: {
        sm: "h-7 px-2.5 text-xs",
        md: "h-8 px-3",
        lg: "h-10 px-5",
        icon: "h-8 w-8",
      },
    },
    defaultVariants: { variant: "default", size: "md" },
  },
);

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement>, VariantProps<typeof buttonVariants> {
  loading?: boolean;
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(({ className, variant, size, loading, children, disabled, ...props }, ref) => (
  <button ref={ref} className={cn(buttonVariants({ variant, size }), className)} disabled={disabled || loading} {...props}>
    {loading && <Loader2 className="h-3.5 w-3.5 animate-wc-spin" />}
    {children}
  </button>
));
Button.displayName = "Button";

export function Card({ className, ...p }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("rounded-xl border border-border bg-surface shadow-sm", className)} {...p} />;
}

export function CardHeader({ title, subtitle, icon, actions, className }: { title: React.ReactNode; subtitle?: React.ReactNode; icon?: React.ReactNode; actions?: React.ReactNode; className?: string }) {
  return (
    <div className={cn("flex items-start justify-between gap-3 border-b border-border px-[var(--pad)] py-2.5", className)}>
      <div className="flex min-w-0 items-center gap-2">
        {icon && <span className="text-accent">{icon}</span>}
        <div className="min-w-0">
          <div className="truncate text-sm font-semibold">{title}</div>
          {subtitle && <div className="truncate text-xs text-muted">{subtitle}</div>}
        </div>
      </div>
      {actions && <div className="flex shrink-0 items-center gap-1.5">{actions}</div>}
    </div>
  );
}

export function CardBody({ className, ...p }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("p-[var(--pad)]", className)} {...p} />;
}

const badgeTones = {
  neutral: "bg-surface-2 text-muted border-border",
  blue: "bg-primary/12 text-primary border-primary/25",
  cyan: "bg-accent/12 text-accent border-accent/25",
  green: "bg-success/12 text-success border-success/25",
  yellow: "bg-warning/14 text-warning border-warning/30",
  red: "bg-danger/12 text-danger border-danger/25",
} as const;
export type Tone = keyof typeof badgeTones;

export function Badge({ tone = "neutral", className, ...p }: React.HTMLAttributes<HTMLSpanElement> & { tone?: Tone }) {
  return <span className={cn("inline-flex items-center gap-1 whitespace-nowrap rounded-md border px-1.5 py-px text-[11px] font-medium", badgeTones[tone], className)} {...p} />;
}

export function Switch({ checked, onCheckedChange, disabled, label, id }: { checked: boolean; onCheckedChange: (v: boolean) => void; disabled?: boolean; label?: string; id?: string }) {
  return (
    <SwitchPrimitive.Root
      id={id}
      aria-label={label}
      checked={checked}
      disabled={disabled}
      onCheckedChange={onCheckedChange}
      className="relative h-5 w-9 shrink-0 rounded-full border border-border bg-surface-2 transition-colors data-[state=checked]:border-primary data-[state=checked]:bg-primary disabled:opacity-50"
    >
      <SwitchPrimitive.Thumb className="block h-4 w-4 translate-x-0.5 rounded-full bg-white shadow transition-transform data-[state=checked]:translate-x-[18px]" />
    </SwitchPrimitive.Root>
  );
}

export function Tip({ content, children, side = "top" }: { content: React.ReactNode; children: React.ReactNode; side?: "top" | "bottom" | "left" | "right" }) {
  if (!content) return <>{children}</>;
  return (
    <TooltipPrimitive.Root delayDuration={350}>
      <TooltipPrimitive.Trigger asChild>{children}</TooltipPrimitive.Trigger>
      <TooltipPrimitive.Portal>
        <TooltipPrimitive.Content side={side} sideOffset={5} className="z-50 max-w-sm rounded-md border border-border bg-surface px-2 py-1 text-xs text-fg shadow-lg">
          {content}
        </TooltipPrimitive.Content>
      </TooltipPrimitive.Portal>
    </TooltipPrimitive.Root>
  );
}

export const TooltipProvider = TooltipPrimitive.Provider;

export const Input = React.forwardRef<HTMLInputElement, React.InputHTMLAttributes<HTMLInputElement>>(({ className, ...p }, ref) => (
  <input ref={ref} className={cn("h-8 w-full rounded-lg border border-border bg-surface px-2.5 text-sm outline-none placeholder:text-muted focus:border-primary", className)} {...p} />
));
Input.displayName = "Input";

export function Select({ value, onChange, options, className, disabled, label }: { value: string; onChange: (v: string) => void; options: { value: string; label: string }[]; className?: string; disabled?: boolean; label?: string }) {
  return (
    <select
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(e) => onChange(e.target.value)}
      className={cn("h-8 rounded-lg border border-border bg-surface px-2 text-sm outline-none focus:border-primary disabled:opacity-50", className)}
    >
      {options.map((o) => (
        <option key={o.value} value={o.value}>
          {o.label}
        </option>
      ))}
    </select>
  );
}

export function Spinner({ className }: { className?: string }) {
  return <Loader2 className={cn("h-4 w-4 animate-wc-spin text-muted", className)} />;
}

export function Loading({ label }: { label: string }) {
  return (
    <div className="flex h-40 items-center justify-center gap-2 text-sm text-muted">
      <Spinner /> {label}
    </div>
  );
}

export function EmptyState({ title, detail, icon }: { title: string; detail?: string; icon?: React.ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 py-10 text-center text-muted">
      {icon ?? <Inbox className="h-8 w-8 opacity-60" />}
      <div className="text-sm font-medium text-fg">{title}</div>
      {detail && <div className="max-w-md text-xs">{detail}</div>}
    </div>
  );
}

export function ErrorBox({ message, onRetry, retryLabel }: { message: string; onRetry?: () => void; retryLabel?: string }) {
  return (
    <div className="flex items-start gap-2 rounded-lg border border-danger/30 bg-danger/8 p-3 text-sm text-danger">
      <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
      <div className="selectable flex-1 whitespace-pre-wrap">{message}</div>
      {onRetry && (
        <Button size="sm" variant="outline" onClick={onRetry}>
          {retryLabel ?? "Retry"}
        </Button>
      )}
    </div>
  );
}

export function Notice({ tone = "blue", children, icon }: { tone?: "blue" | "yellow" | "red" | "green"; children: React.ReactNode; icon?: React.ReactNode }) {
  const tones = {
    blue: "border-primary/25 bg-primary/8 text-fg",
    yellow: "border-warning/35 bg-warning/10 text-fg",
    red: "border-danger/30 bg-danger/8 text-fg",
    green: "border-success/30 bg-success/8 text-fg",
  };
  const ic = { blue: <ShieldCheck className="h-4 w-4 text-primary" />, yellow: <AlertTriangle className="h-4 w-4 text-warning" />, red: <ShieldAlert className="h-4 w-4 text-danger" />, green: <ShieldCheck className="h-4 w-4 text-success" /> };
  return (
    <div className={cn("flex items-start gap-2 rounded-lg border px-3 py-2 text-xs leading-relaxed", tones[tone])}>
      <span className="mt-px shrink-0">{icon ?? ic[tone]}</span>
      <div className="flex-1">{children}</div>
    </div>
  );
}

export function Tabs({ value, onValueChange, items, className }: { value: string; onValueChange: (v: string) => void; items: { value: string; label: React.ReactNode }[]; className?: string }) {
  return (
    <TabsPrimitive.Root value={value} onValueChange={onValueChange}>
      <TabsPrimitive.List className={cn("inline-flex flex-wrap gap-1 rounded-lg border border-border bg-surface p-0.5", className)}>
        {items.map((i) => (
          <TabsPrimitive.Trigger key={i.value} value={i.value} className="rounded-md px-2.5 py-1 text-xs font-medium text-muted data-[state=active]:bg-primary data-[state=active]:text-white">
            {i.label}
          </TabsPrimitive.Trigger>
        ))}
      </TabsPrimitive.List>
    </TabsPrimitive.Root>
  );
}

export function PageHeader({ title, subtitle, actions }: { title: string; subtitle?: string; actions?: React.ReactNode }) {
  return (
    <div className="mb-3 flex flex-wrap items-end justify-between gap-3">
      <div>
        <h1 className="text-xl font-semibold tracking-tight">{title}</h1>
        {subtitle && <p className="text-xs text-muted">{subtitle}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </div>
  );
}

export function KV({ rows, className }: { rows: [React.ReactNode, React.ReactNode][]; className?: string }) {
  return (
    <dl className={cn("grid grid-cols-[minmax(110px,max-content)_1fr] gap-x-4 gap-y-1.5 text-sm", className)}>
      {rows.map(([k, v], i) => (
        <React.Fragment key={i}>
          <dt className="text-muted">{k}</dt>
          <dd className="selectable min-w-0 break-words">{v}</dd>
        </React.Fragment>
      ))}
    </dl>
  );
}

export function Meter({ value, tone }: { value: number; tone?: "auto" | Tone }) {
  const v = Math.max(0, Math.min(100, value || 0));
  const auto = v >= 90 ? "bg-danger" : v >= 70 ? "bg-warning" : "bg-accent";
  const map: Record<string, string> = { blue: "bg-primary", cyan: "bg-accent", green: "bg-success", yellow: "bg-warning", red: "bg-danger", neutral: "bg-muted" };
  return (
    <div className="h-1.5 w-full overflow-hidden rounded-full bg-surface-2">
      <div className={cn("h-full rounded-full transition-[width] duration-500", !tone || tone === "auto" ? auto : map[tone])} style={{ width: `${v}%` }} />
    </div>
  );
}

export function Checkbox({ checked, onChange, label, disabled, className }: { checked: boolean; onChange: (v: boolean) => void; label?: React.ReactNode; disabled?: boolean; className?: string }) {
  return (
    <label className={cn("inline-flex items-center gap-2 text-sm", disabled && "opacity-50", className)}>
      <input type="checkbox" className="h-4 w-4 accent-[var(--wc-primary)]" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      {label}
    </label>
  );
}

export function Field({ label, help, children }: { label: React.ReactNode; help?: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <span className="text-xs font-medium text-muted">{label}</span>
      {children}
      {help && <span className="text-[11px] text-muted">{help}</span>}
    </div>
  );
}
