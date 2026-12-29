import en, { type MessageKey } from "./en";
import id from "./id";
import { useAppStore } from "@/stores/app";

export type { MessageKey };
export const dictionaries = { en, id } as const;
export type Lang = keyof typeof dictionaries;

export function translate(lang: string, key: MessageKey, vars?: Record<string, string | number>): string {
  const dict = dictionaries[(lang in dictionaries ? lang : "en") as Lang];
  let s = dict[key] ?? en[key] ?? key;
  if (vars) {
    for (const [k, v] of Object.entries(vars)) s = s.split(`{${k}}`).join(String(v));
  }
  return s;
}

export type TFn = (key: MessageKey, vars?: Record<string, string | number>) => string;

export function useT(): TFn {
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  return (key, vars) => translate(lang, key, vars);
}

/** Translates a dynamic key if it exists, otherwise returns the fallback text. */
export function tryKey(t: TFn, key: string, fallback: string): string {
  return key in en ? t(key as MessageKey) : fallback;
}
