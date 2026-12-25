import { create } from "zustand";
import {
  cleanupTempFiles,
  cleanupThumbnailCache,
  emptyRecycleBin,
  formatBytes,
  onCleanupProgress,
  type CleanupProgress,
} from "@/bridge/tauri";

/**
 * 一次「一键清理」的运行态。
 *
 * 为什么放在 store 而不是页面里：清理本身不随页面走——用户按下按钮后切到工具页，
 * 后台照样在删文件。状态挂在组件上，组件一卸载就没了，切回来只会看到空闲态，
 * 让人以为「刚才那一下停了」。这里是模块级单例，页面只订阅、不持有。
 */
export type CleanupKey = CleanupProgress["target"];
export type CleanupStepStatus = "pending" | "running" | "done" | "failed";

export interface CleanupStep {
  key: CleanupKey;
  status: CleanupStepStatus;
  /** 这一项开始的时刻：剩余时间按「本项速率」推，不掺前面几项的耗时。 */
  startedAt: number | null;
  done: number;
  total: number;
  /** 后端报的当前落点（临时文件是正在清的目录，回收站是刚清完的盘）。 */
  label: string;
  freedBytes: number;
  error: string | null;
}

export interface CleanupReceipt {
  finishedAt: number;
  elapsedMs: number;
  /** i18n key + 参数：句子由界面按当前语言渲染，store 不存成品文案。 */
  noticeKey: string;
  noticeParams: Record<string, string | number>;
  failedKeys: CleanupKey[];
}

interface CleanupState {
  running: boolean;
  steps: CleanupStep[];
  startedAt: number | null;
  /** 上一次跑完的回执：切页回来仍要能看到「刚才清成了什么」。 */
  receipt: CleanupReceipt | null;
  start: (keys: CleanupKey[]) => Promise<void>;
  applyProgress: (progress: CleanupProgress) => void;
  clearReceipt: () => void;
}

function blankStep(key: CleanupKey): CleanupStep {
  return {
    key,
    status: "pending",
    startedAt: null,
    done: 0,
    total: 0,
    label: "",
    freedBytes: 0,
    error: null,
  };
}

export const useCleanupStore = create<CleanupState>((set, get) => ({
  running: false,
  steps: [],
  startedAt: null,
  receipt: null,

  clearReceipt: () => set({ receipt: null }),

  applyProgress: (progress) =>
    set((state) => {
      // 不在跑时收到的迟到事件一律丢掉：否则上一轮的尾巴会写进这一轮的进度条。
      if (!state.running) return state;
      const index = state.steps.findIndex(
        (step) => step.key === progress.target && step.status === "running",
      );
      if (index < 0) return state;
      const steps = state.steps.slice();
      steps[index] = {
        ...steps[index],
        done: progress.done,
        // 后端给 0 表示「这一项没有总量」，不要用 0 把已知的分母抹掉。
        total: progress.total > 0 ? progress.total : steps[index].total,
        label: progress.label || steps[index].label,
        freedBytes: progress.freed_bytes,
      };
      return { steps };
    }),

  start: async (keys) => {
    // 已经在跑就不再起第二趟：两个删除循环同时走同一批文件只会互相抢锁。
    if (get().running || keys.length === 0) return;

    const startedAt = Date.now();
    set({ running: true, startedAt, receipt: null, steps: keys.map(blankStep) });

    let locked = 0;
    let ruleSkipped = 0;
    let ruleBytes = 0;
    const failedKeys: CleanupKey[] = [];

    for (let index = 0; index < keys.length; index += 1) {
      const mark = (patch: Partial<CleanupStep>) =>
        set((state) => {
          const steps = state.steps.slice();
          steps[index] = { ...steps[index], ...patch };
          return { steps };
        });

      mark({ status: "running", startedAt: Date.now() });
      try {
        if (keys[index] === "recycleBin") {
          await emptyRecycleBin();
        } else if (keys[index] === "thumbnail") {
          await cleanupThumbnailCache();
        } else {
          const res = await cleanupTempFiles();
          locked += res.locked_count;
          ruleSkipped += res.skipped_rule;
          ruleBytes += res.skipped_rule_bytes;
        }
        mark({ status: "done" });
      } catch (e) {
        // 一项失败不拦后面几项：三项各走各的路径，盘被 HIPS 挡住不代表缓存也清不了。
        // 失败留给回执点名，不在这里弹窗打断整趟。
        failedKeys.push(keys[index]);
        mark({ status: "failed", error: String(e) });
      }
    }

    const finishedAt = Date.now();
    let notice: { key: string; params: Record<string, string | number> };
    if (failedKeys.length > 0) {
      notice = { key: "cleanup.partialFail", params: { count: failedKeys.length } };
    } else if (locked > 0) {
      notice = { key: "cleanup.tempPartial", params: { locked } };
    } else if (ruleSkipped > 0) {
      notice = {
        key: "cleanup.ruleSkipped",
        params: { count: ruleSkipped, size: formatBytes(ruleBytes) },
      };
    } else {
      notice = { key: "cleanup.done", params: {} };
    }

    set({
      running: false,
      receipt: {
        finishedAt,
        elapsedMs: finishedAt - startedAt,
        noticeKey: notice.key,
        noticeParams: notice.params,
        failedKeys,
      },
    });
  },
}));

let bound = false;

/** 进度事件全局只订阅一次：页面挂几次都不该多出几条监听。 */
export function bindCleanupProgress(): void {
  if (bound) return;
  bound = true;
  void onCleanupProgress((progress) => {
    useCleanupStore.getState().applyProgress(progress);
  }).catch(() => {
    // 事件通道起不来时把标志放回去，下次进页面还会再试。
    bound = false;
  });
}
