import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { onInstanceMerged, type MergedEvent } from "@/bridge/tauri";

/** 回执自己留这么久。用户也可以立刻关掉——它不是要点，只是一句交代。 */
const RECEIPT_MS = 8000;

/**
 * 「重复启动已合并到本窗口」的一次性回执。
 *
 * 单实例闸门的副作用是：用户点开图标，窗口跳出来，但看起来什么都没发生。
 * 这一行就是那句交代——谁被合并了、这是第几次。它不占位（没有触发就不渲染），
 * 也不解释原理，只给状态和一个关掉的出口。
 */
export function MergeReceipt() {
  const { t } = useTranslation();
  const [event, setEvent] = useState<MergedEvent | null>(null);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void onInstanceMerged((next) => {
      setEvent(next);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setEvent(null), RECEIPT_MS);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      window.clearTimeout(timer.current);
      unlisten?.();
    };
  }, []);

  if (!event) return null;

  return (
    <div
      className="mb-4 flex items-center gap-2 rounded-md bg-surface-hover px-3 py-2"
      data-merge-receipt={event.source}
      data-merge-total={event.total}
    >
      <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-accent" />
      <span className="text-footnote text-primary">{t("settings.instanceMergedNow")}</span>
      <span className="text-footnote text-tertiary">
        {t(event.source === "login" ? "settings.instanceSrcLogin" : "settings.instanceSrcUser")} ·{" "}
        {t("settings.singleInstanceMerged", { count: event.total })}
      </span>
      <button className="btn-ghost btn-sm ml-auto" onClick={() => setEvent(null)}>
        {t("settings.instanceDismiss")}
      </button>
    </div>
  );
}
