import { useState } from "react";
import { useTranslation } from "react-i18next";

interface EndProcessConfirmProps {
  /** 进程名与 PID：问的那一句必须带上它们，不能只有「确认」。 */
  name: string;
  pid: number;
  /**
   * 后端给的类别键（browser | editor | office | creative | media）。
   * 空串表示不属于会弄丢东西的那一类——那就一步做完。
   */
  riskyKind: string;
  /** 取证标记前缀：`ports` / `proc`。 */
  mark: string;
  label: string;
  cancelLabel: string;
  busy?: boolean;
  onConfirm: () => void;
}

/**
 * 结束一个进程的确认。
 *
 * 摩擦要和代价相称：用户从表里指名道姓挑了一个进程，若它没有未保存内容，再按两下只是
 * 仪式；可若它是浏览器或编辑器，这一下会连带关掉别人的活。所以分两种：无代价一步做完，
 * 有代价先停下来问一句「确认结束 X（PID n）？」——问的是具体哪个进程，不是抽象的
 * 「确定吗」。
 */
export function EndProcessConfirm({
  name,
  pid,
  riskyKind,
  mark,
  label,
  cancelLabel,
  busy,
  onConfirm,
}: EndProcessConfirmProps) {
  const { t } = useTranslation();
  const [armed, setArmed] = useState(false);
  const risky = riskyKind !== "";

  // 无代价：一步。有理有据的一下不该被仪式挡住。
  if (!risky) {
    return (
      <button
        className="btn btn-secondary btn-sm"
        onClick={onConfirm}
        disabled={busy}
        data-end-go={mark}
        data-end-armed="0"
      >
        {label}
      </button>
    );
  }

  if (!armed) {
    return (
      <button
        className="btn btn-secondary btn-sm"
        onClick={() => setArmed(true)}
        disabled={busy}
        data-end-go={mark}
        data-end-armed="0"
      >
        {label}
      </button>
    );
  }

  return (
    <div
      className="flex flex-wrap items-center justify-end gap-2"
      data-end-armed="1"
      data-end-mark={mark}
    >
      <span className="text-footnote text-warning" data-end-ask="">
        {t("tools.endAsk", { process: name, pid })}
      </span>
      <button
        className="btn btn-danger btn-sm"
        onClick={() => {
          setArmed(false);
          onConfirm();
        }}
        disabled={busy}
        data-end-risky-go=""
      >
        {t("tools.endRiskyGo")}
      </button>
      <button className="btn btn-ghost btn-sm" onClick={() => setArmed(false)} data-end-cancel="">
        {cancelLabel}
      </button>
    </div>
  );
}
