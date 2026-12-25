import { useState } from "react";

interface ConfirmButtonProps {
  label: string;
  /** Text of the second, arming click. Keep it a verb: 确认清空 / 确认清理. */
  confirmLabel: string;
  cancelLabel: string;
  onConfirm: () => void;
  /** `btn-danger` for destructive actions, `btn-accent` / `btn-secondary` otherwise. */
  className?: string;
  /**
   * Tone of the arming click. Defaults to `className`, so an enable reads as a
   * normal action in both steps; only pass it when the second click differs.
   */
  confirmClassName?: string;
  disabled?: boolean;
}

/** 布局类不属于按钮自己，属于按钮所在的那一格：`w-full` / `mt-6` / `ml-auto`
 *  在两态里必须落在同一个盒子上，否则点一次「确认」整块按钮会挪位置。 */
const LAYOUT_CLASS = /^(w-full|w-[\w./[\]-]+|mt-[\w./[\]-]+|mb-[\w./[\]-]+|ml-auto|mr-auto|mx-auto)$/;

function splitLayout(className: string): { visual: string; layout: string } {
  const visual: string[] = [];
  const layout: string[] = [];
  for (const token of className.split(/\s+/).filter(Boolean)) {
    (LAYOUT_CLASS.test(token) ? layout : visual).push(token);
  }
  return { visual: visual.join(" "), layout: layout.join(" ") };
}

/**
 * Two-step button for actions that cannot be undone. The app previously mixed
 * one-click destructive buttons with two-step ones on the same kind of action,
 * which taught users that a single click is safe.
 */
export function ConfirmButton({
  label,
  confirmLabel,
  cancelLabel,
  onConfirm,
  className = "btn-danger",
  confirmClassName,
  disabled,
}: ConfirmButtonProps) {
  const [armed, setArmed] = useState(false);
  const { visual, layout } = splitLayout(className);

  // 两态共用同一层布局：容器 `inline-flex` 自然宽时和单个按钮等宽，
  // 带 `w-full` 时容器撑满、主按钮吃掉剩余宽度，取消留给自己的字宽。
  // 之前 armed 态容器没有 w-full，主按钮的 `w-full` 相对容器 100% 撑满，
  // 取消按钮被压到 min-content —— 中文在 34px 宽里只能竖排，h-9 装两行就切字。
  if (!armed) {
    return (
      <div className={`inline-flex items-center gap-1.5 ${layout}`}>
        <button className={`${visual} min-w-0 flex-1`} onClick={() => setArmed(true)} disabled={disabled}>
          {label}
        </button>
      </div>
    );
  }

  return (
    <div className={`inline-flex items-center gap-1.5 ${layout}`}>
      <button
        className={`${confirmClassName ?? visual} min-w-0 flex-1`}
        onClick={() => {
          setArmed(false);
          onConfirm();
        }}
        disabled={disabled}
      >
        {confirmLabel}
      </button>
      <button className="btn-ghost shrink-0" onClick={() => setArmed(false)}>
        {cancelLabel}
      </button>
    </div>
  );
}
