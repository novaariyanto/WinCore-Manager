// Native save/open dialogs. The backend validates every returned path again.
import { open, save } from "@tauri-apps/plugin-dialog";

export async function pickSavePath(defaultName: string, ext: string, label: string): Promise<string | null> {
  const p = await save({ defaultPath: defaultName, filters: [{ name: label, extensions: [ext] }] });
  return p ?? null;
}

export async function pickOpenPath(ext: string[], label: string): Promise<string | null> {
  const p = await open({ multiple: false, directory: false, filters: [{ name: label, extensions: ext }] });
  return typeof p === "string" ? p : null;
}

export const stamp = (): string => {
  const d = new Date();
  const z = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${z(d.getMonth() + 1)}${z(d.getDate())}-${z(d.getHours())}${z(d.getMinutes())}`;
};

export async function pickFolder(): Promise<string | null> {
  const p = await open({ multiple: false, directory: true });
  return typeof p === "string" ? p : null;
}
