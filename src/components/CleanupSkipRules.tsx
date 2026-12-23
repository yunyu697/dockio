import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Plus, Trash2 } from "lucide-react";
import {
  cleanupSkipAdd,
  cleanupSkipList,
  cleanupSkipRemove,
  type SkipRule,
} from "@/bridge/tauri";

const KINDS = ["folder", "ext", "name"] as const;

/**
 * 排除清单：有些东西清了会立刻长回来，有些清了就是错的。
 *
 * 运维里最贵的一次教训不是「删错了」，是「删错了还在按计划反复删」。规则放在计划页
 * 而不是台账里：它约束的是计划执行，台账只是暴露问题的地方。
 *
 * 只约束目录目标——固定动作（临时目录、回收站、缩略图、WSL、系统占用）没有「这一块」
 * 的边界，硬开一个开关等于把整个动作关掉，那不是排除。
 */
export function CleanupSkipRules({ refreshKey = 0 }: { refreshKey?: number }) {
  const { t } = useTranslation();
  const [rules, setRules] = useState<SkipRule[] | null>(null);
  const [kind, setKind] = useState<(typeof KINDS)[number]>("folder");
  const [value, setValue] = useState("");
  const [note, setNote] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setRules(await cleanupSkipList());
    } catch (err) {
      setNote(String(err));
      setRules([]);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  const add = async () => {
    setNote(null);
    try {
      await cleanupSkipAdd(kind, value, "");
      setValue("");
      await load();
      setNote(t("tools.skAdded"));
    } catch (err) {
      setNote(String(err));
    }
  };

  const remove = async (id: string) => {
    setNote(null);
    try {
      await cleanupSkipRemove(id);
      await load();
    } catch (err) {
      setNote(String(err));
    }
  };

  return (
    <div className="card mb-3" data-skips={rules?.length ?? 0}>
      <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
        <div className="text-headline text-primary">{t("tools.skTitle")}</div>
        <div className="text-footnote text-tertiary">{t("tools.skHint")}</div>
      </div>

      {rules && rules.length > 0 && (
        <div className="mt-2 flex flex-col">
          {rules.map((rule) => (
            <div
              key={rule.id}
              className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-border/60 py-2 last:border-b-0"
              data-skip={rule.id}
              data-skip-kind={rule.kind}
            >
              <span className="text-caption text-secondary">{t(`tools.skKind_${rule.kind}`)}</span>
              <span className="min-w-0 flex-1 truncate font-mono text-body text-primary" title={rule.value}>
                {rule.value}
              </span>
              <button
                className="btn btn-ghost btn-sm"
                data-skip-remove={rule.id}
                onClick={() => void remove(rule.id)}
              >
                <Trash2 className="h-4 w-4" />
                {t("tools.skRemove")}
              </button>
            </div>
          ))}
        </div>
      )}
      {rules && rules.length === 0 && (
        <div className="mt-2 text-footnote text-tertiary" data-skips-empty>
          {t("tools.skEmpty")}
        </div>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-2">
        <select
          className="input"
          value={kind}
          data-skip-kind-select
          onChange={(e) => setKind(e.target.value as (typeof KINDS)[number])}
        >
          {KINDS.map((k) => (
            <option key={k} value={k}>
              {t(`tools.skKind_${k}`)}
            </option>
          ))}
        </select>
        <input
          className="input min-w-0 flex-1"
          data-skip-value
          value={value}
          placeholder={t(`tools.skPlaceholder_${kind}`)}
          onChange={(e) => setValue(e.target.value)}
        />
        <button className="btn btn-secondary" data-skip-add onClick={() => void add()} disabled={!value.trim()}>
          <Plus className="h-4 w-4" />
          {t("tools.skAdd")}
        </button>
      </div>
      {note && (
        <div className="mt-2 text-caption text-warning" data-skip-note>
          {note}
        </div>
      )}
    </div>
  );
}

export default CleanupSkipRules;
