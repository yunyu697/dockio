import { useState } from "react";
import type { CleanupPlan } from "@/bridge/tauri";

const AGES = [7, 30, 90] as const;

export interface PlanTargetChoice {
  olderDays: number;
  /** null = 新建一条计划；否则把目录并进这条已有计划。 */
  planId: string | null;
}

interface PlanTargetDialogProps {
  folderLabel: string;
  folderPath: string;
  /** 已有计划，够用户选择「并进哪一条」。 */
  plans: CleanupPlan[];
  busy: boolean;
  title: string;
  description: string;
  ageLabel: string;
  ageUnit: string;
  intoLabel: string;
  newPlanLabel: string;
  confirmLabel: string;
  busyLabel: string;
  cancelLabel: string;
  error: string | null;
  onSubmit: (choice: PlanTargetChoice) => void;
  onCancel: () => void;
}

/**
 * 「把这个目录放进清理计划」。
 *
 * 从大文件页的树上点进来，所以路径不需要用户手打。要决定的只有两件事：多少天
 * 没动过才算可以清，以及并进哪条计划。年龄默认 30 天——短于一个月，误删的
 * 机会比省下的空间值钱得多。
 */
export function PlanTargetDialog({
  folderLabel,
  folderPath,
  plans,
  busy,
  title,
  description,
  ageLabel,
  ageUnit,
  intoLabel,
  newPlanLabel,
  confirmLabel,
  busyLabel,
  cancelLabel,
  error,
  onSubmit,
  onCancel,
}: PlanTargetDialogProps) {
  const [age, setAge] = useState(30);
  const [planId, setPlanId] = useState<string | null>(null);

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6">
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="w-full max-w-[480px] rounded-xl border border-border bg-surface p-5"
      >
        <div className="text-[16px] font-semibold leading-6 text-primary">{title}</div>
        <p className="mt-2 break-all font-mono text-footnote text-secondary">{folderPath}</p>
        <p className="mt-2 text-footnote leading-5 text-secondary">{description}</p>

        <div className="mt-4 flex flex-wrap items-center gap-2">
          <span className="text-footnote text-secondary">{ageLabel}</span>
          <div className="seg">
            {AGES.map((days) => (
              <button
                key={days}
                type="button"
                className={`seg-item ${age === days ? "seg-item-on" : ""}`}
                onClick={() => setAge(days)}
                disabled={busy}
              >
                {days} {ageUnit}
              </button>
            ))}
          </div>
          <input
            className="input w-20"
            inputMode="numeric"
            value={age}
            aria-label={ageLabel}
            disabled={busy}
            onChange={(event) => {
              const next = Number(event.target.value.replace(/[^\d]/g, ""));
              setAge(Number.isFinite(next) ? next : 0);
            }}
          />
          <span className="text-footnote text-tertiary">{ageUnit}</span>
        </div>

        <div className="mt-4 flex flex-wrap items-center gap-2">
          <span className="text-footnote text-secondary">{intoLabel}</span>
          <select
            className="input max-w-[18rem]"
            value={planId ?? ""}
            aria-label={intoLabel}
            disabled={busy}
            onChange={(event) => setPlanId(event.target.value || null)}
          >
            <option value="">{newPlanLabel}</option>
            {plans.map((plan) => (
              <option key={plan.id} value={plan.id}>
                {plan.name} · {plan.time}
              </option>
            ))}
          </select>
        </div>

        {error && (
          <p className="mt-3 break-all text-footnote text-danger">{error}</p>
        )}

        <div className="mt-4 flex items-center justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onCancel} disabled={busy}>
            {cancelLabel}
          </button>
          <button
            type="button"
            className="btn btn-accent"
            disabled={busy || age < 1}
            onClick={() => onSubmit({ olderDays: age, planId })}
            title={folderLabel}
          >
            {busy ? busyLabel : confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
