import { useEffect, useRef, useState } from "react";

interface TypedConfirmDialogProps {
  title: string;
  /** What happens, who it affects, and how to get back — the same four answers a
   *  second confirmation owes, in a dialog because the consequence is not local. */
  description: string;
  /** The literal word the user has to type. Localised: 确认禁用 / DISABLE. */
  phrase: string;
  hint: string;
  inputLabel: string;
  confirmLabel: string;
  cancelLabel: string;
  busyLabel: string;
  busy?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

/**
 * Confirmation for the one case where a second click is not enough: the action
 * cuts this machine off the network. Typing the word is the only way to make the
 * user read the sentence, and it keeps the red button from being reachable by
 * muscle memory. Everything else in the app stays on the two-step button.
 */
export function TypedConfirmDialog({
  title,
  description,
  phrase,
  hint,
  inputLabel,
  confirmLabel,
  cancelLabel,
  busyLabel,
  busy,
  onConfirm,
  onCancel,
}: TypedConfirmDialogProps) {
  const [typed, setTyped] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const matched = typed.trim() === phrase;

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6"
      data-typed-confirm=""
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="w-full max-w-[440px] rounded-xl border border-border bg-surface p-5"
      >
        <div className="text-[16px] font-semibold leading-6 text-primary">{title}</div>
        <p className="mt-2 text-footnote leading-5 text-secondary">{description}</p>
        <p className="mt-3 text-footnote text-tertiary">{hint}</p>
        <input
          ref={inputRef}
          className="input mt-2 w-full font-mono"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && matched && !busy) onConfirm();
          }}
          placeholder={phrase}
          aria-label={inputLabel}
          spellCheck={false}
          autoComplete="off"
          data-typed-input=""
        />
        <div className="mt-4 flex items-center justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onCancel}>
            {cancelLabel}
          </button>
          <button
            type="button"
            className="btn btn-danger"
            disabled={!matched || busy}
            onClick={onConfirm}
            data-typed-submit=""
          >
            {busy ? busyLabel : confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
