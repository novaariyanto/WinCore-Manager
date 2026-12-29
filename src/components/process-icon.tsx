import { useEffect, useState } from "react";
import { AppWindow } from "lucide-react";
import { api } from "@/services/api";

const cache = new Map<string, string | null>();
const inflight = new Map<string, Promise<string | null>>();

function load(path: string): Promise<string | null> {
  if (cache.has(path)) return Promise.resolve(cache.get(path) ?? null);
  let p = inflight.get(path);
  if (!p) {
    p = api
      .getProcessIcon(path)
      .catch(() => null)
      .then((v) => {
        cache.set(path, v);
        inflight.delete(path);
        return v;
      });
    inflight.set(path, p);
  }
  return p;
}

/** Real application icon extracted by the backend (SHGetFileInfo), cached per path. */
export function ProcessIcon({ path, size = 16 }: { path?: string | null; size?: number }) {
  const [src, setSrc] = useState<string | null>(path ? (cache.get(path) ?? null) : null);
  useEffect(() => {
    let alive = true;
    if (path) void load(path).then((v) => alive && setSrc(v));
    else setSrc(null);
    return () => {
      alive = false;
    };
  }, [path]);
  if (!src) return <AppWindow className="shrink-0 text-muted" style={{ width: size, height: size }} />;
  return <img src={src} alt="" width={size} height={size} className="shrink-0" draggable={false} />;
}
