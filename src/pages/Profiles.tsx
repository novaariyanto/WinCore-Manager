import * as React from "react";
import { Check, Plus, RotateCcw, Trash2, Pencil, Undo2, Shield, Gamepad2, Code2, BatteryMedium, Scale, Zap, SlidersHorizontal } from "lucide-react";
import { api } from "@/services/api";
import { pickOpenPath } from "@/services/files";
import { useAsync } from "@/hooks/useAsync";
import { useRunner, errorText } from "@/hooks/useActions";
import { useAppStore } from "@/stores/app";
import { useT } from "@/locales";
import { Badge, Button, Card, CardBody, CardHeader, Checkbox, ErrorBox, Field, Input, Loading, Notice, PageHeader, Select } from "@/components/ui";
import { DataTable, type Column } from "@/components/ui/data-table";
import { Modal, confirm } from "@/components/ui/dialog";
import { formatTime } from "@/utils/format";
import type { Profile, ProfileConfig, WhitelistEntry } from "@/types";

const ICONS: Record<string, React.ComponentType<{ className?: string }>> = { balanced: Scale, performance: Zap, gaming: Gamepad2, developer: Code2, battery_saver: BatteryMedium };
const list = (s: string) => s.split(",").map((x) => x.trim()).filter(Boolean);

const emptyConfig: ProfileConfig = {
  description: "",
  lowerBackgroundPriority: false,
  boostApps: [],
  protectApps: [],
  suggestClosing: true,
  powerScheme: null,
  pollingIntervalMs: null,
  gameExecutables: [],
  whitelist: [],
  cpuThresholdPercent: null,
  ramThresholdMb: null,
};

function ProfileEditor({ profile, onClose, onSaved }: { profile: Profile | null; onClose: () => void; onSaved: () => void }) {
  const t = useT();
  const run = useRunner();
  const [name, setName] = React.useState(profile?.name ?? "");
  const [c, setC] = React.useState<ProfileConfig>(profile?.config ?? emptyConfig);
  const [lists, setLists] = React.useState({
    boost: c.boostApps.join(", "),
    protect: c.protectApps.join(", "),
    games: c.gameExecutables.join(", "),
    wl: c.whitelist.join(", "),
  });
  const set = <K extends keyof ProfileConfig>(k: K, v: ProfileConfig[K]) => setC((o) => ({ ...o, [k]: v }));
  const num = (s: string) => (s.trim() === "" ? null : Number(s));
  const save = async () => {
    const cfg: ProfileConfig = { ...c, boostApps: list(lists.boost), protectApps: list(lists.protect), gameExecutables: list(lists.games), whitelist: list(lists.wl) };
    const r = await run(() => api.saveProfile(profile?.key ?? null, name, cfg), t("common.saved"));
    if (r) {
      onSaved();
      onClose();
    }
  };
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={profile ? `${t("common.edit")}: ${profile.name}` : t("prof.new")}
      wide
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button disabled={!name.trim()} onClick={() => void save()}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <div className="grid gap-3 md:grid-cols-2">
        <Field label={t("common.name")}>
          <Input value={name} onChange={(e) => setName(e.target.value)} maxLength={60} disabled={profile?.builtin} />
        </Field>
        <Field label={t("common.description")}>
          <Input value={c.description} onChange={(e) => set("description", e.target.value)} maxLength={200} />
        </Field>
        <Field label={t("prof.powerScheme")}>
          <Select
            value={c.powerScheme ?? ""}
            onChange={(v) => set("powerScheme", v || null)}
            options={[
              { value: "", label: t("prof.powerKeep") },
              { value: "balanced", label: "Balanced" },
              { value: "high_performance", label: "High performance" },
              { value: "power_saver", label: "Power saver" },
            ]}
          />
        </Field>
        <Field label={t("prof.polling")}>
          <Input type="number" min={500} max={60000} value={c.pollingIntervalMs ?? ""} onChange={(e) => set("pollingIntervalMs", num(e.target.value))} />
        </Field>
        <Field label={t("prof.cpuThreshold")}>
          <Input type="number" min={5} max={100} value={c.cpuThresholdPercent ?? ""} onChange={(e) => set("cpuThresholdPercent", num(e.target.value))} />
        </Field>
        <Field label={t("prof.ramThreshold")}>
          <Input type="number" min={50} value={c.ramThresholdMb ?? ""} onChange={(e) => set("ramThresholdMb", num(e.target.value))} />
        </Field>
        <Field label={t("prof.boostApps")}>
          <Input value={lists.boost} onChange={(e) => setLists({ ...lists, boost: e.target.value })} placeholder="code.exe, chrome.exe" />
        </Field>
        <Field label={t("prof.protectApps")}>
          <Input value={lists.protect} onChange={(e) => setLists({ ...lists, protect: e.target.value })} />
        </Field>
        <Field label={t("prof.gameExes")}>
          <Input value={lists.games} onChange={(e) => setLists({ ...lists, games: e.target.value })} />
        </Field>
        <Field label={t("prof.whitelist")}>
          <Input value={lists.wl} onChange={(e) => setLists({ ...lists, wl: e.target.value })} />
        </Field>
        <Checkbox checked={c.lowerBackgroundPriority} onChange={(v) => set("lowerBackgroundPriority", v)} label={t("prof.lowerBg")} />
        <Checkbox checked={c.suggestClosing} onChange={(v) => set("suggestClosing", v)} label={t("prof.suggestClosing")} />
      </div>
    </Modal>
  );
}

