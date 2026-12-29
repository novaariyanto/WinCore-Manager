import * as React from "react";
import { HardDrive } from "lucide-react";
import { useT, type MessageKey } from "@/locales";
import { useAppStore } from "@/stores/app";
import { Loading, PageHeader, Tabs } from "@/components/ui";

const tabs = {
  overview: React.lazy(() => import("./Overview")),
  analyzer: React.lazy(() => import("./Analyzer")),
  cleaner: React.lazy(() => import("./Cleaner")),
  large: React.lazy(() => import("./LargeFiles")),
  duplicates: React.lazy(() => import("./Duplicates")),
  empty: React.lazy(() => import("./EmptyFolders")),
  old: React.lazy(() => import("./OldFiles")),
  health: React.lazy(() => import("./Health")),
  optimizer: React.lazy(() => import("./DriveOptimizer")),
  quarantine: React.lazy(() => import("./Quarantine")),
  history: React.lazy(() => import("./History")),
  settings: React.lazy(() => import("./StorageSettings")),
} as const;
export type StorageTab = keyof typeof tabs;

const labels: Record<StorageTab, MessageKey> = {
  overview: "sto.tab.overview",
  analyzer: "sto.tab.analyzer",
  cleaner: "sto.tab.cleaner",
  large: "sto.tab.large",
  duplicates: "sto.tab.duplicates",
  empty: "sto.tab.empty",
  old: "sto.tab.old",
  health: "sto.tab.health",
  optimizer: "sto.tab.optimizer",
  quarantine: "sto.tab.quarantine",
  history: "sto.tab.history",
  settings: "sto.tab.settings",
};

export const StorageNav = React.createContext<{ go: (tab: StorageTab, arg?: string) => void; arg: string | null }>({ go: () => undefined, arg: null });

export default function Storage() {
  const t = useT();
  const consumeAction = useAppStore((s) => s.consumeAction);
  const [tab, setTab] = React.useState<StorageTab>("overview");
  const [arg, setArg] = React.useState<string | null>(null);

  React.useEffect(() => {
    // Tray / notifications can open a specific tab.
    const a = consumeAction("storage");
    if (a && a in tabs) setTab(a as StorageTab);
  }, [consumeAction]);

  const go = React.useCallback((next: StorageTab, a?: string) => {
    setArg(a ?? null);
    setTab(next);
  }, []);
  const Tab = tabs[tab];
  return (
    <StorageNav.Provider value={{ go, arg }}>
      <div className="flex min-h-0 flex-1 flex-col gap-3">
        <PageHeader title={t("sto.title")} subtitle={t("sto.tagline")} actions={<HardDrive className="h-5 w-5 text-accent" />} />
        <Tabs value={tab} onValueChange={(v) => go(v as StorageTab)} items={(Object.keys(tabs) as StorageTab[]).map((k) => ({ value: k, label: t(labels[k]) }))} />
        <React.Suspense fallback={<Loading label={t("common.loading")} />}>
          <Tab />
        </React.Suspense>
      </div>
    </StorageNav.Provider>
  );
}
