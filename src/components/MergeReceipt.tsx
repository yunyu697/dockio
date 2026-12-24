import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  getInstanceState,
  onInstanceMerged,
  type InstanceState,
  type MergedEvent,
} from "@/bridge/tauri";
import { clockStamp, exitKindKey, originKey, spanParts } from "@/lib/instanceReport";

/** 折叠态自己留这么久。展开态不收——用户正在看，收掉就是取消他的动作。 */
const RECEIPT_MS = 8000;

/** 10 分钟内点到这个数才值得说一句「你连点了」——两次还算正常操作。 */
const BURST_SHOWN = 3;

/**
 * 「重复启动已合并到本窗口」的回执。
 *
 * 折叠态是一句交代：谁被合并了、这是第几次。展开后摊成两栏——本次运行、上次运行，
 * 每行给来源、几点、有没有真的把窗口叫到前台。用户真正会问的是「刚才那一下到底
 * 算不算数」，而「叫没叫窗口」是唯一能回答它的那一列：登录自启那份故意不叫。
 * 上次那一栏来自盘上的流水，所以「关机前是不是也被合并过」也说得清。
 */
export function MergeReceipt() {
  const { t } = useTranslation();
  const [event, setEvent] = useState<MergedEvent | null>(null);
  const [detail, setDetail] = useState<InstanceState | null>(null);
  const [expanded, setExpanded] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  // 定时器回调里读不到最新的 expanded，用 ref 兜住「展开时不许自己收」。
  const expandedRef = useRef(false);

  useEffect(() => {
    const arm = () => {
      window.clearTimeout(timer.current);
      if (expandedRef.current) return;
      timer.current = window.setTimeout(() => setEvent(null), RECEIPT_MS);
    };
    let unlisten: (() => void) | undefined;
    void onInstanceMerged((next) => {
      setEvent(next);
      void getInstanceState()
        .then(setDetail)
        .catch(() => setDetail(null));
      arm();
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      window.clearTimeout(timer.current);
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    expandedRef.current = expanded;
    // 一展开就停表；收起后不重新计时，用户已经知道了，别再来一次。
    if (expanded) window.clearTimeout(timer.current);
  }, [expanded]);

  if (!event) return null;

  const sourceLabel = t(
    event.source === "login" ? "settings.instanceSrcLogin" : "settings.instanceSrcUser",
  );
  const sourceName = (source: "user" | "login") =>
    t(source === "login" ? "settings.instanceSrcLogin" : "settings.instanceSrcUser");

  return (
    <div
      className="mb-4 rounded-md bg-surface-hover px-3 py-2"
      data-merge-receipt={event.source}
      data-merge-total={event.total}
      data-merge-expanded={expanded ? "1" : "0"}
    >
      <div className="flex items-center gap-2">
        <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-accent" />
        <span className="text-footnote text-primary">{t("settings.instanceMergedNow")}</span>
        <span className="text-footnote text-tertiary">
          {sourceLabel} · {t("settings.singleInstanceMerged", { count: event.total })}
        </span>
        <button
          className="btn-ghost btn-sm ml-auto"
          data-merge-toggle
          onClick={() => setExpanded((v) => !v)}
        >
          {expanded ? t("settings.instanceCollapse") : t("settings.instanceExpand")}
        </button>
        <button className="btn-ghost btn-sm" data-merge-dismiss onClick={() => setEvent(null)}>
          {t("settings.instanceDismiss")}
        </button>
      </div>
      {expanded && detail && (
        <div className="mt-2 flex flex-col gap-2" data-merge-detail={detail.recent.length}>
          {/* 连点与「开机自启一次」在总数上长得一样，只有时间窗能分开。 */}
          {detail.burst >= BURST_SHOWN && (
            <div className="text-footnote text-secondary" data-merge-burst={detail.burst}>
              {t("settings.instanceBurst", { count: detail.burst })}
            </div>
          )}
          {/* 这一份是谁拉起来的：回执只说「又被并进来一次」，说不清本窗口自己是哪来的。 */}
          {detail.origin !== null && (
            <div className="text-footnote text-tertiary" data-merge-origin={detail.origin}>
              {t("settings.instanceOriginLabel")} · {t(originKey(detail.origin))}
            </div>
          )}
          <div className="grid gap-x-4 gap-y-2 sm:grid-cols-2">
            <section data-merge-this-run={detail.recent.length}>
              <div className="text-footnote text-tertiary">
                {t("settings.instanceThisRun")}
              </div>
              {detail.recent.length === 0 ? (
                <div className="text-footnote text-tertiary">{t("settings.singleInstanceQuiet")}</div>
              ) : (
                detail.recent.map((record) => (
                  <div
                    key={record.seq}
                    className="flex items-center gap-2 text-footnote"
                    data-merge-detail-seq={record.seq}
                    data-merge-detail-source={record.source}
                    data-merge-detail-raised={record.raised ? "1" : "0"}
                  >
                    <span className="w-7 shrink-0 text-tertiary">#{record.seq}</span>
                    <span className="text-secondary">{sourceName(record.source)}</span>
                    <span className="text-tertiary">{clockStamp(record.at_ms)}</span>
                    <span className={`ml-auto ${record.raised ? "text-secondary" : "text-tertiary"}`}>
                      {t(record.raised ? "settings.instanceRaised" : "settings.instanceKeptQuiet")}
                    </span>
                  </div>
                ))
              )}
            </section>
            {/* 上一次运行的那一段：关机前的账，只有盘上留着才说得出来。 */}
            <section data-merge-prev-run={detail.previous ? detail.previous.records.length : "none"}>
              <div className="text-footnote text-tertiary">
                {t("settings.instancePrevRun")}
                {detail.previous && ` · ${clockStamp(detail.previous.started_ms)}`}
              </div>
              {/* 上次是怎么收的尾：没记上就是被掐掉的——这一句正是「它自己崩了吗」的答案。 */}
              {detail.previous && (
                <div
                  className="text-footnote text-tertiary"
                  data-merge-prev-ended={
                    detail.previous.ended ? detail.previous.ended.kind : "none"
                  }
                >
                  {detail.previous.ended
                    ? `${t(exitKindKey(detail.previous.ended.kind))} · ${clockStamp(detail.previous.ended.at_ms)}`
                    : t("settings.instanceExitUnknown")}
                  {/* 跑了多久：有收尾才有。没有就不写，别拿「现在」去凑一个数。 */}
                  {detail.previous.duration_ms !== null &&
                    ` · ${t("settings.instanceSpanLabel")} ${t(spanParts(detail.previous.duration_ms).key, { n: spanParts(detail.previous.duration_ms).n })}`}
                </div>
              )}
              {detail.previous === null ? (
                <div className="text-footnote text-tertiary">{t("settings.instancePrevEmpty")}</div>
              ) : detail.previous.records.length === 0 ? (
                <div className="text-footnote text-tertiary">
                  {t("settings.singleInstanceQuietPrev")}
                </div>
              ) : (
                detail.previous.records.map((record, index) => (
                  <div
                    key={`${record.at_ms}-${index}`}
                    className="flex items-center gap-2 text-footnote"
                    data-merge-prev-source={record.source}
                    data-merge-prev-raised={record.raised ? "1" : "0"}
                  >
                    <span className="text-secondary">{sourceName(record.source)}</span>
                    <span className="text-tertiary">{clockStamp(record.at_ms)}</span>
                    <span className={`ml-auto ${record.raised ? "text-secondary" : "text-tertiary"}`}>
                      {t(record.raised ? "settings.instanceRaised" : "settings.instanceKeptQuiet")}
                    </span>
                  </div>
                ))
              )}
            </section>
          </div>
        </div>
      )}
    </div>
  );
}
