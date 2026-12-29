import { create } from "zustand";
import type { AppSettings, PageKey } from "@/types";
import { api } from "@/services/api";

interface PendingAction {
  page: PageKey;
  action: string;
  at: number;
}

interface AppStore {
  settings: AppSettings | null;
  page: PageKey;
  isAdmin: boolean;
  sidebarCollapsed: boolean;
  activeProfile: string;
  automationPaused: boolean;
  pendingAction: PendingAction | null;
  /** Process selected elsewhere (e.g. "Create automation rule") handed to another page. */
  handoff: { exeName?: string; exePath?: string | null } | null;
  setSettings: (s: AppSettings) => void;
  saveSettings: (patch: Partial<AppSettings>) => Promise<AppSettings>;
  navigate: (p: PageKey, action?: string) => void;
  consumeAction: (page: PageKey) => string | null;
  setAdmin: (v: boolean) => void;
  toggleSidebar: () => void;
  setActiveProfile: (k: string) => void;
  setAutomationPaused: (v: boolean) => void;
  setHandoff: (h: AppStore["handoff"]) => void;
}

export const useAppStore = create<AppStore>((set, get) => ({
  settings: null,
  page: "dashboard",
  isAdmin: false,
  sidebarCollapsed: false,
  activeProfile: "balanced",
  automationPaused: false,
  pendingAction: null,
  handoff: null,
  setSettings: (settings) => set({ settings }),
  saveSettings: async (patch) => {
    const cur = get().settings;
    if (!cur) throw new Error("settings not loaded");
    const saved = await api.saveSettings({ ...cur, ...patch });
    set({ settings: saved });
    return saved;
  },
  navigate: (page, action) => {
    set({ page, pendingAction: action ? { page, action, at: Date.now() } : null });
    api.setUiState(true, page).catch(() => undefined);
  },
  consumeAction: (page) => {
    const p = get().pendingAction;
    if (p && p.page === page && Date.now() - p.at < 10_000) {
      set({ pendingAction: null });
      return p.action;
    }
    return null;
  },
  setAdmin: (isAdmin) => set({ isAdmin }),
  toggleSidebar: () => set((s) => ({ sidebarCollapsed: !s.sidebarCollapsed })),
  setActiveProfile: (activeProfile) => set({ activeProfile }),
  setAutomationPaused: (automationPaused) => set({ automationPaused }),
  setHandoff: (handoff) => set({ handoff }),
}));
