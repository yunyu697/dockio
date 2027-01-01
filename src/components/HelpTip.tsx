import { useCallback, useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

interface Props {
  /** 说明正文：只在鼠标悬停、键盘聚焦或点击问号按钮时显示。 */
  text: string;
  /** 允许调用方把它绝对定位在卡片角上。 */
  className?: string;
}

interface PopPos {
  left: number;
  top: number;
  above: boolean;
}

/**
 * 带圈问号帮助按钮：界面上只留一个 16px 的「?」，说明正文收进浮层。
 * 浮层挂到 body 上并用 fixed 定位，避免被卡片或滚动容器的 overflow 裁掉。
 */
export function HelpTip({ text, className = "" }: Props) {
  const { t } = useTranslation();
  const id = useId();
  const btnRef = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<PopPos | null>(null);

  const place = useCallback(() => {
    const btn = btnRef.current;
    if (!btn) return;
    const r = btn.getBoundingClientRect();
    const width = Math.min(280, Math.max(160, window.innerWidth - 16));
    const left = Math.min(Math.max(8, r.left + r.width / 2 - width / 2), window.innerWidth - width - 8);
    const above = r.bottom + 110 > window.innerHeight && r.top > 110;
    const top = above ? r.top - 6 : r.bottom + 6;
    setPos({ left, top, above });
  }, []);

  const show = useCallback(() => {
    place();
    setOpen(true);
  }, [place]);

  const hide = useCallback(() => setOpen(false), []);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    const onViewportChange = () => hide();
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
    };
  }, [open, hide]);

  if (!text) return null;

  return (
    <>
      <button
        ref={btnRef}
        type="button"
        className={`help-dot ${className}`}
        data-help-tip=""
        aria-label={t("common.help")}
        aria-expanded={open}
        aria-describedby={open ? id : undefined}
        onMouseEnter={show}
        onMouseLeave={hide}
        onFocus={show}
        onBlur={hide}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          if (open) hide();
          else show();
        }}
      >
        ?
      </button>
      {open && pos
        ? createPortal(
            <div
              id={id}
              role="tooltip"
              className="help-pop"
              data-help-pop=""
              style={{
                left: pos.left,
                top: pos.top,
                transform: pos.above ? "translateY(-100%)" : undefined,
              }}
            >
              {text}
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
