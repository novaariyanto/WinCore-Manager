import { toast } from "sonner";
import { toApiError } from "@/services/api";
import { useT, tryKey, type TFn } from "@/locales";

export function errorText(t: TFn, e: unknown): string {
  const err = toApiError(e);
  const title = tryKey(t, `err.${err.code}`, "");
  return title && !err.message.toLowerCase().startsWith(title.toLowerCase()) ? `${title}: ${err.message}` : err.message || t("common.unknownError");
}

/** Runs an action and reports the real backend error in a toast (never swallowed). */
export function useRunner() {
  const t = useT();
  return async function run<R>(fn: () => Promise<R>, success?: string | ((r: R) => string)): Promise<R | undefined> {
    try {
      const r = await fn();
      if (success) toast.success(typeof success === "function" ? success(r) : success);
      return r;
    } catch (e) {
      toast.error(errorText(t, e));
      return undefined;
    }
  };
}

/**
 * Restore flow shared by Startup, Tasks, Services and Backup: try without force; on a
 * detected conflict show the backend's explanation and only overwrite after confirmation.
 */
export async function restoreWithConflict<R extends { success: boolean; message: string }>(
  t: TFn,
  fn: (force: boolean) => Promise<R>,
  confirmFn: (o: { title: string; body: string; confirmLabel: string }) => Promise<boolean>,
): Promise<R | null> {
  try {
    return await fn(false);
  } catch (e) {
    const err = toApiError(e);
    if (err.code === "conflict" && (await confirmFn({ title: t("bk.conflict"), body: t("bk.conflictBody", { msg: err.message }), confirmLabel: t("bk.overwrite") }))) {
      try {
        return await fn(true);
      } catch (e2) {
        toast.error(errorText(t, e2));
        return null;
      }
    }
    if (err.code !== "conflict") toast.error(errorText(t, err));
    return null;
  }
}
