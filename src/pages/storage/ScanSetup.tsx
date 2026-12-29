import * as React from "react";
import { FolderPlus, X } from "lucide-react";
import { storageApi } from "@/services/storage";
import { pickFolder } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useT } from "@/locales";
import { Badge, Button } from "@/components/ui";
import { formatBytes } from "@/utils/format";
import type { Drive } from "@/types/storage";
import { kindLabel } from "./shared";

/** Scan scope: whole drives and/or chosen folders. Removable / network drives are opt-in. */
export function LocationPicker({ roots, onChange }: { roots: string[]; onChange: (r: string[]) => void }) {
  const t = useT();
  const drives = useAsync(() => storageApi.drives(), []);
  const list = (drives.data ?? []).filter((d) => d.ready && d.driveType !== "cdrom");
  const isDrive = (r: string) => /^[A-Za-z]:\\$/.test(r);
  const toggleDrive = (d: Drive) => {
    const root = `${d.letter}\\`;
    onChange(roots.includes(root) ? roots.filter((r) => r !== root) : [...roots, root]);
  };
  const add = async () => {
    const f = await pickFolder();
    if (f && !roots.includes(f)) onChange([...roots, f]);
  };
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap gap-1.5">
        {list.map((d) => {
          const on = roots.includes(`${d.letter}\\`);
          return (
            <button
              key={d.letter}
              type="button"
              onClick={() => toggleDrive(d)}
              className={`flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs ${on ? "border-primary bg-primary/10 text-fg" : "border-border text-muted hover:bg-surface-2"}`}
            >
              <b>{d.letter}</b>
              <span>{kindLabel(t, d.kind)}</span>
              <span className="tabular">{formatBytes(d.used)}</span>
              {d.requiresConsent && <Badge tone="yellow">{t("sto.needsConsent")}</Badge>}
            </button>
          );
        })}
        <Button size="sm" variant="outline" onClick={add}>
          <FolderPlus className="h-3.5 w-3.5" /> {t("sto.addFolder")}
        </Button>
      </div>
      {roots.filter((r) => !isDrive(r)).length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {roots
            .filter((r) => !isDrive(r))
            .map((r) => (
              <span key={r} className="flex items-center gap-1 rounded-md border border-border bg-surface-2 px-2 py-0.5 text-xs">
                <span className="selectable max-w-[420px] truncate">{r}</span>
                <button type="button" aria-label={t("common.remove")} onClick={() => onChange(roots.filter((x) => x !== r))}>
                  <X className="h-3 w-3" />
                </button>
              </span>
            ))}
        </div>
      )}
    </div>
  );
}

export function useDefaultRoots(): [string[], React.Dispatch<React.SetStateAction<string[]>>] {
  const [roots, setRoots] = React.useState<string[]>([]);
  React.useEffect(() => {
    let alive = true;
    Promise.all([storageApi.getSettings(), storageApi.drives()])
      .then(([s, d]) => {
        if (!alive) return;
        const loc = s.defaultScanLocation.trim();
        if (loc) setRoots([loc]);
        else {
          const sys = d.find((x) => x.isSystem);
          if (sys) setRoots([`${sys.letter}\\`]);
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);
  return [roots, setRoots];
}
