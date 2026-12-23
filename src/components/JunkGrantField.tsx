import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { systemJunkItems, type JunkItem } from "@/bridge/tauri";
import { JUNK_HINT, JUNK_LABEL, JUNK_RISK_COLOR } from "@/lib/junkLabels";

const SCOPE_SAFE = "safe";
const SCOPE_WIDE = "safe_careful";

/** 清单只取一次就够：它描述的是后端的能力，不随机器状态变。 */
let itemsPromise: Promise<JunkItem[]> | null = null;
function loadItems(): Promise<JunkItem[]> {
  if (!itemsPromise) itemsPromise = systemJunkItems();
  return itemsPromise;
}

/** 某个范围下会被碰到的项（可删、且落在范围内）。排除项只在这批里挑。 */
export function itemsInScope(items: JunkItem[], scope: string): JunkItem[] {
  const wide = scope === SCOPE_WIDE;
  return items.filter(
    (item) => item.deletable && (item.risk === "safe" || (wide && item.risk === "careful")),
  );
}

interface Props {
  scope: string;
  exclude: string[];
  onScope: (scope: string) => void;
  onExclude: (exclude: string[]) => void;
  busy?: boolean;
  /**
   * 是不是后台自动执行（规则）/ 到点自动执行（计划）。决定说明文字的口气：
   * 自动的那一路要直说「半夜会真的删」，只提醒的那一路不必吓人。
   */
  auto: boolean;
}

/**
 * 「清到哪一档 + 哪些别动」——规则页与清理计划页共用同一个控件。
 *
 * 同一个能力在两处各画一套，是这类配置最终长歪的固定路径：一处能选宽范围、
 * 另一处只能安全档，用户就会以为他选的「别动 Windows.old」已经生效。所以范围、
 * 排除项、范围说明三件事只在这里实现一次。
 */
export function JunkGrantField({ scope, exclude, onScope, onExclude, busy, auto }: Props) {
  const { t } = useTranslation();
  const [items, setItems] = useState<JunkItem[] | null>(null);
  const [failure, setFailure] = useState(false);

  useEffect(() => {
    let alive = true;
    loadItems()
      .then((list) => alive && setItems(list))
      .catch(() => alive && setFailure(true));
    return () => {
      alive = false;
    };
  }, []);

  const inScope = useMemo(
    () => (items ? itemsInScope(items, scope) : []),
    [items, scope],
  );
  const kept = inScope.filter((item) => !exclude.includes(item.id));

  // 自动执行的那一轮没人看着，后端只清安全档；所以「会清几项」要按安全档算，
  // 不能拿宽范围的总数报给用户——那会让人以为谨慎项也会被规则清掉。
  const autoSafe = useMemo(
    () => (items ? itemsInScope(items, SCOPE_SAFE) : []),
    [items],
  );
  const autoKept = autoSafe.filter((item) => !exclude.includes(item.id));
  const autoHeld = auto ? inScope.length - autoSafe.length : 0;

  const note = !auto
    ? t("rules.junkNotifyNote")
    : scope === SCOPE_WIDE
      ? t("rules.junkCarefulNote")
      : t("rules.junkAutoNote");

  const toggle = (id: string, allow: boolean) => {
    const next = allow
      ? exclude.filter((item) => item !== id)
      : [...exclude.filter((item) => item !== id), id];
    onExclude(next);
  };

  return (
    <div className="flex w-full flex-col gap-2 rounded-[--radius-sm] border border-border px-3 py-2">
      <div className="flex flex-wrap items-center gap-3">
        <label className="flex items-center gap-2 text-footnote text-secondary">
          {t("rules.junkScope")}
          <select
            className="input"
            value={scope === SCOPE_WIDE ? SCOPE_WIDE : SCOPE_SAFE}
            onChange={(e) => onScope(e.target.value)}
            disabled={busy}
          >
            <option value={SCOPE_SAFE}>{t("rules.junkScopeSafe")}</option>
            <option value={SCOPE_WIDE}>{t("rules.junkScopeCareful")}</option>
          </select>
        </label>
        <span className="text-caption text-tertiary" data-junk-grant-summary>
          {failure
            ? t("rules.junkItemsFailed")
            : !items
              ? t("rules.junkItemsLoading")
              : !auto
                ? t("rules.junkKeepSummary", { keep: kept.length, all: inScope.length })
                : autoHeld > 0
                  ? t("rules.junkKeepSummaryAuto", {
                      keep: autoKept.length,
                      held: autoHeld,
                    })
                  : t("rules.junkKeepSummaryAutoSafe", { keep: autoKept.length })}
        </span>
      </div>

      {/* 范围和剪刀必须同一把：阈值的读数按同一个范围 + 排除项算，界面要说出来，
          否则用户会以为「安全档 13 MB 没过门槛」等于「这一轮什么都没清」。 */}
      <p
        className={`text-caption ${scope === SCOPE_WIDE ? "text-warning" : "text-tertiary"}`}
      >
        {note}
      </p>

      {items && inScope.length === 0 && (
        <p className="text-caption text-warning">{t("rules.junkKeepEmpty")}</p>
      )}

      {items && inScope.length > 0 && (
        <div className="flex flex-col gap-1">
          <span className="text-caption text-secondary">{t("rules.junkKeepTitle")}</span>
          <div className="flex flex-wrap gap-x-4 gap-y-1">
            {inScope.map((item) => {
              const allow = !exclude.includes(item.id);
              return (
                <label
                  key={item.id}
                  className="flex items-center gap-1.5 text-footnote text-primary"
                  title={t(`tools.${JUNK_HINT[item.id] ?? "sysJunkWerHint"}`)}
                >
                  <input
                    type="checkbox"
                    checked={allow}
                    disabled={busy}
                    onChange={(e) => toggle(item.id, e.target.checked)}
                  />
                  <span className={allow ? "" : "text-tertiary line-through"}>
                    {t(`tools.${JUNK_LABEL[item.id] ?? "sysJunkWerUser"}`)}
                  </span>
                  <span className={`text-caption ${JUNK_RISK_COLOR[item.risk] ?? "text-tertiary"}`}>
                    {t(`tools.sysJunkRisk_${item.risk}`)}
                  </span>
                </label>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