function Whitelist() {
  const t = useT();
  const run = useRunner();
  const lang = useAppStore((s) => s.settings?.language ?? "en");
  const wl = useAsync(() => api.listWhitelist(), []);
  const [name, setName] = React.useState("");
  const [path, setPath] = React.useState("");
  const [note, setNote] = React.useState("");
  const [hash, setHash] = React.useState(false);

  const add = async () => {
    const r = await run(() => api.addWhitelist({ exeName: name.trim() || null, exePath: path.trim() || null, note: note.trim() || null }, hash && !!path.trim()), t("wl.added"));
    if (r) {
      setName("");
      setPath("");
      setNote("");
      setHash(false);
      void wl.reload();
    }
  };

  const cols: Column<WhitelistEntry>[] = [
    { key: "name", header: t("wl.exeName"), width: 170, sortValue: (w) => w.exeName, render: (w) => w.exeName ?? "" },
    { key: "path", header: t("wl.exePath"), width: "minmax(200px, 2fr)", sortValue: (w) => w.exePath, render: (w) => <span className="text-muted">{w.exePath ?? ""}</span> },
    { key: "hash", header: "SHA-256", width: 110, render: (w) => (w.fileHash ? <Badge tone="green">{w.fileHash.slice(0, 10)}…</Badge> : "") },
    { key: "note", header: t("wl.note"), width: 180, render: (w) => <span className="text-muted">{w.note ?? ""}</span> },
    { key: "at", header: t("common.time"), width: 160, sortValue: (w) => w.createdAt, render: (w) => formatTime(w.createdAt, lang) },
    {
      key: "del",
      header: "",
      width: 50,
      render: (w) => (
        <Button
          size="icon"
          variant="ghost"
          aria-label={t("common.delete")}
          onClick={async () => {
            if (await confirm({ title: `${t("common.delete")}: ${w.exeName ?? w.exePath}?` })) {
              await run(() => api.removeWhitelist(w.id));
              void wl.reload();
            }
          }}
        >
          <Trash2 className="h-3.5 w-3.5 text-danger" />
        </Button>
      ),
    },
  ];

  return (
    <Card>
      <CardHeader title={t("wl.title")} subtitle={t("wl.subtitle")} icon={<Shield className="h-4 w-4" />} />
      <CardBody className="flex flex-col gap-3">
        <div className="grid items-end gap-2 md:grid-cols-[1fr_2fr_1fr_auto_auto]">
          <Field label={t("wl.exeName")}>
            <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="app.exe" />
          </Field>
          <Field label={t("wl.exePath")}>
            <div className="flex gap-1">
              <Input value={path} onChange={(e) => setPath(e.target.value)} placeholder="C:\\Program Files\\App\\app.exe" />
              <Button
                variant="secondary"
                onClick={async () => {
                  const p = await pickOpenPath(["exe"], "Executable");
                  if (p) {
                    setPath(p);
                    if (!name) setName(p.split("\\").pop() ?? "");
                  }
                }}
              >
                …
              </Button>
            </div>
          </Field>
          <Field label={t("wl.note")}>
            <Input value={note} onChange={(e) => setNote(e.target.value)} />
          </Field>
          <Checkbox checked={hash} onChange={setHash} disabled={!path.trim()} label={t("wl.hash")} className="pb-1.5" />
          <Button disabled={!name.trim() && !path.trim()} onClick={() => void add()}>
            <Plus className="h-4 w-4" />
            {t("common.add")}
          </Button>
        </div>
        {wl.error && <ErrorBox message={errorText(t, wl.error)} />}
        <div className="flex h-[260px] flex-col">
          <DataTable rows={wl.data ?? []} columns={cols} rowKey={(w) => String(w.id)} emptyTitle={t("common.noData")} />
        </div>
      </CardBody>
    </Card>
  );
}

