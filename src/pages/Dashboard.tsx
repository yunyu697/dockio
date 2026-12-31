import { useCallback, useEffect, useState } from "react";
import {
  Trash2,
  Database,
  ImageIcon,
  FolderX,
  HardDrive,
  MemoryStick,
  Cpu,
  RefreshCw,
  CircleCheck,
  History,
  AlertTriangle,
  Sparkles,
  Check,
  Activity,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { PageHeader } from "@/components/PageHeader";
import { ConfirmButton } from "@/components/ConfirmButton";
import {
  queryRecycleBin,
  emptyRecycleBin,
  recycleBinLast,
  querySearchIndex,
  rebuildSearchIndex,
  queryThumbnailCache,
  cleanupThumbnailCache,
  querySystemMetrics,
  queryTempFiles,
  scanTempFiles,
  formatBytes,
  RULE_TARGET_KEYS,
  cleanupPlanStats,
  cleanupLogList,
  cleanupLogSummary,
  cleanupPlanReceipts,
  cleanupSkipNarrowReceipts,
  diskGuardStatus,
  type CleanupLogEntry,
  type CleanupLogSummary,
  type PlanReceipt,
  type CleanupStats,
  type NarrowReceipt,
  type RecycleBinInfo,
  type RecycleBinLast,
  type EmptyBinResult,
  type SearchIndexInfo,
  type SystemMetrics,
  type TempFilesInfo,
  type ThumbnailCacheInfo,
  type DiskGuardStatus,
} from "@/bridge/tauri";
import { entrySourceText, entryStateText } from "@/lib/entryWord";
import { useEventsStore } from "@/stores/events.store";
import { useWindowVisible } from "@/hooks/useWindowVisible";

/** Ring gauge used by the disk card; stroke gradients are token colours only. */
function Donut({
  percent,
  label,
  sub,
}: {
  percent: number | null;
  label: string;
  sub: string;
}) {
  const size = 132;
  const stroke = 12;
  const radius = (size - stroke) / 2;
  const circumference = 2 * Math.PI * radius;
  const value = Math.max(0, Math.min(100, percent ?? 0));
  const dash = (value / 100) * circumference;

  return (
    <div className="relative shrink-0" style={{ width: size, height: size }}>
      <svg width={size} height={size} className="-rotate-90">
        <defs>
          <linearGradient id="donut-stroke" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0%" stopColor="#38bdf8" />
            <stop offset="100%" stopColor="#22d3ee" />
          </linearGradient>
        </defs>
        <circle
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          stroke="rgba(255,255,255,0.08)"
          strokeWidth={stroke}
        />
        <circle
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          stroke="url(#donut-stroke)"
          strokeWidth={stroke}
          strokeLinecap="round"
          strokeDasharray={`${dash} ${circumference}`}
          className="transition-all duration-500"
        />
      </svg>
      <div className="absolute inset-0 flex flex-col items-center justify-center">
        <span className="text-[26px] font-bold leading-8 text-primary">{label}</span>
        <span className="text-caption text-tertiary">{sub}</span>
      </div>
    </div>
  );
}

function CardHead({
  icon,
  title,
  tone = "blue",
  action,
}: {
  icon: React.ReactNode;
  title: string;
  tone?: string;
  action?: React.ReactNode;
}) {
  return (
    <div className="flex items-center gap-2.5">
      <div className={`tile tile-${tone} tile-sm`}>{icon}</div>
      <span className="text-callout font-medium text-primary">{title}</span>
      {action && <div className="ml-auto">{action}</div>}
    </div>
  );
}

export function Dashboard() {
  const { t, i18n } = useTranslation();
  const navigate = useNavigate();
  const events = useEventsStore((s) => s.events);
  const [bin, setBin] = useState<RecycleBinInfo | null>(null);
  const [binError, setBinError] = useState<string | null>(null);
  // 上次清空的结果：卡片上必须能回看，否则清空失败的那次只剩一句 toast。
  const [binLast, setBinLast] = useState<RecycleBinLast | null>(null);
  // 这一轮打算清哪几个盘：只记「被取消勾选」的卷，读数刷新后不会被顺手全选回来。
  const [binUnpicked, setBinUnpicked] = useState<string[]>([]);
  // 上一次清空的真实结果：哪几个盘清掉多少、哪几个盘没清成。
  const [binOutcome, setBinOutcome] = useState<EmptyBinResult | null>(null);
  const [index, setIndex] = useState<SearchIndexInfo | null>(null);
  const [thumb, setThumb] = useState<ThumbnailCacheInfo | null>(null);
  const [sys, setSys] = useState<SystemMetrics | null>(null);
  const [temp, setTemp] = useState<TempFilesInfo | null>(null);
  const [effect, setEffect] = useState<CleanupStats | null>(null);
  const [ledger, setLedger] = useState<CleanupLogSummary | null>(null);
  /**
   * 计划回执：首屏要能一眼看出「上次断了、补完了没有」。
   *
   * 台账汇总只说「一共清了多少钱」，说不出「其中有一轮是断在半路、后来补上的」。
   * 断与补这条链断在首屏，用户就得自己翻到计划页才知道昨晚到底收没收尾。
   */
  const [breakRows, setBreakRows] = useState<PlanReceipt[] | null>(null);
  // 水位守卫的战绩：本周动了几次、拦在最前面的是哪块盘、盘回没回到线上。
  const [guard, setGuard] = useState<DiskGuardStatus | null>(null);
  const [lastRun, setLastRun] = useState<CleanupLogEntry | null>(null);
  // 自动退回：换窄之后越换越宽的规则，后端自己退回来了没有。
  const [rollbacks, setRollbacks] = useState<NarrowReceipt[]>([]);
  const [busy, setBusy] = useState(false);
  const [indexBusy, setIndexBusy] = useState(false);
  const [thumbBusy, setThumbBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // 回收站单独走一条探针：后端按卷并行统计（单卷预算 15 秒、结果缓存五分钟、
  // 慢盘读数落盘六小时），冷启动那次耗时取决于最慢的那个卷，给它 20 秒；失败要
  // 落在卡片上并给「重新统计」，而不是只丢一条全局错误让卡片永远停在「加载中」。
  // 还有盘是旧读数（真机 E: 一次要三分钟）时，静默补问：后台线程跑完会更新缓存，
  // 补问把新数字取回来，用户不用自己盯着一个偏小的合计。
  const probeBin = useCallback(
    async (force = false, attempt = 0) => {
      setBinError(null);
      try {
        const info = await Promise.race([
          queryRecycleBin(force),
          new Promise<never>((_, reject) =>
            setTimeout(() => reject(new Error("probe-timeout")), 20000),
          ),
        ]);
        setBin(info);
        const newest = Math.max(
          info.measured_at,
          ...info.drives.map((d) => d.measured_at ?? 0),
        );
        const waiting =
          info.skipped.length > 0 ||
          info.drives.some((d) => newest - (d.measured_at ?? 0) > 120);
        if (waiting && attempt < 9) {
          setTimeout(() => void probeBin(false, attempt + 1), 20000);
        }
      } catch (e) {
        const message = String(e);
        setBinError(
          message.includes("probe-timeout") ? t("common.probeTimeout") : message,
        );
      }
    },
    [t],
  );

  /** 上次清空回收站的结果；台账读不到就当没有，不影响卡片其余部分。 */
  const loadBinLast = useCallback(async () => {
    try {
      setBinLast(await recycleBinLast());
    } catch {
      setBinLast(null);
    }
  }, []);

  const refresh = useCallback(async () => {
    setError(null);
    // Each probe fills its own card: one slow or failing query must not blank
    // the whole dashboard, and a probe that never answers must not leave the
    // card spinning forever.
    const probe = <T,>(task: Promise<T>, apply: (v: T) => void) =>
      Promise.race([
        task,
        new Promise<never>((_, reject) =>
          setTimeout(() => reject(new Error("probe-timeout")), 8000),
        ),
      ])
        .then(apply)
        .catch((e) => {
          const message = String(e);
          setError(
            message.includes("probe-timeout")
              ? t("common.probeTimeout")
              : message,
          );
        });
    await Promise.allSettled([
      probeBin(),
      loadBinLast(),
      probe(querySearchIndex(), setIndex),
      probe(queryThumbnailCache(), setThumb),
      probe(querySystemMetrics(), setSys),
    ]);
  }, [probeBin, loadBinLast, t]);

  useEffect(() => {
    refresh();
  }, [refresh]);

  // 清理成效读的是台账 + 计划：台账含手动清理，计划只用来算「下次什么时候跑」。
  // 纯内存加一个小 JSON，不碰盘，所以不受窗口可见性限制。
  useEffect(() => {
    let cancelled = false;
    cleanupLogSummary(7)
      .then((sum) => {
        if (!cancelled) setLedger(sum);
      })
      .catch(() => {});
    cleanupLogList(7)
      .then((rows) => {
        if (!cancelled) setLastRun(rows[0] ?? null);
      })
      .catch(() => {});
    cleanupPlanStats(7)
      .then((stats) => {
        if (!cancelled) setEffect(stats);
      })
      .catch(() => {});
    // 断点比窗口长：最近一次断在半路可能发生在 7 天之前，取 30 天才说得准。
    cleanupPlanReceipts(30)
      .then((rows) => {
        if (!cancelled) setBreakRows(rows);
      })
      .catch(() => {});
    // 自动退回的回执也在后端小 JSON 里：台账只记「清了什么」，说不出「规则退回去了」。
    cleanupSkipNarrowReceipts()
      .then((rows) => {
        if (!cancelled) setRollbacks(rows);
      })
      .catch(() => {});
    // 守卫的流水只活在后端（`disk-guard.json`），台账里读不出「为什么动」。
    diskGuardStatus()
      .then((next) => {
        if (!cancelled) setGuard(next);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  // Temp size is a heavy disk walk: seed from the cache first, then let a
  // TTL-gated refresh fill the card. 真机上 %TEMP% 17.2 万文件，走一遍要几分钟；
  // 窗口在托盘里或 `--autostart` 隐藏启动时用户什么都看不到，这时候不该走盘——
  // 只在窗口真的可见时补一次（后端还会按 30 分钟 TTL 再挡一层）。
  const visible = useWindowVisible();
  useEffect(() => {
    let cancelled = false;
    queryTempFiles()
      .then((cached) => {
        if (!cancelled && cached) setTemp(cached);
      })
      .catch(() => {});
    if (visible) {
      scanTempFiles(false)
        .then((info) => {
          if (!cancelled && info) setTemp(info);
        })
        .catch(() => {});
    }
    return () => {
      cancelled = true;
    };
  }, [visible]);

  const onEmpty = async () => {
    setBusy(true);
    // 结果条先清空：上一轮的「已释放 X」不能留在这轮的等待过程里。
    setBinOutcome(null);
    try {
      // 只清勾上的盘。E: 单独就有 19.7 GB，全清的代价不该由一个按钮替用户决定。
      const picked = (bin?.drives ?? [])
        .filter((drive) => !binUnpicked.includes(drive.root))
        .map((drive) => drive.root);
      const result = await emptyRecycleBin(picked);
      setBinOutcome(result);
      await refresh();
      // 刷新里的 loadBinLast 可能早于这次记账完成，清完再取一次。
      await loadBinLast();
    } catch (e) {
      setError(String(e));
      // 失败也记了账，卡片上的「上次清空」要立刻改口，别停在旧的成功记录上。
      await loadBinLast();
    } finally {
      setBusy(false);
    }
  };

  const onRebuildIndex = async () => {
    setIndexBusy(true);
    try {
      await rebuildSearchIndex("reindex");
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setIndexBusy(false);
    }
  };

  const onCleanupThumb = async () => {
    setThumbBusy(true);
    try {
      await cleanupThumbnailCache();
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setThumbBusy(false);
    }
  };

  const memUsed = sys ? Math.max(0, sys.mem_total_bytes - sys.mem_available_bytes) : 0;
  const memPct =
    sys && sys.mem_total_bytes > 0 ? Math.round((memUsed / sys.mem_total_bytes) * 100) : null;
  const diskUsed = sys ? Math.max(0, sys.disk_total_bytes - sys.disk_free_bytes) : 0;
  const diskPct =
    sys && sys.disk_total_bytes > 0 ? Math.round((diskUsed / sys.disk_total_bytes) * 100) : null;
  // CPU 低于 1% 不能四舍五入成 0%：桌面空闲常态就是 0.1–0.4%，显示 0% 会被读成
  // 「没采到」（真正的失败态是后端 -1.0 哨兵 → 显示 —）。两次 tick 差值也可能
  // 恰好落在 0.0，但「CPU 完全没用过」不是一个能声称的读数，所以 <1 一律说 <1%。
  const cpuLabel =
    sys && sys.cpu_percent >= 0
      ? sys.cpu_percent < 1
        ? "<1%"
        : `${Math.round(sys.cpu_percent)}%`
      : "—";
  // 同理：不足 1% 时点亮第一格，别让进度条空着冒充失败。
  const cpuFilled = (() => {
    if (sys === null || sys.cpu_percent < 0) return 0;
    return Math.max(1, Math.round((sys.cpu_percent / 100) * 24));
  })();
  const diskScope = t("dashboard.diskScope", { root: sys?.disk_root ?? "C:" });

  // 回收站卡片的三条推导：空、含旧读数、能不能点「马上清空」。
  // 空的时候那颗按钮是纯破坏性动作：点下去只往台账写一条「清空 0 项」。
  const binEmpty =
    bin !== null && bin.size_bytes === 0 && bin.item_count === 0 && bin.skipped.length === 0;
  const binNewest = bin
    ? Math.max(bin.measured_at, ...bin.drives.map((d) => d.measured_at ?? 0))
    : 0;
  const binMixed = bin !== null && binNewest - bin.measured_at > 120;
  // 这次要清哪几个盘：勾上的才算，一个都没勾或勾中的盘都是空的就别让按。
  const binPicked = (bin?.drives ?? []).filter((drive) => !binUnpicked.includes(drive.root));
  const binPickedItems = binPicked.reduce((sum, drive) => sum + Math.max(0, drive.item_count), 0);
  const binPickBlocked = !bin || binPicked.length === 0 || binPickedItems === 0;
  // 结果条的两类明细：没清成的卷（残留 / 被拦 / 超时…）与被丢掉的盘（不是本机固定盘）。
  // 后者以前在 resolve_roots 里被默默跳过，界面上什么都不说，看起来像「清过了」。
  const binBlockedDetail = (binOutcome?.drives ?? [])
    .filter((drive) => drive.outcome !== "cleared")
    .map((drive) => `${drive.root} ${drive.note}`)
    .join("；");
  const binRejectedDetail = (binOutcome?.rejected_drives ?? []).join(
    (i18n.language ?? "zh").startsWith("zh") ? "、" : ", ",
  );

  // 首屏这一句只认两件事：最近一次断在半路还剩几项（欠账）、以及补完过没有。
  // 欠账优先：还差着的时候说「已补完」是假话。
  const owed = (breakRows ?? [])
    .map((row) => ({
      left: row.last_break
        ? row.last_break.left.filter(
            (key) => !(row.last_break?.settled ?? []).includes(key),
          ).length
        : 0,
      at: row.last_break?.at ?? 0,
    }))
    .filter((row) => row.left > 0)
    .sort((a, b) => b.at - a.at);
  const breakNow = owed[0] ?? null;
  // 到点跑了、但有项没清到，连着好几轮：这是首屏必须说的一句话。
  // 计划页里那句「连着第 N 轮」只在用户主动翻进去时才看得见，而会漏的地方
  // 恰恰是「只开仪表盘」的人——他看到的还是「一切正常」。
  const blockedTodo = (breakRows ?? [])
    .filter((row) => row.blocked.rounds > 1)
    .map((row) => ({
      id: row.plan_id,
      name: row.plan_name || row.plan_id,
      rounds: row.blocked.rounds,
      items: row.blocked.admin.length + row.blocked.withheld.length,
    }))
    .sort((a, b) => b.rounds - a.rounds);
  const breakDone = (breakRows ?? []).some(
    (row) => (row.last_break?.settled?.length ?? 0) > 0,
  );

  return (
    <div>
      <PageHeader
        title={t("dashboard.title")}
        subtitle={t("dashboard.subtitle")}
        action={
          <button
            type="button"
            className="btn btn-secondary"
            onClick={() => navigate("/health")}
          >
            <Activity className="h-[15px] w-[15px]" strokeWidth={1.9} />
            {t("nav.health")}
          </button>
        }
      />

      {error && <div className="alert mb-4">{error}</div>}

      <div className="grid grid-cols-3 gap-4">
        {/* Disk */}
        <div className="card">
          <CardHead icon={<HardDrive className="h-4 w-4" />} title={t("dashboard.disk")} tone="blue" />
          <div className="mt-4 flex items-center gap-5">
            <Donut
          percent={diskPct}
          label={diskPct !== null ? `${diskPct}%` : "—"}
          sub={t("dashboard.used")}
        />
            <div className="min-w-0 flex-1">
              <div className="text-footnote text-secondary">{diskScope}</div>
              <div className="mt-1 text-subhead text-primary">
                {sys
                  ? `${formatBytes(diskUsed)} / ${formatBytes(sys.disk_total_bytes)}`
                  : t("common.loading")}
              </div>
              <div className="mt-3 h-1.5 w-full overflow-hidden rounded-pill bg-[color:var(--color-inset)]">
                <div
                  className="h-full rounded-pill bg-gradient-to-r from-[#38bdf8] to-[#22d3ee] transition-all duration-500"
                  style={{ width: `${diskPct ?? 0}%` }}
                />
              </div>
              <div className="mt-2 text-caption text-tertiary">
                {t("dashboard.available", { size: formatBytes(sys?.disk_free_bytes ?? 0) })}
              </div>
            </div>
          </div>
        </div>

        {/* Memory */}
        <div className="card">
          <CardHead
            icon={<MemoryStick className="h-4 w-4" />}
            title={t("dashboard.memory")}
            tone="teal"
          />
          <div className="mt-4">
            <div className="flex items-end justify-between">
              <div className="kpi-value">
                {sys ? formatBytes(memUsed) : "—"}
                <span className="ml-1 text-body font-normal text-tertiary">
                  / {sys ? formatBytes(sys.mem_total_bytes) : "—"}
                </span>
              </div>
              <span className="text-subhead text-primary">{memPct !== null ? `${memPct}%` : "—"}</span>
            </div>
            <div className="mt-3 h-1.5 w-full overflow-hidden rounded-pill bg-[color:var(--color-inset)]">
              <div
                className="h-full rounded-pill bg-gradient-to-r from-[#2dd4bf] to-[#22d3ee] transition-all duration-500"
                style={{ width: `${memPct ?? 0}%` }}
              />
            </div>
            <div className="mt-4 grid grid-cols-2 gap-3">
              <div>
                <div className="text-caption text-tertiary">{t("dashboard.used")}</div>
                <div className="mt-0.5 text-subhead text-primary">{formatBytes(memUsed)}</div>
              </div>
              <div>
                <div className="text-caption text-tertiary">{t("dashboard.availableLabel")}</div>
                <div className="mt-0.5 text-subhead text-primary">
                  {sys ? formatBytes(sys.mem_available_bytes) : "—"}
                </div>
              </div>
            </div>
          </div>
        </div>

        {/* CPU */}
        <div className="card">
          <CardHead icon={<Cpu className="h-4 w-4" />} title={t("dashboard.cpu")} tone="orange" />
          <div className="mt-4">
            <div className="flex items-end justify-between">
              <div className="kpi-value">{cpuLabel}</div>
              <span className="text-caption text-tertiary">{t("dashboard.cpuNow")}</span>
            </div>
            <div className="mt-3 flex gap-1">
              {Array.from({ length: 24 }).map((_, i) => {
                const filled = i < cpuFilled;
                return (
                  <span
                    key={i}
                    className={`h-6 flex-1 rounded-sm ${
                      filled
                        ? "bg-gradient-to-t from-[#3f7cf6] to-[#22d3ee]"
                        : "bg-[color:var(--color-inset)]"
                    }`}
                  />
                );
              })}
            </div>
            <div className="mt-4 flex items-center justify-between text-footnote text-secondary">
              <span>{t("dashboard.cpuHint")}</span>
              <button className="btn btn-ghost h-7 px-2 text-caption" onClick={refresh}>
                <RefreshCw className="h-3.5 w-3.5" />
                {t("common.retry")}
              </button>
            </div>
          </div>
        </div>
      </div>

      {/* 清理成效：计划到底省了多少、下次什么时候跑，一张卡回答 */}
      <div className="card mt-4">
        <CardHead
          icon={<Sparkles className="h-4 w-4" />}
          title={t("dashboard.cleanupEffect")}
          tone="green"
          action={
            <div className="flex items-center gap-1">
              <button
                className="btn btn-ghost h-8 px-3 text-callout"
                onClick={() => navigate("/tools", { state: { view: "cleanupLog" } })}
              >
                {t("dashboard.cleanupLedgerOpen")}
              </button>
              <button
                className="btn btn-ghost h-8 px-3 text-callout"
                onClick={() => navigate("/tools", { state: { view: "cleanupPlan" } })}
              >
                {t("dashboard.cleanupEffectOpen")}
              </button>
            </div>
          }
        />
        <div className="mt-4 grid grid-cols-4 gap-4">
          <div>
            <div className="text-footnote text-secondary">
              {t("dashboard.cleanupFreed", { days: ledger?.days ?? 7 })}
            </div>
            <div className="kpi-value mt-0.5">
              {ledger ? formatBytes(ledger.bytes) : "—"}
            </div>
          </div>
          <div>
            <div className="text-footnote text-secondary">
              {t("dashboard.cleanupRuns")}
            </div>
            <div className="text-subhead mt-1 text-primary">
              {ledger ? ledger.entries : "—"}
            </div>
            {ledger && (ledger.dry > 0 || ledger.skipped > 0) && (
              <div className="mt-1 text-caption text-tertiary">
                {t("dashboard.cleanupSkipped", {
                  gated: ledger.skipped,
                  dry: ledger.dry,
                })}
              </div>
            )}
            {ledger &&
              (ledger.plan_entries > 0 ||
                ledger.rule_entries > 0 ||
                ledger.manual_entries > 0) && (
              <div className="mt-1 text-caption text-tertiary">
                {t("dashboard.cleanupSplit", {
                  plan: ledger.plan_entries,
                  rule: ledger.rule_entries,
                  manual: ledger.manual_entries,
                })}
              </div>
            )}
          </div>
          <div>
            <div className="text-footnote text-secondary">
              {t("dashboard.cleanupNext")}
            </div>
            {effect?.next_run ? (
              <>
                <div className="text-subhead mt-1 truncate text-primary">
                  {effect.next_run.name}
                </div>
                <div className="mt-1 text-caption text-tertiary">
                  {t("dashboard.cleanupNextAt", {
                    time: new Date(
                      Date.now() + effect.next_run.in_minutes * 60_000,
                    ).toLocaleString(undefined, {
                      weekday: "short",
                      hour: "2-digit",
                      minute: "2-digit",
                    }),
                  })}
                </div>
              </>
            ) : (
              <div className="text-subhead mt-1 text-tertiary">
                {t("dashboard.cleanupNoPlan")}
              </div>
            )}
          </div>
          <div>
            <div className="text-footnote text-secondary">
              {t("dashboard.cleanupLast")}
            </div>
            <div className="text-subhead mt-1 text-primary">
              {lastRun ? formatBytes(lastRun.bytes) : t("dashboard.cleanupNever")}
            </div>
            {lastRun ? (
              <div className="mt-1 text-caption text-tertiary">
                {new Date(lastRun.at * 1000).toLocaleString()}
                {/*
                  来源与状态都问后端要（`@/lib/entryWord`）。这里原先是两分支：
                  计划走计划、其余全说「手动」——规则半夜自己清掉 3 GB，
                  仪表盘也写「手动」；失败还自己拿三个布尔重推一遍。
                */}
                {` · ${entrySourceText(lastRun, t)}`}
                {lastRun.state_key === "failed" ? ` · ${entryStateText(lastRun, t)}` : ""}
              </div>
            ) : null}
          </div>
        </div>
        {ledger && (ledger.plan_bytes > 0 || ledger.manual_bytes > 0) ? (
          <div className="mt-3 flex flex-wrap gap-x-5 gap-y-1 text-caption text-tertiary">
            <span>
              {t("tools.clSource_plan")} · {formatBytes(ledger.plan_bytes)}
              {ledger.topup_bytes > 0 &&
                ` （${t("dashboard.cleanupPlanTopup", {
                  n: ledger.topup_entries,
                  size: formatBytes(ledger.topup_bytes),
                })}）`}
            </span>
            <span>
              {t("tools.clSource_manual")} · {formatBytes(ledger.manual_bytes)}
            </span>
            {breakNow && (
              <button
                className="text-warning underline-offset-2 hover:underline"
                onClick={() => navigate("/tools", { state: { view: "cleanupPlan" } })}
                data-dashboard-break={breakNow.left}
              >
                {t("dashboard.cleanupBreakOwed", { left: breakNow.left })}
              </button>
            )}
            {blockedTodo.length > 0 && (
              <button
                className="text-warning underline-offset-2 hover:underline"
                data-dashboard-blocked={blockedTodo.length}
                data-dashboard-blocked-rounds={blockedTodo[0].rounds}
                onClick={() => navigate("/tools", { state: { view: "cleanupPlan" } })}
              >
                {t("dashboard.blockedTodo", {
                  name: blockedTodo[0].name,
                  n: blockedTodo[0].rounds,
                  items: blockedTodo[0].items,
                })}
                {blockedTodo.length > 1
                  ? ` ${t("dashboard.blockedTodoMore", { n: blockedTodo.length - 1 })}`
                  : ""}
              </button>
            )}
            {!breakNow && breakDone && (
              <span className="text-success" data-dashboard-break-settled>
                {t("dashboard.cleanupBreakDone")}
              </span>
            )}
            {rollbacks.length > 0 && (
              <button
                className="text-warning underline-offset-2 hover:underline"
                data-dashboard-narrow-rollback={rollbacks.length}
                onClick={() => navigate("/tools", { state: { view: "cleanupPlan" } })}
              >
                {t("dashboard.narrowRollback", { n: rollbacks.length })}
              </button>
            )}
            {guard && guard.report.fires > 0 && (
              <span data-dashboard-guard={guard.report.fires}>
                {t("dashboard.cleanupGuard", {
                  n: guard.report.fires,
                  size: formatBytes(guard.report.freed_bytes),
                })}
                {guard.report.tightest
                  ? ` · ${t("dashboard.cleanupGuardTight", {
                      root: guard.report.tightest.root,
                      free: formatBytes(guard.report.tightest.free_bytes),
                    })}`
                  : ""}
                {guard.report.empty >= 2
                  ? ` · ${t("dashboard.cleanupGuardEmpty", { n: guard.report.empty })}`
                  : ""}
                {guard.report.spell_secs >= 86400
                  ? ` · ${t("dashboard.cleanupGuardSpell", {
                      hours: Math.floor(guard.report.spell_secs / 3600),
                    })}`
                  : ""}
                {guard.report.settled ? (
                  <span className="ml-1 text-success">{t("dashboard.cleanupGuardSettled")}</span>
                ) : null}
              </span>
            )}
          </div>
        ) : null}
      </div>

      <div className="mt-4 grid grid-cols-2 gap-4">
        {/* Recycle bin */}
        <div className="card">
          <CardHead
            icon={<Trash2 className="h-4 w-4" />}
            title={t("dashboard.recycleBin")}
            tone="teal"
            action={
              <ConfirmButton
                label={
                  binPicked.length > 1
                    ? t("dashboard.emptyPicked", { count: binPicked.length })
                    : t("dashboard.emptyNow")
                }
                confirmLabel={
                  binPicked.length > 1
                    ? t("dashboard.emptyPickedConfirm", { count: binPicked.length })
                    : t("dashboard.emptyConfirm")
                }
                cancelLabel={t("rules.cancel")}
                onConfirm={onEmpty}
                disabled={busy || binEmpty || binPickBlocked}
              />
            }
          />
          <div className="mt-5 flex items-end justify-between gap-4">
            <div className="min-w-0">
              <div className="kpi-value">
                {bin ? formatBytes(bin.size_bytes) : "—"}
              </div>
              <div className="mt-1 text-footnote text-secondary">
                {binError
                  ? t("dashboard.binFailed")
                  : binEmpty
                    ? t("dashboard.binEmpty")
                    : bin
                      ? t("dashboard.binItems", { count: bin.item_count })
                      : t("dashboard.binMeasuring")}
              </div>
              {bin && !binEmpty && (
                <div className="mt-1 text-caption text-tertiary">
                  {t("dashboard.binMeasuredAt", {
                    time: new Date(bin.measured_at * 1000).toLocaleTimeString(
                      undefined,
                      { hour: "2-digit", minute: "2-digit" },
                    ),
                  })}
                </div>
              )}
              {binMixed && (
                <div className="mt-1 text-caption text-warning">
                  {t("dashboard.binMixedAt", {
                    time: new Date(binNewest * 1000).toLocaleTimeString(
                      undefined,
                      { hour: "2-digit", minute: "2-digit" },
                    ),
                  })}
                </div>
              )}
            </div>
            <div className="flex h-16 w-16 items-center justify-center rounded-xl bg-white/[0.04]">
              <Trash2 className="h-8 w-8 text-secondary" strokeWidth={1.4} />
            </div>
          </div>
          {/* 每盘明细 + 勾选：哪个盘占了多少、这次清不清它。默认全选（和「清空
              回收站」的直觉一致），但 E 盘单独 19.7 GB 时用户能一键把它摘出去。 */}
          {bin && bin.drives.length > 0 && (
            <div className="mt-4 space-y-1 border-t border-border pt-3 text-caption">
              {bin.drives.map((drive) => {
                // 慢盘（真机 E: 一次要三分钟）本轮等不到，显示的是上次读数：
                // 这一行要标出它自己的统计时刻，不能让用户以为是刚量的。
                const at = drive.measured_at ?? bin.measured_at;
                const newest = Math.max(
                  bin.measured_at,
                  ...bin.drives.map((d) => d.measured_at ?? 0),
                );
                const stale = newest - at > 120;
                const picked = !binUnpicked.includes(drive.root);
                const empty = drive.item_count === 0 && drive.size_bytes === 0;
                return (
                  <div
                    key={drive.root}
                    className={`flex items-center justify-between gap-3 ${
                      picked && !empty ? "text-secondary" : "text-tertiary"
                    }`}
                    data-bin-drive={drive.root}
                    data-bin-drive-picked={picked ? "1" : "0"}
                  >
                    <button
                      type="button"
                      role="checkbox"
                      aria-checked={picked}
                      aria-label={t("dashboard.binDrivePick", { root: drive.root })}
                      disabled={empty}
                      onClick={() =>
                        setBinUnpicked((prev) =>
                          picked
                            ? [...prev, drive.root]
                            : prev.filter((root) => root !== drive.root),
                        )
                      }
                      className="flex min-w-0 items-center gap-1.5 text-left disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <span
                        className={`flex h-4 w-4 shrink-0 items-center justify-center rounded-[4px] border transition-colors ${
                          picked && !empty
                            ? "border-accent bg-accent text-white"
                            : "border-border text-transparent"
                        }`}
                      >
                        <Check className="h-3 w-3" strokeWidth={3} />
                      </span>
                      <span>{drive.root}</span>
                    </button>
                    <span>
                      {formatBytes(drive.size_bytes)} ·{" "}
                      {t("dashboard.binDriveItems", { count: drive.item_count })}
                      {stale && (
                        <span className="ml-1.5">
                          {t("dashboard.binDriveStaleAt", {
                            time: new Date(at * 1000).toLocaleTimeString(
                              undefined,
                              { hour: "2-digit", minute: "2-digit" },
                            ),
                          })}
                        </span>
                      )}
                    </span>
                  </div>
                );
              })}
            </div>
          )}
          {/* 上一次清空的真实结果：清了多少、哪几个盘没清成。账要认清前清后的差，
              不能报「点了按钮就算清掉了」。 */}
          {binOutcome && (
            <div
              className={`mt-2 flex items-start gap-1.5 text-caption ${
                binOutcome.partial ? "text-warning" : "text-tertiary"
              }`}
              data-bin-outcome={binOutcome.partial ? "partial" : "ok"}
            >
              {binOutcome.partial ? (
                <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              ) : (
                <CircleCheck className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              )}
              <div className="min-w-0 flex-1">
                <div>
                  {binOutcome.partial
                    ? t("dashboard.binOutcomePartial", {
                        size: formatBytes(binOutcome.freed_bytes),
                        count: binOutcome.freed_items,
                      })
                    : t("dashboard.binOutcomeOk", {
                        size: formatBytes(binOutcome.freed_bytes),
                        count: binOutcome.freed_items,
                      })}
                </div>
                {binOutcome.partial && (binBlockedDetail || binRejectedDetail) && (
                  <div className="mt-0.5 break-words text-tertiary">
                    {binBlockedDetail && (
                      <div>
                        {t("dashboard.binBlockedHint", { detail: binBlockedDetail })}
                      </div>
                    )}
                    {binRejectedDetail && (
                      <div data-bin-rejected={binRejectedDetail}>
                        {t("dashboard.binRejected", { drives: binRejectedDetail })}
                      </div>
                    )}
                  </div>
                )}
              </div>
            </div>
          )}
          {bin && bin.skipped.length > 0 && (
            <div className="mt-2 flex items-start gap-1.5 text-caption text-warning">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              {t("dashboard.binSkipped", { drives: bin.skipped.join(" ") })}
            </div>
          )}
          {binError ? (
            <div className="mt-3 flex items-center gap-2 text-caption text-danger">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              <span className="min-w-0 flex-1 break-words">{binError}</span>
              <button
                className="btn btn-ghost h-7 shrink-0 px-2 text-caption"
                onClick={() => probeBin(true)}
              >
                <RefreshCw className="h-3.5 w-3.5" />
                {t("dashboard.binRecount")}
              </button>
            </div>
          ) : (
            <div className="mt-4 flex items-center gap-1.5 text-caption text-tertiary">
              <CircleCheck className="h-3.5 w-3.5" />
              {t("dashboard.binHint")}
            </div>
          )}
          {/* 上次清空：成功与失败都留在卡片上，别让回执只活那一条 toast。 */}
          {binLast && (
            <div
              className={`mt-1.5 flex items-center gap-1.5 text-caption ${
                binLast.ok ? "text-tertiary" : "text-warning"
              }`}
              data-bin-last={binLast.ok ? "ok" : "failed"}
              title={binLast.ok ? undefined : binLast.note}
            >
              {binLast.ok ? (
                <CircleCheck className="h-3.5 w-3.5 shrink-0" />
              ) : (
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              )}
              <span className="min-w-0 truncate">
                {binLast.ok
                  ? t("dashboard.binLastOk", {
                      time: new Date(binLast.at * 1000).toLocaleString(),
                      size: formatBytes(binLast.bytes),
                    })
                  : t("dashboard.binLastFailed", {
                      time: new Date(binLast.at * 1000).toLocaleString(),
                    })}
              </span>
            </div>
          )}
        </div>

        {/* Search index */}
        <div className="card">
          <CardHead
            icon={<Database className="h-4 w-4" />}
            title={t("dashboard.searchIndex")}
            tone="blue"
            action={
              <button
                className="btn btn-secondary h-8 px-3 text-callout"
                onClick={onRebuildIndex}
                disabled={indexBusy || !index}
              >
                <RefreshCw className={`h-3.5 w-3.5 ${indexBusy ? "animate-spin" : ""}`} />
                {t("dashboard.rebuild")}
              </button>
            }
          />
          <div className="mt-5 flex items-end justify-between gap-4">
            <div>
              <div className="text-footnote text-secondary">Windows.edb</div>
              <div className="kpi-value mt-0.5" data-index-size={index ? (index.edb_size_bytes === null ? "unreadable" : "ok") : undefined}>
                {index && index.edb_size_bytes !== null ? formatBytes(index.edb_size_bytes) : "—"}
              </div>
              {index && index.edb_size_bytes === null && (
                <div className="text-caption text-secondary" data-index-size-unreadable="">
                  {t("dashboard.indexSizeUnreadable")}
                </div>
              )}
            </div>
            <div className="rounded-lg border border-border px-3 py-2 text-right">
              <div className="text-caption text-tertiary">{t("dashboard.indexStatus")}</div>
              <div className="mt-0.5 inline-flex items-center gap-1.5 text-footnote text-success">
                <span className="h-1.5 w-1.5 rounded-full bg-success" />
                {index
                  ? t(`dashboard.status.${index.status}`, {
                      defaultValue: t("dashboard.status.Unknown"),
                    })
                  : t("common.loading")}
              </div>
            </div>
          </div>
          <div className="mt-4 grid grid-cols-2 gap-3 text-footnote">
            <div className="flex items-center gap-2 text-secondary">
              <Database className="h-3.5 w-3.5 text-tertiary" />
              {index ? t("dashboard.indexItems", { count: index.item_count }) : "—"}
            </div>
            <div className="flex items-center gap-2 text-secondary">
              <History className="h-3.5 w-3.5 text-tertiary" />
              {index && index.items_to_index > 0
                ? t("dashboard.indexPending", { count: index.items_to_index })
                : t("dashboard.indexClean")}
            </div>
          </div>
        </div>
      </div>

      <div className="mt-4 grid grid-cols-3 gap-4">
        {/* Thumbnail cache */}
        <div className="card">
          <CardHead
            icon={<ImageIcon className="h-4 w-4" />}
            title={t("dashboard.thumbnailCache")}
            tone="violet"
          />
          <div className="mt-4 kpi-value">{thumb ? formatBytes(thumb.size_bytes) : "—"}</div>
          <div className="mt-1 text-footnote text-secondary">
            {thumb ? `${thumb.file_count} ${t("common.items")}` : t("common.loading")}
          </div>
          <div className="mt-4 flex gap-2">
            <ConfirmButton
              label={t("dashboard.clearThumb")}
              confirmLabel={t("dashboard.clearConfirm")}
              cancelLabel={t("rules.cancel")}
              onConfirm={onCleanupThumb}
              className="btn-secondary"
              disabled={thumbBusy || !thumb}
            />
          </div>
        </div>

        {/* Temp files */}
        <div className="card">
          <CardHead
            icon={<FolderX className="h-4 w-4" />}
            title={t("dashboard.tempFiles")}
            tone="orange"
          />
          <div className="mt-4 kpi-value">{temp ? formatBytes(temp.size_bytes) : "—"}</div>
          <div className="mt-1 text-footnote text-secondary">
            {temp ? `${temp.file_count} ${t("common.items")}` : t("dashboard.tempScanning")}
          </div>
          {temp?.measured_at ? (
            <div className="mt-1 text-caption text-tertiary">
              {t("dashboard.tempScannedAt", {
                time: new Date(temp.measured_at * 1000).toLocaleTimeString(
                  undefined,
                  { hour: "2-digit", minute: "2-digit" },
                ),
              })}
            </div>
          ) : null}
          <div className="mt-4 text-caption text-tertiary">{t("dashboard.tempHint")}</div>
        </div>

        {/* Recent activity */}
        <div className="card flex flex-col">
          <CardHead
            icon={<History className="h-4 w-4" />}
            title={t("dashboard.recentActivity")}
            tone="green"
          />
          <div className="mt-3.5 space-y-2.5">
            {events.length === 0 ? (
              // 空态不充高：一行「还没有记录」+ 一行「什么会出现在这里」，
              // 剩下交给 card-foot 压到卡底，卡被别人拉高时也不见一片空。
              <div className="empty-panel" data-empty-panel="1">
                <span className="text-footnote text-tertiary">{t("dashboard.noActivity")}</span>
                <span className="text-caption text-tertiary">
                  {t("dashboard.noActivityHint")}
                </span>
              </div>
            ) : (
              events.slice(0, 4).map((ev, i) => {
                const key = RULE_TARGET_KEYS[ev.target] ?? ev.target;
                return (
                  <div key={`${ev.fired_at}-${i}`} className="flex items-start gap-2.5">
                    <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-success" />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-footnote text-primary">
                        {t(`rules.${key}`)}
                      </div>
                      <div className="text-caption text-tertiary">
                        {new Date(ev.fired_at).toLocaleString()}
                      </div>
                    </div>
                    <span className="shrink-0 text-caption text-secondary">
                      {ev.executed ? t("dashboard.firedAuto") : t("dashboard.firedNotify")}
                    </span>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
