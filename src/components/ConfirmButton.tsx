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

  if (!armed) {
    return (
      <button className={className} onClick={() => setArmed(true)} disabled={disabled}>
        {label}
      </button>
    );
  }

  return (
    <div className="flex items-center gap-1.5">
      <button
        className={confirmClassName ?? className}
        onClick={() => {
          setArmed(false);
          onConfirm();
        }}
        disabled={disabled}
      >
        {confirmLabel}
      </button>
      <button className="btn-ghost" onClick={() => setArmed(false)}>
        {cancelLabel}
      </button>
    </div>
  );
}