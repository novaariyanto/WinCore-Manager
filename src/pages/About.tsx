import { Info, Lock, ShieldCheck } from "lucide-react";
import { api } from "@/services/api";
import { useAsync } from "@/hooks/useAsync";
import { errorText } from "@/hooks/useActions";
import { useT } from "@/locales";
import { Card, CardBody, CardHeader, ErrorBox, KV, Loading, PageHeader } from "@/components/ui";
import { formatBytes, formatDuration } from "@/utils/format";

export default function About() {
  const t = useT();
  const info = useAsync(() => api.getAppInfo(), [], 5000);
  if (info.loading && !info.data) return <Loading label={t("common.loading")} />;
  if (info.error && !info.data) return <ErrorBox message={errorText(t, info.error)} onRetry={info.reload} retryLabel={t("common.retry")} />;
  const a = info.data!;
  return (
    <div className="flex flex-col gap-[var(--pad)]">
      <PageHeader title={`${a.name}`} subtitle={t("app.tagline")} />
      <div className="grid gap-[var(--pad)] lg:grid-cols-2">
        <Card>
          <CardHeader title={t("about.title")} icon={<Info className="h-4 w-4" />} />
          <CardBody>
            <KV
              rows={[
                [t("about.version"), a.version],
                [t("about.publisher"), a.publisher],
                [t("about.license"), "MIT"],
                [t("about.schema"), `v${a.schemaVersion}`],
                [t("set.kb"), `v${a.kbVersion}`],
                [t("about.webview"), a.webviewVersion ?? t("common.na")],
                [t("common.admin"), a.isAdmin ? t("common.yes") : t("common.no")],
                [t("dash.uptime"), formatDuration(a.uptimeSecs)],
                [t("about.memory"), formatBytes(a.processMemory)],
                [t("set.dataDir"), a.dataDir],
                ["Executable", a.exePath],
              ]}
            />
          </CardBody>
        </Card>
        <div className="flex flex-col gap-[var(--pad)]">
          <Card>
            <CardHeader title={t("about.safety")} icon={<ShieldCheck className="h-4 w-4" />} />
            <CardBody className="flex flex-col gap-2 text-sm">
              <p>• {t("about.safety1")}</p>
              <p>• {t("about.safety2")}</p>
              <p>• {t("about.safety3")}</p>
            </CardBody>
          </Card>
          <Card>
            <CardHeader title={t("about.privacy")} icon={<Lock className="h-4 w-4" />} />
            <CardBody className="text-sm">{t("about.privacyBody")}</CardBody>
          </Card>
        </div>
      </div>
      <div className="text-xs text-muted">© {new Date().getFullYear()} {a.publisher}</div>
    </div>
  );
}
