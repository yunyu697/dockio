import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  cleanupCarefulBatch,
  cleanupCarefulBatchAdmin,
  formatBytes,
  systemJunkDelete,
  type CarefulBatch,
} from "@/bridge/tauri";

/**
 * 「一次清掉谨慎项」：算批次、摆确认条、真删、全需管理员时改走提权。
 *
 * 同一件事在体检行与规则页两处出现，所以抽成一个组件——两处各写一套，
 * 「会删几项、能腾多少」迟早对不上，而这里错了就是删错东西或白点一次。
 *
 * `onDone` 在真删成功后调，让调用方去重取自己的数（体检行取体检表，
 * 规则页取回执）——这一下清了什么，两处都得当场变。
 */
export function CarefulBatchAction({
  target,
  planId,
  onDone,
}: {
  target: string;
  /** 从某条清理计划点进来的：批次按那条计划自己的范围与排除项算。 */
  planId?: string;
  onDone?: () => void | Promise<void>;
}) {
  const { t } = useTranslation();
  /** 待确认批次：非空就是「会删哪些、能腾多少」已经算好，等用户点头。 */
  const [batch, setBatch] = useState<CarefulBatch | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  const ask = useCallback(async () => {
    setBusy(true);
    setFailure(null);
    setNote(null);
    try {
      const next = await cleanupCarefulBatch(target, planId);
      if (next.ids.length === 0) {
        // 一项可清的都没有：得说清是「本机没有」还是「被排除项挡掉了」。
        // 混成一句「没有可清的谨慎项」，用户会以为自己配的排除项没生效。
        setBatch(null);
        setNote(
          next.excluded.length > 0
            ? t("tools.frCarefulExcluded", { count: next.excluded.length })
            : t("tools.frCarefulNone"),
        );
        return;
      }
      setBatch(next);
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [target, planId, t]);

  const run = useCallback(async () => {
    if (!batch) return;
    setBusy(true);
    setFailure(null);
    setNote(null);
    try {
      const res = await systemJunkDelete(batch.ids);
      setBatch(null);
      await onDone?.();
      setNote(
        t("tools.frCarefulDone", {
          count: res.outcomes.length,
          size: formatBytes(res.freed),
          admin:
            res.skipped_admin.length > 0
              ? t("tools.frCarefulDoneAdmin", { count: res.skipped_admin.length })
              : "",
        }),
      );
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [batch, onDone, t]);

  /**
   * 全都要管理员时那一下：换一个管理员进程去删同一批。
   *
   * 提权真起来了这个窗口会退出，所以这里不写「删完了」的结论，只说正在交接。
   */
  const runElevated = useCallback(async () => {
    setBusy(true);
    setFailure(null);
    setNote(null);
    try {
      const res = await cleanupCarefulBatchAdmin();
      if (!res.elevated) setNote(t("tools.frCarefulElevateOff"));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [t]);

  const allNeedAdmin =
    batch !== null && batch.needs_admin.length === batch.ids.length && !batch.elevated;

  return (
    <div className="flex flex-col gap-1">
      <div className="flex flex-wrap items-center gap-2">
        <button
          className="btn btn-secondary btn-sm"
          disabled={busy}
          onClick={() => void ask()}
          data-careful-ask={target}
        >
          {t("tools.frCarefulAsk")}
        </button>
      </div>
      {batch && (
        <div
          className="rounded-md border border-border bg-inset px-3 py-2"
          data-careful-confirm={batch.ids.length}
        >
          <div className="text-caption text-secondary">
            {t("tools.frCarefulConfirm", {
              count: batch.ids.length,
              size: formatBytes(batch.bytes),
            })}
          </div>
          {batch.needs_admin.length > 0 && (
            <div className="mt-1 text-caption text-warning">
              {t("tools.frCarefulNeedsAdmin", { count: batch.needs_admin.length })}
            </div>
          )}
          {batch.excluded.length > 0 && (
            <div
              className="mt-1 text-caption text-tertiary"
              data-careful-excluded={batch.excluded.length}
            >
              {t("tools.frCarefulExcludedHeld", { count: batch.excluded.length })}
            </div>
          )}
          <div className="mt-2 flex flex-wrap items-center gap-2">
            {/* 全都要管理员时，红色删除按钮点了只会一项项跳过——那种情况下
                按钮就改成提权那条路，别给一个注定空转的动作。 */}
            {allNeedAdmin ? (
              <button
                className="btn btn-danger btn-sm"
                disabled={busy}
                onClick={() => void runElevated()}
                data-careful-elevate={batch.ids.length}
              >
                {t("tools.frCarefulElevate", { size: formatBytes(batch.bytes) })}
              </button>
            ) : (
              <button
                className="btn btn-danger btn-sm"
                disabled={busy}
                onClick={() => void run()}
              >
                {t("tools.frCarefulGo", { size: formatBytes(batch.bytes) })}
              </button>
            )}
            <button className="btn-ghost btn-sm" onClick={() => setBatch(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </div>
      )}
      {note && (
        <div className="text-caption text-tertiary" data-careful-result={note.length}>
          {note}
        </div>
      )}
      {failure && (
        <div className="text-caption text-danger" data-careful-result-error={1}>
          {failure}
        </div>
      )}
    </div>
  );
}
