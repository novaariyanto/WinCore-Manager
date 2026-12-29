import * as React from "react";
import {
  LayoutDashboard,
  Cpu,
  Layers,
  Cog,
  Rocket,
  CalendarClock,
  Sparkles,
  Activity,
  SlidersHorizontal,
  Workflow,
  Monitor,
  ScrollText,
  ArchiveRestore,
  Settings,
  Info,
  PanelLeftClose,
  PanelLeftOpen,
  Sun,
  Moon,
  ShieldCheck,
  ShieldAlert,
  Pause,
  Play,
  Rows3,
  HardDrive,
} from "lucide-react";
import { cn } from "@/utils/cn";
import { useAppStore } from "@/stores/app";
import { useT, type MessageKey } from "@/locales";
import type { PageKey } from "@/types";
import { Badge, Button, Tip } from "@/components/ui";
import { api } from "@/services/api";
import { useRunner } from "@/hooks/useActions";

const NAV: { group: MessageKey; items: { key: PageKey; label: MessageKey; icon: React.ComponentType<{ className?: string }> }[] }[] = [
  {
    group: "nav.group.overview",
    items: [
      { key: "dashboard", label: "nav.dashboard", icon: LayoutDashboard },
      { key: "performance", label: "nav.performance", icon: Activity },
      { key: "system", label: "nav.system", icon: Monitor },
    ],
  },
  {
    group: "nav.group.control",
    items: [
      { key: "processes", label: "nav.processes", icon: Cpu },
      { key: "background", label: "nav.background", icon: Layers },
      { key: "services", label: "nav.services", icon: Cog },
      { key: "startup", label: "nav.startup", icon: Rocket },
      { key: "tasks", label: "nav.tasks", icon: CalendarClock },
    ],
  },
  {
    group: "nav.group.optimize",
    items: [
      { key: "optimizer", label: "nav.optimizer", icon: Sparkles },
      { key: "storage", label: "nav.storage", icon: HardDrive },
      { key: "profiles", label: "nav.profiles", icon: SlidersHorizontal },
      { key: "automation", label: "nav.automation", icon: Workflow },
    ],
  },
  {
    group: "nav.group.data",
    items: [
      { key: "logs", label: "nav.logs", icon: ScrollText },
      { key: "backup", label: "nav.backup", icon: ArchiveRestore },
      { key: "settings", label: "nav.settings", icon: Settings },
      { key: "about", label: "nav.about", icon: Info },
    ],
  },
];

export const ALL_PAGES = NAV.flatMap((g) => g.items);

function Logo({ small }: { small?: boolean }) {
  return (
    <div className="flex items-center gap-2">
      <svg viewBox="0 0 64 64" className="h-7 w-7 shrink-0" aria-hidden>
        <path d="M32 4 56 18v28L32 60 8 46V18z" fill="#0f2a4d" stroke="#22d3ee" strokeWidth="3" />
        <path d="M16 34h9l4-9 6 16 4-7h9" fill="none" stroke="#22c55e" strokeWidth="3.5" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
      {!small && (
        <div className="leading-tight">
          <div className="text-sm font-semibold text-white">WinCore</div>
          <div className="text-[10px] uppercase tracking-widest text-cyan-300/80">Manager</div>
        </div>
      )}
    </div>
  );
}

