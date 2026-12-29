import * as React from "react";
import { Toaster, toast } from "sonner";
import { listen } from "@tauri-apps/api/event";
import { AppLayout } from "@/layouts/AppLayout";
import { ConfirmHost } from "@/components/ui/dialog";
import { ErrorBox, Loading, TooltipProvider } from "@/components/ui";
import { useAppStore } from "@/stores/app";
import { api, isTauri, toApiError } from "@/services/api";
import { useThemeEffect } from "@/hooks/useTheme";
import { useT } from "@/locales";
import type { AppSettings, Notice, PageKey } from "@/types";
import FirstRun from "@/pages/FirstRun";

const pages: Record<PageKey, React.LazyExoticComponent<React.ComponentType>> = {
  dashboard: React.lazy(() => import("@/pages/Dashboard")),
  processes: React.lazy(() => import("@/pages/Processes")),
  background: React.lazy(() => import("@/pages/BackgroundApps")),
  services: React.lazy(() => import("@/pages/Services")),
  startup: React.lazy(() => import("@/pages/Startup")),
  tasks: React.lazy(() => import("@/pages/Tasks")),
  optimizer: React.lazy(() => import("@/pages/Optimizer")),
  storage: React.lazy(() => import("@/pages/storage")),
  performance: React.lazy(() => import("@/pages/Performance")),
  profiles: React.lazy(() => import("@/pages/Profiles")),
  automation: React.lazy(() => import("@/pages/Automation")),
  system: React.lazy(() => import("@/pages/SystemInfo")),
  logs: React.lazy(() => import("@/pages/Logs")),
  backup: React.lazy(() => import("@/pages/Backup")),
  settings: React.lazy(() => import("@/pages/Settings")),
  about: React.lazy(() => import("@/pages/About")),
};

class PageBoundary extends React.Component<{ children: React.ReactNode; resetKey: string }, { error: Error | null }> {
  state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  componentDidUpdate(prev: { resetKey: string }) {
    if (prev.resetKey !== this.props.resetKey && this.state.error) this.setState({ error: null });
  }
  render() {
    if (this.state.error) return <ErrorBox message={`${this.state.error.name}: ${this.state.error.message}`} onRetry={() => this.setState({ error: null })} />;
    return this.props.children;
  }
}

export default function App() {
  useThemeEffect();
  const t = useT();
  const { settings, setSettings, page, navigate, setAdmin, setActiveProfile, setAutomationPaused } = useAppStore();
  const [bootError, setBootError] = React.useState<string | null>(null);

  React.useEffect(() => {
    if (!isTauri()) {
      setBootError("This interface must run inside the WinCore Manager desktop application.");
      return;
    }
    (async () => {
      try {
        const [s, info, active] = await Promise.all([api.getSettings(), api.getAppInfo(), api.getActiveProfile()]);
        setSettings(s);
        setAdmin(info.isAdmin);
        setActiveProfile(active?.key ?? s.defaultProfile);
        api.setUiState(true, "dashboard").catch(() => undefined);
      } catch (e) {
        setBootError(toApiError(e).message);
      }
    })();
  }, [setSettings, setAdmin, setActiveProfile]);

  // Backend events: tray navigation, notices, profile/automation state, settings changes.
  React.useEffect(() => {
    if (!isTauri()) return;
    const unsubs: Promise<() => void>[] = [
      listen<{ page: PageKey; action?: string }>("wincore://navigate", (e) => navigate(e.payload.page, e.payload.action)),
      listen<Notice>("wincore://notice", (e) => {
        const n = e.payload;
        const fn = n.level === "error" ? toast.error : n.level === "warning" ? toast.warning : n.level === "success" ? toast.success : toast.info;
        fn(n.title, { description: n.body });
      }),
      listen<{ active: string }>("wincore://profile", (e) => setActiveProfile(e.payload.active)),
      listen<{ paused: boolean }>("wincore://automation-state", (e) => setAutomationPaused(e.payload.paused)),
      listen<AppSettings>("wincore://settings", (e) => setSettings(e.payload)),
    ];
    const onVis = () => api.setUiState(document.visibilityState === "visible", useAppStore.getState().page).catch(() => undefined);
    document.addEventListener("visibilitychange", onVis);
    return () => {
      unsubs.forEach((p) => void p.then((u) => u()));
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [navigate, setActiveProfile, setAutomationPaused, setSettings]);

  if (bootError) {
    return (
      <div className="flex h-full items-center justify-center p-8">
        <div className="max-w-lg">
          <ErrorBox message={bootError} onRetry={() => location.reload()} retryLabel={t("common.retry")} />
        </div>
      </div>
    );
  }
  if (!settings) return <Loading label={t("common.loading")} />;

  const Page = pages[page];
  return (
    <TooltipProvider>
      {!settings.firstRunCompleted ? (
        <FirstRun />
      ) : (
        <AppLayout>
          <PageBoundary resetKey={page}>
            <React.Suspense fallback={<Loading label={t("common.loading")} />}>
              <Page />
            </React.Suspense>
          </PageBoundary>
        </AppLayout>
      )}
      <ConfirmHost />
      <Toaster position="bottom-right" richColors closeButton theme={document.documentElement.classList.contains("dark") ? "dark" : "light"} />
    </TooltipProvider>
  );
}
