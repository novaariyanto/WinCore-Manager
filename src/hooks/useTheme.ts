import { useEffect } from "react";
import { useAppStore } from "@/stores/app";

/** Applies theme (dark/light/system) and compact mode to <html>. */
export function useThemeEffect(): void {
  const theme = useAppStore((s) => s.settings?.theme ?? "system");
  const compact = useAppStore((s) => s.settings?.compactMode ?? false);
  const lang = useAppStore((s) => s.settings?.language ?? "en");

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme === "dark" || (theme === "system" && mq.matches);
      document.documentElement.classList.toggle("dark", dark);
      document.documentElement.style.colorScheme = dark ? "dark" : "light";
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [theme]);

  useEffect(() => {
    document.documentElement.classList.toggle("compact", compact);
  }, [compact]);

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);
}