export function AppLayout({ children }: { children: React.ReactNode }) {
  const t = useT();
  const run = useRunner();
  const { page, navigate, sidebarCollapsed, toggleSidebar, isAdmin, settings, saveSettings, activeProfile, automationPaused, setAutomationPaused } = useAppStore();
  const dark = document.documentElement.classList.contains("dark");

  const toggleTheme = () => void run(() => saveSettings({ theme: dark ? "light" : "dark" }));
  const toggleCompact = () => void run(() => saveSettings({ compactMode: !settings?.compactMode }));
  const toggleAutomation = () =>
    void run(async () => {
      await api.setAutomationPaused(!automationPaused);
      setAutomationPaused(!automationPaused);
    });

  return (
    <div className="flex h-full">
      <aside className={cn("flex shrink-0 flex-col bg-sidebar text-slate-300 transition-[width] duration-200", sidebarCollapsed ? "w-[60px]" : "w-[232px]")}>
        <div className="flex h-14 items-center justify-between px-3">
          <Logo small={sidebarCollapsed} />
        </div>
        <nav className="min-h-0 flex-1 overflow-y-auto px-2 pb-2" aria-label="Main">
          {NAV.map((g) => (
            <div key={g.group} className="mb-2">
              {!sidebarCollapsed && <div className="px-2 pb-1 pt-2 text-[10px] font-semibold uppercase tracking-widest text-slate-500">{t(g.group)}</div>}
              {g.items.map((it) => {
                const Icon = it.icon;
                const active = page === it.key;
                const btn = (
                  <button
                    key={it.key}
                    type="button"
                    onClick={() => navigate(it.key)}
                    aria-current={active ? "page" : undefined}
                    className={cn(
                      "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[13px] transition-colors",
                      active ? "bg-blue-600/90 text-white shadow" : "hover:bg-white/5 hover:text-white",
                      sidebarCollapsed && "justify-center px-0",
                    )}
                  >
                    <Icon className="h-4 w-4 shrink-0" />
                    {!sidebarCollapsed && <span className="truncate">{t(it.label)}</span>}
                  </button>
                );
                return sidebarCollapsed ? (
                  <Tip key={it.key} content={t(it.label)} side="right">
                    {btn}
                  </Tip>
                ) : (
                  btn
                );
              })}
            </div>
          ))}
        </nav>
        <div className="border-t border-white/5 p-2">
          <button type="button" onClick={toggleSidebar} className="flex w-full items-center justify-center rounded-lg py-1.5 hover:bg-white/5" aria-label="Toggle sidebar">
            {sidebarCollapsed ? <PanelLeftOpen className="h-4 w-4" /> : <PanelLeftClose className="h-4 w-4" />}
          </button>
        </div>
      </aside>
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-12 shrink-0 items-center justify-between gap-3 border-b border-border bg-surface px-4">
          <div className="flex min-w-0 items-center gap-2 text-sm">
            <Tip content={isAdmin ? t("topbar.admin") : t("topbar.standard")}>
              <Badge tone={isAdmin ? "yellow" : "neutral"}>
                {isAdmin ? <ShieldAlert className="h-3 w-3" /> : <ShieldCheck className="h-3 w-3" />}
                {isAdmin ? t("common.admin") : t("common.standardUser")}
              </Badge>
            </Tip>
            <button type="button" onClick={() => navigate("profiles")}>
              <Badge tone="blue">
                {t("topbar.profile")}: {activeProfile}
              </Badge>
            </button>
            <Tip content={automationPaused ? t("auto.resume") : t("auto.pause")}>
              <button type="button" onClick={toggleAutomation} disabled={!settings?.automationEnabled}>
                <Badge tone={!settings?.automationEnabled ? "neutral" : automationPaused ? "yellow" : "green"}>
                  {automationPaused ? <Pause className="h-3 w-3" /> : <Play className="h-3 w-3" />}
                  {!settings?.automationEnabled ? t("topbar.automationOff") : automationPaused ? t("topbar.automationPaused") : t("topbar.automationOn")}
                </Badge>
              </button>
            </Tip>
          </div>
          <div className="flex items-center gap-1">
            {!isAdmin && (
              <Button variant="ghost" size="sm" onClick={() => void run(() => api.relaunchAsAdmin())}>
                <ShieldAlert className="h-3.5 w-3.5 text-warning" />
                {t("common.restartAsAdmin")}
              </Button>
            )}
            <Tip content={t("topbar.compact")}>
              <Button variant="ghost" size="icon" onClick={toggleCompact} aria-label={t("topbar.compact")}>
                <Rows3 className={cn("h-4 w-4", settings?.compactMode && "text-primary")} />
              </Button>
            </Tip>
            <Tip content={t("topbar.theme")}>
              <Button variant="ghost" size="icon" onClick={toggleTheme} aria-label={t("topbar.theme")}>
                {dark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
              </Button>
            </Tip>
          </div>
        </header>
        <main className="flex min-h-0 flex-1 flex-col overflow-auto p-[var(--pad)]">{children}</main>
      </div>
    </div>
  );
}
