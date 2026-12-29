import * as React from "react";
import * as DialogPrimitive from "@radix-ui/react-dialog";
import { X } from "lucide-react";
import { create } from "zustand";
import { Button, Checkbox, Notice } from "./index";
import { cn } from "@/utils/cn";
import { useT } from "@/locales";

export function Modal({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  wide,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  title: React.ReactNode;
  description?: React.ReactNode;
  children?: React.ReactNode;
  footer?: React.ReactNode;
  wide?: boolean;
}) {
  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-black/45" />
        <DialogPrimitive.Content
          className={cn(
            "fixed left-1/2 top-1/2 z-50 flex max-h-[86vh] w-[calc(100vw-2rem)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-xl border border-border bg-surface shadow-2xl",
            wide ? "max-w-3xl" : "max-w-lg",
          )}
        >
          <div className="flex items-start justify-between gap-3 border-b border-border px-4 py-3">
            <div>
              <DialogPrimitive.Title className="text-base font-semibold">{title}</DialogPrimitive.Title>
              {description ? <DialogPrimitive.Description className="mt-0.5 text-xs text-muted">{description}</DialogPrimitive.Description> : <DialogPrimitive.Description className="sr-only">{String(title)}</DialogPrimitive.Description>}
            </div>
            <DialogPrimitive.Close asChild>
              <Button variant="ghost" size="icon" aria-label="Close">
                <X className="h-4 w-4" />
              </Button>
            </DialogPrimitive.Close>
          </div>
          {children && <div className="min-h-0 flex-1 overflow-auto px-4 py-3 text-sm">{children}</div>}
          {footer && <div className="flex justify-end gap-2 border-t border-border px-4 py-3">{footer}</div>}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

export interface ConfirmOptions {
  title: string;
  body?: React.ReactNode;
  warning?: React.ReactNode;
  confirmLabel?: string;
  danger?: boolean;
  /** When set, the user must tick an "I understand the risk" box before confirming. */
  requireAck?: boolean;
}

interface ConfirmStore {
  current: (ConfirmOptions & { resolve: (v: boolean) => void }) | null;
  open: (o: ConfirmOptions) => Promise<boolean>;
  close: (v: boolean) => void;
}

const useConfirmStore = create<ConfirmStore>((set, get) => ({
  current: null,
  open: (o) =>
    new Promise<boolean>((resolve) => {
      get().current?.resolve(false);
      set({ current: { ...o, resolve } });
    }),
  close: (v) => {
    get().current?.resolve(v);
    set({ current: null });
  },
}));

/** Promise-based confirmation dialog: `if (await confirm({...})) doIt()` */
export const confirm = (o: ConfirmOptions) => useConfirmStore.getState().open(o);

export function ConfirmHost() {
  const t = useT();
  const { current, close } = useConfirmStore();
  const [ack, setAck] = React.useState(false);
  React.useEffect(() => setAck(false), [current]);
  return (
    <Modal
      open={!!current}
      onOpenChange={(o) => !o && close(false)}
      title={current?.title ?? ""}
      footer={
        <>
          <Button variant="secondary" onClick={() => close(false)}>
            {t("common.cancel")}
          </Button>
          <Button variant={current?.danger ? "danger" : "default"} disabled={current?.requireAck && !ack} onClick={() => close(true)} autoFocus>
            {current?.confirmLabel ?? t("common.confirm")}
          </Button>
        </>
      }
    >
      {current && (
        <div className="flex flex-col gap-3">
          {current.body && <div className="whitespace-pre-wrap text-sm">{current.body}</div>}
          {current.warning && <Notice tone={current.danger ? "red" : "yellow"}>{current.warning}</Notice>}
          {current.requireAck && <Checkbox checked={ack} onChange={setAck} label={t("proc.ack")} />}
        </div>
      )}
    </Modal>
  );
}
