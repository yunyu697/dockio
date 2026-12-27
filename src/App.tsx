import { lazy, Suspense, useEffect } from "react";
import { HashRouter, Routes, Route } from "react-router-dom";
import { sendNotification } from "@tauri-apps/plugin-notification";
import { enable as autostartEnable, disable as autostartDisable } from "@tauri-apps/plugin-autostart";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { Layout } from "@/components/Layout";
import { useAppStore } from "@/stores/app.store";
import { useEventsStore } from "@/stores/events.store";
import { onRuleFired, RULE_TARGET_KEYS } from "@/bridge/tauri";
import { keepWarm, primeMonitor } from "@/lib/monitorWarm";
import { useTranslation } from "react-i18next";
import i18n from "@/i18n";

// Route-level code splitting: each page is a separate chunk loaded on demand.
const Dashboard = lazy(() => import("@/pages/Dashboard").then((m) => ({ default: m.Dashboard })));
const Cleanup = lazy(() => import("@/pages/Cleanup").then((m) => ({ default: m.Cleanup })));
const Rules = lazy(() => import("@/pages/Rules").then((m) => ({ default: m.Rules })));
const Monitor = lazy(() => import("@/pages/Monitor").then((m) => ({ default: m.Monitor })));
const Tools = lazy(() => import("@/pages/Tools").then((m) => ({ default: m.Tools })));
const Settings = lazy(() => import("@/pages/Settings").then((m) => ({ default: m.Settings })));
const Health = lazy(() => import("@/pages/Health").then((m) => ({ default: m.Health })));

function applyTheme(theme: "dark" | "light" | "system") {
  const root = document.documentElement;
  const resolved =
    theme === "system"
      ? window.matchMedia("(prefers-color-scheme: light)").matches
        ? "light"
        : "dark"
      : theme;
  root.dataset.theme = resolved;
}

export default function App() {
  const { theme, locale, autostart, loaded } = useAppStore();
  const { t } = useTranslation();

  // Load persisted settings (preferences + rules) from the backend store once.
  useEffect(() => {
    void useAppStore.getState().hydrate();
  }, []);

  // 温度与风扇跟「有没有点开监控页」无关，硬件一直在，所以启动就读一份备着。
  // 延后一拍，先让首屏图出来，别让管道往返抢走启动那一帧。
  // 读完还要保温（keepWarm）：只在启动读一次的话，开机几分钟后再点监控页，首帧又是空的。
  useEffect(() => {
    const timer = window.setTimeout(() => {
      void primeMonitor();
    }, 200);
    const stopWarm = keepWarm();
    return () => {
      window.clearTimeout(timer);
      stopWarm();
    };
  }, []);

  // Keep OS autostart registration in sync with the persisted preference.
  useEffect(() => {
    if (!loaded) return;
    if (autostart) {
      void autostartEnable().catch(() => {});
    } else {
      void autostartDisable().catch(() => {});
    }
  }, [loaded, autostart]);

  useEffect(() => {
    applyTheme(theme);
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    const onChange = () => applyTheme(theme);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [theme]);

  useEffect(() => {
    i18n.changeLanguage(locale);
  }, [locale]);

  // Subscribe to scheduler rule-fired events: record in the event stream and
  // raise a system notification.
  useEffect(() => {
    let unlisten: UnlistenFn | undefined;
    onRuleFired((event) => {
      useEventsStore.getState().push(event);
      const key = RULE_TARGET_KEYS[event.target] ?? event.target;
      sendNotification({ title: t(`rules.${key}`), body: event.message });
    }).then((u) => {
      unlisten = u;
    });
    return () => unlisten?.();
  }, [t]);

  return (
    <HashRouter>
      <Suspense
        fallback={
          <div className="flex h-60 items-center justify-center text-body text-tertiary">
            {t("common.loading")}
          </div>
        }
      >
        <Routes>
          <Route element={<Layout />}>
            <Route index element={<Dashboard />} />
            <Route path="health" element={<Health />} />
            <Route path="cleanup" element={<Cleanup />} />
            <Route path="rules" element={<Rules />} />
            <Route path="monitor" element={<Monitor />} />
            <Route path="tools" element={<Tools />} />
            <Route path="settings" element={<Settings />} />
          </Route>
        </Routes>
      </Suspense>
    </HashRouter>
  );
}
