import { create } from "zustand";
import { runHealthCheckup, type HealthReport } from "@/bridge/tauri";

/**
 * 一次体检的结果。
 *
 * 为什么挂在 store 而不是页面里：体检结果说的是「这台机器现在的状态」，
 * 不随页面走。用户看完清单跳去清理页处理完再回来，期望看到的还是刚才那张单子
 * （并且能对比处理前后），而不是重新空转一遍扫描。页面只订阅、不持有。
 *
 * 不落盘：读数有保鲜期，隔一次启动还拿旧单子当现状，比没有更误导。
 */
interface HealthState {
  report: HealthReport | null;
  running: boolean;
  error: string | null;
  /** 上一次体检的时刻（毫秒），用来在页头报「多久之前查的」。 */
  ranAt: number | null;
  run: () => Promise<void>;
}

export const useHealthStore = create<HealthState>((set, get) => ({
  report: null,
  running: false,
  error: null,
  ranAt: null,
  run: async () => {
    // 连点两下不重复扫：第二次直接复用正在跑的那一趟。
    if (get().running) return;
    set({ running: true, error: null });
    try {
      const report = await runHealthCheckup();
      set({ report, running: false, ranAt: Date.now(), error: null });
    } catch (e) {
      // 失败保留上一份报告：清空会让人以为「机器突然没问题了」。
      set({ running: false, error: String(e) });
    }
  },
}));
