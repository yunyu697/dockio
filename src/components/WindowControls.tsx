/**
 * 自绘窗口按钮：最小化 / 最大化-还原 / 关闭。
 *
 * 尺寸按 Windows 11 惯例：46×56 命中区，图标 10px 线性。关闭键 hover 用系统红
 * #C42B1C 且图标转白，其余两个键 hover 只抬一层底色——这样亮暗两套主题下都
 * 不会出现「系统灰按钮浮在自绘底板上」的割裂感。
 */

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  closeWindow,
  minimizeWindow,
  toggleMaximizeWindow,
  windowIsMaximized,
} from "@/lib/windowChrome";

function MinimizeGlyph() {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
      <path d="M0 5.5h10" stroke="currentColor" strokeWidth="1" />
    </svg>
  );
}

function MaximizeGlyph() {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
      <rect x="0.5" y="0.5" width="9" height="9" fill="none" stroke="currentColor" strokeWidth="1" />
    </svg>
  );
}

function RestoreGlyph() {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
      <path d="M2.5 2.5V0.5h7v7h-2" fill="none" stroke="currentColor" strokeWidth="1" />
      <rect x="0.5" y="2.5" width="7" height="7" fill="none" stroke="currentColor" strokeWidth="1" />
    </svg>
  );
}

function CloseGlyph() {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
      <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="currentColor" strokeWidth="1" />
    </svg>
  );
}

export function WindowControls() {
  const { t } = useTranslation();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    let alive = true;
    const sync = () => {
      void windowIsMaximized().then((value) => {
        if (alive) setMaximized(value);
      });
    };
    sync();
    window.addEventListener("resize", sync);
    return () => {
      alive = false;
      window.removeEventListener("resize", sync);
    };
  }, []);

  const base =
    "flex h-14 w-[46px] items-center justify-center text-secondary transition-colors";

  return (
    <div className="flex items-stretch" data-no-drag data-window-controls="">
      <button
        type="button"
        className={`${base} hover:bg-surface-hover hover:text-primary`}
        title={t("win.minimize")}
        aria-label={t("win.minimize")}
        data-win-btn="minimize"
        onClick={() => void minimizeWindow()}
      >
        <MinimizeGlyph />
      </button>
      <button
        type="button"
        className={`${base} hover:bg-surface-hover hover:text-primary`}
        title={maximized ? t("win.restore") : t("win.maximize")}
        aria-label={maximized ? t("win.restore") : t("win.maximize")}
        data-win-btn={maximized ? "restore" : "maximize"}
        onClick={() => void toggleMaximizeWindow()}
      >
        {maximized ? <RestoreGlyph /> : <MaximizeGlyph />}
      </button>
      <button
        type="button"
        className={`${base} hover:bg-[#C42B1C] hover:text-white`}
        title={t("win.close")}
        aria-label={t("win.close")}
        data-win-btn="close"
        onClick={() => void closeWindow()}
      >
        <CloseGlyph />
      </button>
    </div>
  );
}