export default function Profiles() {
  const t = useT();
  const run = useRunner();
  const setActive = useAppStore((s) => s.setActiveProfile);
  const profiles = useAsync(() => api.listProfiles(), []);
  const session = useAsync(() => api.getActiveProfile(), [], 5000);
  const [editing, setEditing] = React.useState<Profile | null | "new">(null);
  const [busy, setBusy] = React.useState<string | null>(null);
  const activeKey = session.data?.key ?? useAppStore.getState().settings?.defaultProfile;

  const apply = async (p: Profile) => {
    setBusy(p.key);
    const s = await run(() => api.applyProfile(p.key), (r) => t("prof.applied", { name: r.name, n: r.adjustedCount }));
    if (s) setActive(s.key);
    setBusy(null);
    void session.reload();
  };

  if (profiles.loading) return <Loading label={t("common.loading")} />;
  if (profiles.error) return <ErrorBox message={errorText(t, profiles.error)} onRetry={profiles.reload} retryLabel={t("common.retry")} />;

  return (
    <div className="flex flex-col gap-[var(--pad)]">
      <PageHeader
        title={t("prof.title")}
        subtitle={t("prof.subtitle")}
        actions={
          <>
            <Button
              variant="secondary"
              disabled={!session.data?.previousKey && !session.data}
              onClick={async () => {
                await run(() => api.restoreProfile(), t("prof.restored"));
                void session.reload();
              }}
            >
              <Undo2 className="h-4 w-4" />
              {t("prof.restorePrev")}
            </Button>
            <Button onClick={() => setEditing("new")}>
              <Plus className="h-4 w-4" />
              {t("prof.new")}
            </Button>
          </>
        }
      />
      <Notice>{t("prof.gamingNote")}</Notice>
      <div className="grid gap-[var(--pad)] md:grid-cols-2 xl:grid-cols-3">
        {(profiles.data ?? []).map((p) => {
          const Icon = ICONS[p.key] ?? SlidersHorizontal;
          const active = activeKey === p.key;
          return (
            <Card key={p.key} className={active ? "ring-2 ring-primary" : undefined}>
              <CardHeader
                title={
                  <span className="flex items-center gap-2">
                    {p.name}
                    {active && <Badge tone="green">{t("prof.active")}</Badge>}
                    <Badge>{p.builtin ? t("prof.builtin") : t("prof.custom")}</Badge>
                  </span>
                }
                icon={<Icon className="h-4 w-4" />}
                subtitle={p.config.description}
              />
              <CardBody className="flex flex-col gap-2 text-xs text-muted">
                <div>
                  {t("prof.powerScheme")}: <b className="text-fg">{p.config.powerScheme ?? t("prof.powerKeep")}</b>
                </div>
                <div>
                  {t("prof.lowerBg")}: <b className="text-fg">{p.config.lowerBackgroundPriority ? t("common.yes") : t("common.no")}</b>
                </div>
                {p.config.pollingIntervalMs && (
                  <div>
                    {t("prof.polling")}: <b className="text-fg">{p.config.pollingIntervalMs}</b>
                  </div>
                )}
                {p.config.protectApps.length > 0 && <div className="truncate">{t("prof.protectApps")}: {p.config.protectApps.join(", ")}</div>}
                {p.config.boostApps.length > 0 && <div className="truncate">{t("prof.boostApps")}: {p.config.boostApps.join(", ")}</div>}
                <div className="mt-1 flex flex-wrap gap-1.5">
                  <Button size="sm" disabled={active} loading={busy === p.key} onClick={() => void apply(p)}>
                    <Check className="h-3.5 w-3.5" />
                    {t("prof.apply")}
                  </Button>
                  <Button size="sm" variant="secondary" onClick={() => setEditing(p)}>
                    <Pencil className="h-3.5 w-3.5" />
                    {t("common.edit")}
                  </Button>
                  {p.builtin ? (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={async () => {
                        await run(() => api.resetProfile(p.key), t("common.saved"));
                        void profiles.reload();
                      }}
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                      {t("prof.reset")}
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={async () => {
                        if (await confirm({ title: t("prof.deleteConfirm", { name: p.name }), danger: true, confirmLabel: t("common.delete") })) {
                          await run(() => api.deleteProfile(p.key));
                          void profiles.reload();
                        }
                      }}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-danger" />
                      {t("common.delete")}
                    </Button>
                  )}
                </div>
              </CardBody>
            </Card>
          );
        })}
      </div>
      {session.data && (
        <div className="text-xs text-muted">
          {t("dash.activeProfile")}: <b>{session.data.name}</b> · {formatTime(session.data.appliedAt)} · {session.data.adjustedCount} adjustments
        </div>
      )}
      <Whitelist />
      {editing && <ProfileEditor profile={editing === "new" ? null : editing} onClose={() => setEditing(null)} onSaved={() => void profiles.reload()} />}
    </div>
  );
}
