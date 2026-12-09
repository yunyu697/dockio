import { useState } from "react";

interface ConfirmButtonProps {
  label: string;
  /** Text of the second, arming click. Keep it a verb: 确认清空 / 确认清理. */
  confirmLabel: string;
  cancelLabel: string;
  onConfirm: () => void;
  /** `btn-danger` for destructive actions, `btn-secondary` for long rebuilds. */
  className?: string;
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
        className="btn-danger"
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