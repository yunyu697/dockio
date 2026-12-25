import { useCallback, useEffect, useState } from "react";
import {
  Trash2,
  ImageIcon,
  FolderX,
  RefreshCw,
  Sparkles,
  ShieldCheck,
  Check,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import { ConfirmButton } from "@/components/ConfirmButton";
import { useWindowVisible } from "@/hooks/useWindowVisible";
import {
  queryRecycleBin,
  emptyRecycleBin,
  queryThumbnailCache,
  cleanupThumbnailCache,
  queryTempFiles,
  scanTempFiles,
  cleanupTempFiles,
  formatBytes,
  type RecycleBinInfo,
  type ThumbnailCacheInfo,
  type TempFilesInfo,
} from "@/bridge/tauri";

type CleanupKey = "recycleBin" | "thumbnail" | "temp";

interface CleanupRow {
  key: CleanupKey;
  titleKey: string;
  descKey: string;
  icon: LucideIcon;
  tone: string;
  size: number | null;
  count: number | null;
  cleanable: boolean;
}

export function Cleanup() {
  const { t } = useTranslation();
  const [bin, setBin] = useState<RecycleBinInfo | null>(null);
  const [thumb, setThumb] = useState<ThumbnailCacheInfo | null>(null);
  const [temp, setTemp] = useState<TempFilesInfo | null>(null);
  const [selected, setSelected] = useState<Record<CleanupKey, boolean>>({
    recycleBin: true,
    thumbnail: true,
    temp: false,
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setError(null);
    // Load each target on its own so one blocked probe cannot freeze the page.
    await Promise.allSettled([
      queryRecycleBin()
        .then(setBin)
        .catch((e) => setError(String(e))),
      queryThumbnailCache()
        .then(setThumb)
        .catch((e) => setError(String(e))),
    ]);
  }, []);

  // Temp size is a heavy background walk: seed from cache, then refill through a
  // TTL-gated refresh. 窗口不可见（托盘 / `--autostart`）时不起全量走盘——
  // %TEMP% 17.2 万文件，真机上走一遍就是几分钟一个核。
  const visible = useWindowVisible();
  useEffect(() => {
    let cancelled = false;
    void refresh();
    queryTempFiles()
      .then((cached) => {
        if (!cancelled && cached) setTemp(cached);
      })
      .catch(() => {});
    if (visible) {
      scanTempFiles(false)
        .then((info) => {
          if (!cancelled && info) setTemp(info);
        })
        .catch(() => {});
    }
    return () => {
      cancelled = true;
    };
  }, [refresh, visible]);

  /** 用户按「重新统计」= 明确要最新数字，这里才允许真走一遍 %TEMP%。 */
  const recount = async () => {
    setBusy(true);
    setError(null);
    try {
      await refresh();
      const info = await scanTempFiles(true);
      if (info) setTemp(info);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const rows: CleanupRow[] = [
    {
      key: "recycleBin",
      titleKey: "cleanup.recycleBin",
      descKey: "cleanup.recycleBinDesc",
      icon: Trash2,
      tone: "teal",
      size: bin?.size_bytes ?? null,
      count: bin?.item_count ?? null,
      cleanable: true,
    },
    {
      key: "thumbnail",
      titleKey: "cleanup.thumbnail",
      descKey: "cleanup.thumbnailDesc",
      icon: ImageIcon,
      tone: "violet",
      size: thumb?.size_bytes ?? null,
      count: thumb?.file_count ?? null,
      cleanable: true,
    },
    {
      key: "temp",
      titleKey: "cleanup.temp",
      descKey: "cleanup.tempDesc",
      icon: FolderX,
      tone: "orange",
      size: temp?.size_bytes ?? null,
      count: temp?.file_count ?? null,
      cleanable: true,
    },
  ];

  const selectedCleanable = rows.filter((r) => r.cleanable && selected[r.key]);
  const reclaimable = selectedCleanable.reduce((sum, r) => sum + (r.size ?? 0), 0);

  const toggle = (key: CleanupKey) => setSelected((s) => ({ ...s, [key]: !s[key] }));

  const onClean = async () => {
    if (selectedCleanable.length === 0) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      let locked = 0;
      // 排除规则放过的量和「删不掉」不是一件事：一个是我们按规则没删，
      // 一个是删失败。混成一句话会让人以为规则没生效。
      let ruleSkipped = 0;
      let ruleBytes = 0;
      if (selected.recycleBin) await emptyRecycleBin();
      if (selected.thumbnail) await cleanupThumbnailCache();
      if (selected.temp) {
        const res = await cleanupTempFiles();
        locked += res.locked_count;
        ruleSkipped += res.skipped_rule;
        ruleBytes += res.skipped_rule_bytes;
      }
      await refresh();
      const refreshed = await queryTempFiles();
      setTemp(refreshed);
      setNotice(
        locked > 0
          ? t("cleanup.tempPartial", { locked })
          : ruleSkipped > 0
            ? t("cleanup.ruleSkipped", {
                count: ruleSkipped,
                size: formatBytes(ruleBytes),
              })
            : t("cleanup.done"),
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div>
      <PageHeader
        title={t("cleanup.title")}
        subtitle={t("cleanup.subtitle")}
        action={
          <button className="btn btn-secondary" onClick={recount} disabled={busy}>
            <RefreshCw className={`h-4 w-4 ${busy ? "animate-spin" : ""}`} />
            {t("cleanup.scan")}
          </button>
        }
      />

      <div className="grid grid-cols-3 gap-4">
        <div className="col-span-2 space-y-4">
          {rows.map(({ key, titleKey, descKey, icon: Icon, tone, size, count, cleanable }) => (
            <button
              key={key}
              type="button"
              onClick={() => cleanable && toggle(key)}
              className={`card card-interactive flex w-full items-center gap-4 text-left ${
                selected[key] ? "border-accent-line" : ""
              }`}
            >
              <div className={`tile tile-${tone}`}>
                <Icon className="h-6 w-6" />
              </div>
              <div className="min-w-0 flex-1">
                <div className="text-subhead font-medium text-primary">{t(titleKey)}</div>
                <div className="mt-1 text-footnote text-secondary">{t(descKey)}</div>
                {!cleanable && (
                  <div className="mt-1 text-caption text-tertiary">
                    {t("cleanup.notSupported")}
                  </div>
                )}
              </div>
              <div className="shrink-0 text-right">
                <div className="text-title-3 text-primary">
                  {size === null ? "—" : formatBytes(size)}
                </div>
                <div className="mt-0.5 text-caption text-tertiary">
                  {count !== null ? `${count} ${t("common.items")}` : t("common.loading")}
                </div>
              </div>
              <span
                className={`ml-2 flex h-5 w-5 shrink-0 items-center justify-center rounded-sm border ${
                  selected[key]
                    ? "border-accent bg-accent text-on-accent"
                    : "border-border-strong bg-transparent"
                }`}
              >
                {selected[key] && <Check className="h-3.5 w-3.5" strokeWidth={3} />}
              </span>
            </button>
          ))}

          <div className="card flex items-start gap-3">
            <div className="tile tile-green tile-sm">
              <ShieldCheck className="h-4 w-4" />
            </div>
            <div>
              <div className="text-footnote font-medium text-primary">{t("cleanup.safeTitle")}</div>
              <div className="mt-1 text-footnote text-secondary">{t("cleanup.safeHint")}</div>
            </div>
          </div>
        </div>

        <div className="card flex h-fit flex-col">
          <div className="flex items-center gap-2.5">
            <div className="tile tile-blue tile-sm">
              <Sparkles className="h-4 w-4" />
            </div>
            {/* 标题与明细行都要能装下长名字（词条会随语言变长、用户目录名更长）：
                名称 truncate + title 给全文，右侧读数 shrink-0 不被挤走。 */}
            <span className="min-w-0 truncate text-callout font-medium text-primary" title={t("cleanup.summaryTitle")}>{t("cleanup.summaryTitle")}</span>
          </div>
          <div className="mt-6 text-caption text-tertiary">{t("cleanup.reclaimable")}</div>
          <div className="kpi-value mt-1">{formatBytes(reclaimable)}</div>
          <div className="mt-2 text-footnote text-secondary">
            {t("cleanup.selectedCount", { count: selectedCleanable.length })}
          </div>
          <div className="mt-5 space-y-2 border-t border-border pt-4">
            {rows.map((row) => (
              <div key={row.key} className="flex items-center justify-between gap-3 text-footnote">
                <span className="min-w-0 truncate text-secondary" title={t(row.titleKey)}>{t(row.titleKey)}</span>
                <span className={"shrink-0 " + (selected[row.key] ? "text-primary" : "text-tertiary")}>
                  {row.size === null ? "—" : formatBytes(row.size)}
                </span>
              </div>
            ))}
          </div>
          <ConfirmButton
            label={busy ? t("cleanup.cleaning") : t("cleanup.cleanAll")}
            confirmLabel={t("cleanup.cleanConfirm")}
            cancelLabel={t("common.cancel")}
            onConfirm={onClean}
            disabled={busy || selectedCleanable.length === 0}
            className="btn-accent mt-6 w-full"
          />
          <div className="mt-3 text-center text-caption text-tertiary">{t("cleanup.irreversible")}</div>
        </div>
      </div>

      {notice && <div className="alert alert-success">{notice}</div>}
      {error && <div className="alert">{error}</div>}
    </div>
  );
}
