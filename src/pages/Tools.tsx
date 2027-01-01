import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import {
  Activity,
  ChevronDown,
  ChevronRight,
  ClipboardList,
  Clock3,
  Copy,
  Download,
  Globe,
  Hash,
  Lock,
  Monitor,
  MousePointerClick,
  RefreshCw,
  Rocket,
  Settings,
  Shield,
  Shuffle,

  Wrench,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { ConfirmButton } from "@/components/ConfirmButton";
import { ContextMenu, type ContextMenuItem } from "@/components/ContextMenu";
import { DeedCard } from "@/components/DeedCard";
import { HelpTip } from "@/components/HelpTip";
import { EndProcessConfirm } from "@/components/EndProcessConfirm";
import { TypedConfirmDialog } from "@/components/TypedConfirmDialog";
import { DiskUsageView } from "@/components/DiskUsageView";
import { LargeFilesView } from "@/components/LargeFilesView";
import { UninstallView } from "@/components/UninstallView";
import { WslView } from "@/components/WslView";
import { TrafficView } from "@/pages/TrafficView";
import { CleanupPlanView } from "@/components/CleanupPlanView";
import { CleanupLogView } from "@/components/CleanupLogView";
import { SystemJunkView } from "@/components/SystemJunkView";
import { DetailHeader } from "@/components/DetailHeader";
import { PageHeader } from "@/components/PageHeader";
import { Switch } from "@/components/Switch";
import { VirtualRows } from "@/components/VirtualRows";
import { useAppStore } from "@/stores/app.store";
import {
  deleteNamespaceIcon,
  queryNamespaceIcons,
  queryPolicyTweaks,
  applyPolicyTweak,
  queryStartupItems,
  queryStartupBootCosts,
  queryDeeds,
  removeStartupItem,
  setStartupEnabled,
  queryProcesses,
  queryServices,
  setServiceState,
  setServiceStartType,
  querySystemInfo,
  probeNetworkPort,
  queryNetworkAdapters,
  setNetworkAdapterEnabled,
  queryPortUsage,
  terminatePortOwner,
  terminateProcess,
  activatePowerScheme,
  setScheduledTaskEnabled,
  runScheduledTask,
  queryDiskVolumes,
  queryEnvVars,
  queryFonts,
  queryScheduledTasks,
  queryPowerSchemes,
  queryUserProfiles,
  queryInstalledUpdates,
  queryGraphicsAdapters,
  queryDiskDrives,
  queryMemoryModules,
  queryNetworkShares,
  queryFirewall,
  setFirewallScopeEnabled,
  queryMonitors,
  queryContextMenu,
  runNetworkDiagnostics,
  exportNetdiagReport,
  getBuildInfo,
  computeFileHash,
  findDuplicates,
  readClipboardText,
  writeClipboardText,
  listDirectory,
  applyRename,
  queryTrayToggles,
  setTrayToggle,
  trayMenuSnapshot,
  type TrayMenuSnapshot,
  type RenameOutcome,
  type NamespaceIcon,
  type PolicyTweak,
  type StartupItem,
  type StartupCost,
  type DeedLedger,
  type ProcessInfo,
  type ServiceInfo,
  type SystemInfo,
  type PortProbe,
  type AdapterInfo,
  type PortEntry,
  type VolumeInfo,
  type EnvVar,
  type FontEntry,
  type ScheduledTask,
  type PowerScheme,
  type UserProfile,
  type InstalledUpdate,
  type GraphicsAdapter,
  type DiskDrive,
  type MemoryModule,
  type NetworkShare,
  type MonitorInfo,
  type DiagnosticsReport,
  type NetdiagProbe,
  type ContextMenuEntry,
  type FileHashResult,
  type DuplicatesResult,
  type ClipboardText,
  type RenameEntry,
  type RenamePlan,
  type TrayItem,
  type FirewallSnapshot,
  type FirewallScope,
  type FirewallRule,
  type RepairOutcome,
} from "@/bridge/tauri";
import { formatBytes, relaunchElevated, runNetdiagRepair } from "@/bridge/tauri";
import { useLocation, useNavigate } from "react-router-dom";
import {
  buildDiagReport,
  diagVerdictKey,
  regressionLines,
  repairPlan,
  REPAIR_RISKY,
  slowdownOf,
  reportFileName,
  targetLabel,
  errorLabel,
} from "@/lib/diagReport";
import {
  HARDWARE_TABS,
  TOOL_GROUPS,
  gridToolsInGroup,
  groupOfView,
  toneForGroup,
  type ToolDetailView,
  type ToolEntry,
  type ToolGroup,
  type ToolView,
} from "@/lib/toolsCatalog";

const HARDWARE_LABELS: Record<string, string> = {
  systemInfo: "tools.systemInfo",
  disks: "tools.disks",
  diskDrives: "tools.diskDrives",
  memoryModules: "tools.memoryModules",
  graphics: "tools.graphics",
  monitors: "tools.monitors",
};

function sameClsid(a: string, b: string): boolean {
  return a.toLowerCase() === b.toLowerCase();
}

function scopeLabelKey(scope: string): string {
  switch (scope) {
    case "hklm":
      return "tools.nsScopeHklm";
    case "hklm_wow64":
      return "tools.nsScopeHklmWow64";
    default:
      return "tools.nsScopeHkcu";
  }
}

function splitName(name: string): { stem: string; ext: string } {
  const idx = name.lastIndexOf(".");
  if (idx <= 0) return { stem: name, ext: "" };
  return { stem: name.slice(0, idx), ext: name.slice(idx) };
}

function menuMountKey(mount: string): string {
  switch (mount) {
    case "allFiles":
      return "tools.menuMount.allFiles";
    case "directory":
      return "tools.menuMount.directory";
    case "background":
      return "tools.menuMount.background";
    case "folder":
      return "tools.menuMount.folder";
    case "drive":
      return "tools.menuMount.drive";
    default:
      return mount;
  }
}

function startupSourceKey(source: string): string {
  switch (source) {
    case "hkcu_run":
      return "tools.startSource.hkcuRun";
    case "hklm_run":
      return "tools.startSource.hklmRun";
    case "hklm_wow_run":
      return "tools.startSource.hklmWowRun";
    case "hkcu_startup":
      return "tools.startSource.hkcuStartup";
    case "hklm_startup":
      return "tools.startSource.hklmStartup";
    default:
      return "tools.startSource.other";
  }
}

/**
 * Tab strip shared by the six read-only hardware views. They used to be six
 * separate cards whose pages pointed at each other ("see X"), which made the
 * user walk back to the grid to compare two numbers.
 */
function HardwareTabs({
  current,
  onSelect,
}: {
  current: ToolView;
  onSelect: (view: ToolDetailView) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="mb-4 flex flex-wrap items-center gap-1.5" role="tablist">
      {HARDWARE_TABS.map((tab) => {
        const active = tab === current;
        return (
          <button
            key={tab}
            role="tab"
            aria-selected={active}
            onClick={() => onSelect(tab)}
            className={`btn btn-sm ${active ? "btn-secondary text-primary" : "btn-ghost text-secondary"}`}
          >
            {t(HARDWARE_LABELS[tab])}
          </button>
        );
      })}
    </div>
  );
}

type PortSortKey = "port" | "proto" | "addr" | "owner" | "state";
type PortSortState = { key: PortSortKey; dir: "asc" | "desc" };
type PortGroupSortKey = "count" | "listen" | "process";
type PortGroupSortState = { key: PortGroupSortKey; dir: "asc" | "desc" };

/**
 * One declaration per column width, read by the header, the row and the grouped
 * view alike. Fixed widths are the column's longest legal value plus its
 * padding; the two text columns split what is left by ratio, so slack lands to
 * the right of the last text column instead of punching a hole mid-table.
 */
/** 端口交还正常只要几秒；卡过这个时长就是留了个尾巴，值得在表头上说一句。 */
const PORT_STUCK_MS = 30000;
const PORT_COL_PORT = "w-[72px] shrink-0";
const PORT_COL_PROTO = "w-[52px] shrink-0";
const PORT_COL_STATE = "w-[84px] shrink-0";
const PORT_COL_ENDPOINT = "port-ep [flex:0.85_1_0%]";
const PORT_COL_OWNER = "min-w-0 [flex:1.15_1_0%]";
const PORT_COL_SAMPLE = "min-w-0 [flex:1.6_1_0%]";
/* 端口表一套几何：列宽看上面六条 PORT_COL_*，行高三件套只在这里定义一次。
   表头、连接行、进程分组头、分组行四处共用——它们是同一张表的四种行，
   各写一份 py/gap/px 的话，改行高就会漏改一处，表头和数据行错开 2px。 */
const PORT_ROW_BOX = "px-4 py-2 gap-3";

/** 计划任务列表的行高：虚拟滚动的步长，跳转定位也按它算偏移。 */
const TASK_ROW_H = 36;
/* IPv6 端点不套方括号，`2606:4700:4700::1111:443` 里分不清哪一段是端口——
   地址本身就用冒号分组，只靠最后一个冒号界分是人肉猜。IPv4 不加，加了反而不像地址。 */
function fmtAddr(addr: string, family: string) {
  if (!addr) return addr;
  if (family !== "IPv6" || addr.startsWith("[")) return addr;
  return `[${addr}]`;
}

/** Header cell that also carries the sort state (none / asc / desc). */
function SortHeader({
  label,
  className,
  sorting,
  hint,
  onClick,
}: {
  label: string;
  className: string;
  sorting: "asc" | "desc" | null;
  hint: string;
  onClick: () => void;
}) {
  return (
    <button type="button" className={className} onClick={onClick} title={hint} data-sort={sorting ?? ""}>
      <span className="truncate">{label}</span>
      <ChevronDown
        className={`h-3 w-3 shrink-0 ${sorting ? "" : "opacity-30"} ${
          sorting === "asc" ? "rotate-180" : ""
        }`}
      />
    </button>
  );
}

/**
 * 网格里的一张工具卡。分组视图和「最近用过」共用：两处只差一个次数徽标，
 * 卡片本体必须一致——同一张卡在两种排序下长得不一样，用户会以为是另一个入口。
 */
function ToolGridCard({
  entry,
  count,
  onOpen,
}: {
  entry: ToolEntry;
  /** 用过几次；只在「最近用过」里给，0 次不画徽标。 */
  count?: number;
  onOpen: (view: ToolDetailView) => void;
}) {
  const { t } = useTranslation();
  const Icon = entry.icon;
  return (
    <div className="relative h-full">
      <button
        type="button"
        onClick={() => onOpen(entry.view)}
        className="tool-card"
        style={{ width: "100%" }}
        data-tool={entry.view}
      >
        <div className={`tile tile-${toneForGroup(entry.group)}`}>
          <Icon className="h-[22px] w-[22px]" strokeWidth={2} />
        </div>
        <div className="min-w-0">
          <div className="line-clamp-2 text-[15px] font-semibold leading-5 text-primary">
            {t(`tools.${entry.key}`)}
          </div>
          {count ? (
            <div className="tool-card-count" data-tool-use={count}>
              {t("tools.usedTimes", { count })}
            </div>
          ) : null}
        </div>
      </button>
      <HelpTip
        className="absolute right-2 top-2 z-10"
        text={t(`tools.desc.${entry.key}`)}
      />
    </div>
  );
}

export function Tools() {
  const { t, i18n } = useTranslation();
  const location = useLocation();
  const navigate = useNavigate();
  const [view, setViewRaw] = useState<ToolView>(() => {
    const requested = (location.state as { view?: ToolDetailView } | null)?.view;
    return requested ?? "grid";
  });
  const toolUse = useAppStore((state) => state.toolUse);
  const bumpToolUse = useAppStore((state) => state.bumpToolUse);

  /**
   * 进详情统一走这里：网格点击、搜索跳转、深链、硬件页签切换都记一次使用，
   * 回网格不计。计数只喂「最近用过」排序，不参与任何判定，也不影响功能。
   */
  const setView = useCallback(
    (next: ToolView) => {
      if (next !== "grid") void bumpToolUse(next);
      setViewRaw(next);
    },
    [bumpToolUse],
  );

  // 分类筛选只作用于网格；进详情页再返回时保留用户选的那一类，不悄悄跳回「全部」。
  const [groupFilter, setGroupFilter] = useState<ToolGroup | "all">("all");
  const visibleGroups: readonly ToolGroup[] =
    groupFilter === "all" ? TOOL_GROUPS : [groupFilter];
  /** 网格排序：按分组（默认）或按使用次数。 */
  const [sortMode, setSortMode] = useState<"group" | "recent">("group");
  /** 按次数降序的工具清单；次数相同时保持目录顺序，排序结果才稳定。 */
  const recentTools = useMemo(() => {
    const all = TOOL_GROUPS.flatMap((group) => gridToolsInGroup(group));
    return all
      .map((entry, index) => ({ entry, index, count: toolUse[entry.view] ?? 0 }))
      .sort((a, b) => b.count - a.count || a.index - b.index);
  }, [toolUse]);
  const usedCount = recentTools.filter((row) => row.count > 0).length;

  // Top-bar search navigates here with a target view; follow later navigations
  // too, since the page stays mounted while already on /tools. The palette also
  // sends the hit's group: the grid filter follows it, so coming back from a
  // detail page lands on the same category the header badge just showed.
  useEffect(() => {
    const state = location.state as { view?: ToolDetailView; group?: ToolGroup } | null;
    if (state?.view) setView(state.view);
    if (state?.group) setGroupFilter(state.group);
  }, [location.state]);

  // 体检页的「在启动项里看」会带着镜像名过来。页面可能已经挂着（不是首次
  // 挂载），所以这里跟着 location.state 再收一次，接住第二次及以后的跳转。
  useEffect(() => {
    const focus = (location.state as { focus?: string } | null)?.focus;
    if (focus) setStartupFocus(focus);
  }, [location.state]);

  // 同一个入口也会从体检页的慢应用行过来：计划任务带 path，服务带镜像名，
  // 目标页分别是「计划任务」和「进程与服务 · 服务」。这三个 state 只在跳转时
  // 出现，页面自己切页签时不该被它们拽回去。
  useEffect(() => {
    const state = location.state as
      | { procTab?: "process" | "service"; focusPath?: string; focus?: string }
      | null;
    if (state?.procTab) setProcTab(state.procTab);
    if (state?.focusPath) setTaskFocusPath(state.focusPath);
    if (state?.procTab === "service" && state.focus) setSvcFocus(state.focus.toLowerCase());
  }, [location.state]);
  const [icons, setIcons] = useState<NamespaceIcon[]>([]);
  const [tweaks, setTweaks] = useState<PolicyTweak[]>([]);
  const [startupItems, setStartupItems] = useState<StartupItem[]>([]);
  const [startupPicked, setStartupPicked] = useState<StartupItem | null>(null);
  const [startupMsg, setStartupMsg] = useState<{
    ok: boolean;
    text: string;
    /** 可逆的那一类写操作留一个「撤销」：禁用/启用点错了要能一键回去。 */
    undo?: { id: string; enabled: boolean } | null;
  } | null>(null);
  const [startupTypographyBusy, setStartupTypographyBusy] = useState(false);
  const [startupRemoveOpen, setStartupRemoveOpen] = useState(false);
  /** 每个启动项在最近一次开机里的耗时；null = 还没取到或取不到。 */
  const [startupCosts, setStartupCosts] = useState<(StartupCost | null)[] | null>(null);
  /** 每条命令行解析出的镜像名（Rust 侧解析，前端只比较），与 `startupItems` 同序。 */
  const [startupImages, setStartupImages] = useState<(string | null)[] | null>(null);
  /** 体检页点了「在启动项里看」带过来的镜像名；启动项里没有它时要说清。 */
  const [startupFocus, setStartupFocus] = useState<string | null>(
    () => (location.state as { focus?: string } | null)?.focus ?? null,
  );
  /** 读不到耗时表且原因是要管理员权限（不是坏了）。 */
  const [startupCostBlocked, setStartupCostBlocked] = useState(false);
  const [startupOrder, setStartupOrder] = useState<"source" | "cost">("source");
  /** 处置回执：关掉的那几条，下次开机到底跑没跑。 */
  const [startupDeeds, setStartupDeeds] = useState<DeedLedger | null>(null);
  /** 回执默认只给一句总账，摊开才逐条看。 */
  const [startupDeedsOpen, setStartupDeedsOpen] = useState(false);
  /** 计划任务 / 服务各一份同形态回执，账按类取，不混在一起看。 */
  const [taskDeeds, setTaskDeeds] = useState<DeedLedger | null>(null);
  const [taskDeedsOpen, setTaskDeedsOpen] = useState(false);
  const [svcDeeds, setSvcDeeds] = useState<DeedLedger | null>(null);
  const [svcDeedsOpen, setSvcDeedsOpen] = useState(false);
  const [processes, setProcesses] = useState<ProcessInfo[]>([]);
  const [services, setServices] = useState<ServiceInfo[]>([]);
  const [procTab, setProcTab] = useState<"process" | "service">("process");
  const [systemInfo, setSystemInfo] = useState<SystemInfo | null>(null);
  const [volumes, setVolumes] = useState<VolumeInfo[]>([]);
  const [envVars, setEnvVars] = useState<EnvVar[]>([]);
  const [fonts, setFonts] = useState<FontEntry[]>([]);
  const [tasks, setTasks] = useState<ScheduledTask[]>([]);
  /** 体检页跳「计划任务」时带来的任务全路径：要在长列表里定位到那一行。 */
  const [taskFocusPath, setTaskFocusPath] = useState<string | null>(null);
  /** 体检页跳「服务」时带来的镜像名：服务行按后端算好的 image 比对。 */
  const [svcFocus, setSvcFocus] = useState<string | null>(null);
  const [powerSchemes, setPowerSchemes] = useState<PowerScheme[]>([]);
  const [profiles, setProfiles] = useState<UserProfile[]>([]);
  const [updates, setUpdates] = useState<InstalledUpdate[]>([]);
  const [graphicsAdapters, setGraphicsAdapters] = useState<GraphicsAdapter[]>([]);
  const [diskDrives, setDiskDrives] = useState<DiskDrive[]>([]);
  const [memoryModules, setMemoryModules] = useState<MemoryModule[]>([]);
  const [networkShares, setNetworkShares] = useState<NetworkShare[]>([]);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [netHost, setNetHost] = useState("");
  const [netPort, setNetPort] = useState("443");
  const [netProbe, setNetProbe] = useState<PortProbe | null>(null);
  const [netBusy, setNetBusy] = useState(false);
  const [netDiag, setNetDiag] = useState<DiagnosticsReport | null>(null);
  const [diagBusy, setDiagBusy] = useState(false);
  /** Rows whose full address list is unfolded. A dual-stack name answers with four
   *  addresses, and the single truncated line hides the one the user wants to copy. */
  const [diagOpen, setDiagOpen] = useState<string[]>([]);
  /** Previous run, kept purely for the comparison line; null on the first run. */
  const [diagPrev, setDiagPrev] = useState<DiagnosticsReport | null>(null);
  /** 诊断页交给网卡页的线索：只说「去看哪一类理由」，不替用户下结论。 */
  const [diagHandoff, setDiagHandoff] = useState<{ kind: "gateway" | "dns"; value: string } | null>(
    null,
  );
  /** The text just copied, so only that cell confirms it and only for a moment. */
  const [diagCopied, setDiagCopied] = useState<string | null>(null);
  /** 报告导出：保存到哪儿要说出来（报告会被拿去别处看），取消则保持沉默。 */
  const [diagSaved, setDiagSaved] = useState<string | null>(null);
  const [diagExportBusy, setDiagExportBusy] = useState(false);
  const [diagExportError, setDiagExportError] = useState<string | null>(null);
  /** 报告页脚要写版本号；取不到就退化成只有产品名，不编一个版本。 */
  const [diagVersion, setDiagVersion] = useState("");
  /** 修复动作：一条一行，执行结果就地留在这一行，不弹窗、不改页面结构。 */
  const [repairBusy, setRepairBusy] = useState<string | null>(null);
  const [repairOutcomes, setRepairOutcomes] = useState<Record<string, RepairOutcome>>({});
  const [repairError, setRepairError] = useState<string | null>(null);
  const [repairElevating, setRepairElevating] = useState(false);
  /** 执行成功会自动复检，这行文字就是「已经重新诊断过」的凭据。 */
  const [repairReran, setRepairReran] = useState(false);
  const [adapters, setAdapters] = useState<AdapterInfo[]>([]);
  const [adapterPicked, setAdapterPicked] = useState<AdapterInfo | null>(null);
  const [adapterBusy, setAdapterBusy] = useState(false);
  const [adapterMsg, setAdapterMsg] = useState<{ ok: boolean; text: string } | null>(null);
  // Set only for the disable of the last connection carrying traffic: that one
  // needs a typed word, not just a second click.
  const [adapterTypedOpen, setAdapterTypedOpen] = useState(false);
  const [netTab, setNetTab] = useState<"adapters" | "probe" | "ports">("adapters");
  const [adaptersBusy, setAdaptersBusy] = useState(false);
  const [portRows, setPortRows] = useState<PortEntry[]>([]);
  const [portsBusy, setPortsBusy] = useState(false);
  const [portsQuery, setPortsQuery] = useState("");
  const [portsFilter, setPortsFilter] = useState<"all" | "listen" | "established">("all");
  const [portsView, setPortsView] = useState<"port" | "process">("port");
  const [portsSort, setPortsSort] = useState<PortSortState | null>(null);
  const [portsGroupSort, setPortsGroupSort] = useState<PortGroupSortState | null>(null);
  const [portsPicked, setPortsPicked] = useState<PortEntry | null>(null);
  const [portsKillBusy, setPortsKillBusy] = useState(false);
  const [portsKillMsg, setPortsKillMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [procPicked, setProcPicked] = useState<ProcessInfo | null>(null);
  const [procBusy, setProcBusy] = useState(false);
  const [procMsg, setProcMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [svcPicked, setSvcPicked] = useState<ServiceInfo | null>(null);
  const [svcBusy, setSvcBusy] = useState(false);
  const [svcMsg, setSvcMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [fw, setFw] = useState<FirewallSnapshot | null>(null);
  const [fwTab, setFwTab] = useState<"scope" | "rule">("scope");
  const [fwPicked, setFwPicked] = useState<FirewallScope | null>(null);
  const [fwBusy, setFwBusy] = useState(false);
  const [fwMsg, setFwMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [fwFilter, setFwFilter] = useState("");
  const [powerPicked, setPowerPicked] = useState<PowerScheme | null>(null);
  const [powerBusy, setPowerBusy] = useState(false);
  const [powerMsg, setPowerMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [taskPicked, setTaskPicked] = useState<ScheduledTask | null>(null);
  const [taskBusy, setTaskBusy] = useState(false);
  const [taskMsg, setTaskMsg] = useState<{ ok: boolean; text: string } | null>(null);
  // Scroll container of the task list; the virtual window reads it. Declared at
  // the top level because the tools views branch with early returns.
  const taskListRef = useRef<HTMLDivElement | null>(null);
  const svcListRef = useRef<HTMLDivElement | null>(null);

  // 跳到计划任务页时要滚到那一行：列表是虚拟滚动，不滚就没有那一行可看，
  // 高亮写在屏幕外等于没高亮。
  useEffect(() => {
    if (view !== "tasks" || !taskFocusPath || tasks.length === 0) return;
    const idx = tasks.findIndex((task) => task.path === taskFocusPath);
    if (idx < 0) return;
    const list = taskListRef.current;
    if (!list) return;
    list.scrollTop = Math.max(0, idx * TASK_ROW_H - TASK_ROW_H * 2);
  }, [view, taskFocusPath, tasks]);
  const [menuEntries, setMenuEntries] = useState<ContextMenuEntry[]>([]);
  const [hashPath, setHashPath] = useState("");
  const [hashAlg, setHashAlg] = useState("sha256");
  const [hashResult, setHashResult] = useState<FileHashResult | null>(null);
  const [hashBusy, setHashBusy] = useState(false);
  const [hashCopied, setHashCopied] = useState(false);
  const [dupThreshold, setDupThreshold] = useState("1");
  const [dupResult, setDupResult] = useState<DuplicatesResult | null>(null);
  const [dupBusy, setDupBusy] = useState(false);
  const [clipCurrent, setClipCurrent] = useState<ClipboardText | null>(null);
  const [clipHistory, setClipHistory] = useState<string[]>([]);
  const [clipBusy, setClipBusy] = useState(false);
  const [clipRestored, setClipRestored] = useState<number | null>(null);
  const [renDir, setRenDir] = useState("");
  const [renEntries, setRenEntries] = useState<RenameEntry[]>([]);
  const [renBusy, setRenBusy] = useState(false);
  const [renMode, setRenMode] = useState<"replace" | "prefix" | "number">("prefix");
  const [renFind, setRenFind] = useState("");
  const [renReplace, setRenReplace] = useState("");
  const [renPrefix, setRenPrefix] = useState("");
  const [renStart, setRenStart] = useState("1");
  const [renDigits, setRenDigits] = useState("3");
  const [renConfirm, setRenConfirm] = useState(false);
  const [renExecBusy, setRenExecBusy] = useState(false);
  const [renOutcome, setRenOutcome] = useState<RenameOutcome | null>(null);
  const [trayItems, setTrayItems] = useState<TrayItem[]>([]);
  const [trayBusy, setTrayBusy] = useState(false);
  const [busyTray, setBusyTray] = useState<string | null>(null);
  // 托盘里那条「风扇方案」栏只有点开才看得见，这里放它的上一次构建读数。
  const [trayMenu, setTrayMenu] = useState<TrayMenuSnapshot | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busyClsid, setBusyClsid] = useState<string | null>(null);
  const [busyTweak, setBusyTweak] = useState<string | null>(null);
  /** 工具页各密集表的自绘右键菜单：状态提到页顶，条件分支里共用同一个宿主。 */
  const [rowMenu, setRowMenu] = useState<{
    x: number;
    y: number;
    title: string;
    items: ContextMenuItem[];
    testId: string;
  } | null>(null);
  /** 进程右键「结束进程」的风险确认：只有确实会丢内容的那类才在这里停一步。 */
  const [procMenuConfirm, setProcMenuConfirm] = useState<ProcessInfo | null>(null);

  useEffect(() => {
    setRowMenu(null);
  }, [view]);

  function openRowMenu(
    event: ReactMouseEvent,
    testId: string,
    title: string,
    items: ContextMenuItem[],
  ) {
    event.preventDefault();
    event.stopPropagation();
    setRowMenu({ x: event.clientX, y: event.clientY, title, items, testId });
  }

  function copyField(text: string) {
    if (!text) return;
    void writeClipboardText(text).catch((e) => setError(String(e)));
  }

  const rowMenuNode = rowMenu ? (
    <ContextMenu
      x={rowMenu.x}
      y={rowMenu.y}
      title={rowMenu.title}
      items={rowMenu.items}
      testId={rowMenu.testId}
      onClose={() => setRowMenu(null)}
    />
  ) : null;

  const [showSystem, setShowSystem] = useState(false);

  const blocklist = useAppStore((s) => s.settings?.blocked_namespace ?? []);
  const updateBlockedNamespace = useAppStore((s) => s.updateBlockedNamespace);

  async function load() {
    setLoading(true);
    setError(null);
    try {
      setIcons(await queryNamespaceIcons(blocklist));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadPolicy() {
    setLoading(true);
    setError(null);
    try {
      setTweaks(await queryPolicyTweaks());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadStartup() {
    setLoading(true);
    setError(null);
    try {
      const items = await queryStartupItems();
      setStartupItems(items);
      void loadStartupCosts(items);
      void loadStartupDeeds();
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  /**
   * 处置回执：把「关过谁」与「上次开机它跑没跑」对账。
   *
   * 与耗时表分开取：回执要读开机事件，同样可能被权限挡住。挡住的后果只是
   * 这一块不出结论（回到「等着看」），不能说成「已经省下了」。
   */
  async function loadStartupDeeds() {
    try {
      setStartupDeeds(await queryDeeds("startup"));
    } catch {
      setStartupDeeds(null);
    }
  }

  /** 计划任务回执：处置过的任务今天还是不是禁用。不碰开机表。 */
  async function loadTaskDeeds() {
    try {
      setTaskDeeds(await queryDeeds("task"));
    } catch {
      setTaskDeeds(null);
    }
  }

  /** 服务回执：处置过的服务启动类型今天还是不是那个档位。 */
  async function loadSvcDeeds() {
    try {
      setSvcDeeds(await queryDeeds("service"));
    } catch {
      setSvcDeeds(null);
    }
  }

  /**
   * 启动项的「开机账」：每个命令行在最近一次开机里花了多久。
   *
   * 与列表分开取：清单本身普通身份就能读全，耗时表要管理员权限。
   * 读不到不是列表失败，只是这一列空着——所以这里单独吞掉错误，
   * 只在 elevation_required 时留一个提权出口。
   */
  async function loadStartupCosts(items: StartupItem[]) {
    setStartupCostBlocked(false);
    try {
      const out = await queryStartupBootCosts(items.map((item) => item.command));
      setStartupCosts(out.costs);
      setStartupImages(out.images);
    } catch (e) {
      setStartupCosts(null);
      setStartupImages(null);
      setStartupCostBlocked(String(e).includes("elevation_required"));
    }
  }

  async function loadProcesses() {
    setLoading(true);
    setError(null);
    try {
      setProcesses(await queryProcesses());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadServices(): Promise<ServiceInfo[]> {
    setLoading(true);
    setError(null);
    try {
      const rows = await queryServices();
      setServices(rows);
      // 回执与清单分开取：清单失败不该连带回执也不出，反之亦然。
      void loadSvcDeeds();
      return rows;
    } catch (e) {
      setError(String(e));
      return [];
    } finally {
      setLoading(false);
    }
  }

  async function loadSystemInfo() {
    setLoading(true);
    setError(null);
    try {
      setSystemInfo(await querySystemInfo());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadVolumes() {
    setLoading(true);
    setError(null);
    try {
      setVolumes(await queryDiskVolumes());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadEnvVars() {
    setLoading(true);
    setError(null);
    try {
      setEnvVars(await queryEnvVars());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadFonts() {
    setLoading(true);
    setError(null);
    try {
      setFonts(await queryFonts());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadTasks() {
    setLoading(true);
    setError(null);
    try {
      setTasks(await queryScheduledTasks());
      void loadTaskDeeds();
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadPowerSchemes(): Promise<PowerScheme[]> {
    setLoading(true);
    setError(null);
    try {
      const list = await queryPowerSchemes();
      setPowerSchemes(list);
      return list;
    } catch (e) {
      setError(String(e));
      return [];
    } finally {
      setLoading(false);
    }
  }

  async function loadUserProfiles() {
    setLoading(true);
    setError(null);
    try {
      setProfiles(await queryUserProfiles());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadInstalledUpdates() {
    setLoading(true);
    setError(null);
    try {
      setUpdates(await queryInstalledUpdates());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadGraphicsAdapters() {
    setLoading(true);
    setError(null);
    try {
      setGraphicsAdapters(await queryGraphicsAdapters());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadDiskDrives() {
    setLoading(true);
    setError(null);
    try {
      setDiskDrives(await queryDiskDrives());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadMemoryModules() {
    setLoading(true);
    setError(null);
    try {
      setMemoryModules(await queryMemoryModules());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadNetworkShares() {
    setLoading(true);
    setError(null);
    try {
      setNetworkShares(await queryNetworkShares());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function loadMonitors() {
    setLoading(true);
    setError(null);
    try {
      setMonitors(await queryMonitors());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  /** One full connectivity pass. Targets run serially on the backend, so this is
   *  the slowest read-only action in the app — the button says so while it runs. */
  async function loadNetDiag() {
    setDiagBusy(true);
    setError(null);
    setDiagOpen([]);
    setDiagCopied(null);
    try {
      const run = await runNetworkDiagnostics();
      setNetDiag(run.report);
      setDiagPrev(run.previous);
    } catch (e) {
      setError(String(e));
    } finally {
      setDiagBusy(false);
    }
  }

  /**
   * 把这一轮存成 Markdown：报告要能离开这台机器（发给同事、贴进工单），
   * 所以不做「复制到剪贴板」那种半成品。取消对话框保持沉默——用户刚亲手点的取消。
   */
  async function exportDiagReport() {
    if (!netDiag) return;
    setDiagExportBusy(true);
    setDiagExportError(null);
    setDiagSaved(null);
    try {
      const contents = buildDiagReport({
        report: netDiag,
        previous: diagPrev,
        appVersion: diagVersion,
        t,
      });
      const saved = await exportNetdiagReport({
        fileName: reportFileName(netDiag.checked_at_ms),
        title: t("tools.netdiagReportSaveTitle"),
        contents,
      });
      setDiagSaved(saved);
    } catch (e) {
      setDiagExportError(String(e));
    } finally {
      setDiagExportBusy(false);
    }
  }

  /**
   * 执行一条修复动作。只有 `ok` 才自动复检：失败时重跑一遍诊断只会让页面多一次抖动，
   * 却看不出来到底改没改成。需要管理员时把 `needs_admin` 原样留在行里，交给提权入口。
   */
  async function repairAction(id: string) {
    setRepairBusy(id);
    setRepairError(null);
    setRepairReran(false);
    try {
      const outcome = await runNetdiagRepair(id);
      setRepairOutcomes((prev) => ({ ...prev, [id]: outcome }));
      if (outcome.status === "ok") {
        await loadNetDiag();
        setRepairReran(true);
      }
    } catch (e) {
      setRepairError(String(e));
    } finally {
      setRepairBusy(null);
    }
  }

  /** 提权重启：修复动作全都要管理员，UAC 只能由用户点。 */
  async function elevateForRepair() {
    setRepairElevating(true);
    setRepairError(null);
    try {
      await relaunchElevated();
    } catch (e) {
      setRepairError(String(e));
    } finally {
      setRepairElevating(false);
    }
  }

  /** Copy through the backend so it works the same in the webview as on the page. */
  async function copyDiagText(text: string) {    try {
      await writeClipboardText(text);
      setDiagCopied(text);
      window.setTimeout(() => setDiagCopied((cur) => (cur === text ? null : cur)), 1200);
    } catch (e) {
      setError(String(e));
    }
  }

  async function runNetworkProbe() {
    const port = Number.parseInt(netPort, 10);
    if (!netHost.trim() || Number.isNaN(port) || port < 1 || port > 65535) {
      setError(t("tools.netInvalid"));
      return;
    }
    setNetBusy(true);
    setError(null);
    try {
      setNetProbe(await probeNetworkPort(netHost.trim(), port));
    } catch (e) {
      setError(String(e));
    } finally {
      setNetBusy(false);
    }
  }

  async function loadAdapters() {
    setAdaptersBusy(true);
    setError(null);
    try {
      const list = await queryNetworkAdapters();
      setAdapters(list);
      return list;
    } catch (e) {
      setError(String(e));
      return null;
    } finally {
      setAdaptersBusy(false);
    }
  }

  async function loadPorts() {
    setPortsBusy(true);
    setError(null);
    try {
      setPortRows(await queryPortUsage());
    } catch (e) {
      setError(String(e));
    } finally {
      setPortsBusy(false);
    }
  }

  /** asc -> desc -> backend order, so the third click always gives you back
   *  the default "listeners first, smallest port first" reading. */
  function sortPorts(key: PortSortKey) {
    setPortsSort((cur) =>
      cur?.key !== key ? { key, dir: "asc" } : cur.dir === "asc" ? { key, dir: "desc" } : null
    );
  }

  function sortPortGroups(key: PortGroupSortKey) {
    setPortsGroupSort((cur) =>
      cur?.key !== key ? { key, dir: "asc" } : cur.dir === "asc" ? { key, dir: "desc" } : null
    );
  }

  /** 后端给的类别键 → 一句话里的名词。键只可能来自 core::risky 的五个值，
   *  兜底 other 是为了「万一哪天新增一类而这边没跟上」也不把键名端给用户。 */
  function riskyKindLabel(kind: string) {
    const known = ["browser", "editor", "office", "creative", "media"];
    return t(`tools.riskyKind.${known.includes(kind) ? kind : "other"}`);
  }

  async function killPickedOwner() {
    if (!portsPicked) return;
    setPortsKillBusy(true);
    setPortsKillMsg(null);
    try {
      const out = await terminatePortOwner(portsPicked.pid, portsPicked.process);
      // 「请求发了但没退」不是失败，也不是成功：它有自己的那句话，三个入口同一句。
      const stillRunning = out.state !== "gone";
      setPortsKillMsg(
        stillRunning
          ? {
              ok: false,
              text: t("tools.endStillRunning", {
                process: out.process,
                pid: out.pid,
                seconds: (out.waited_ms / 1000).toFixed(1),
              }),
            }
          : {
              ok: true,
              text:
                (out.settled
                  ? t("tools.portsKilled", {
                      process: out.process,
                      pid: out.pid,
                      freed: Math.max(0, out.ports_before - out.ports_after),
                      seconds: (out.release_waited_ms / 1000).toFixed(1),
                    })
                  : t("tools.portsReleasedPartial", {
                      process: out.process,
                      pid: out.pid,
                      freed: Math.max(0, out.ports_before - out.ports_after),
                      left: out.ports_after,
                      seconds: (out.release_waited_ms / 1000).toFixed(1),
                    })) +
                (out.risky
                  ? t("tools.riskyKilledFor", { kind: riskyKindLabel(out.risky_kind) })
                  : ""),
            },
      );
      if (!stillRunning) setPortsPicked(null);
      await loadPorts();
    } catch (e) {
      setPortsKillMsg({ ok: false, text: t("tools.portsKillFailed", { reason: String(e) }) });
    } finally {
      setPortsKillBusy(false);
    }
  }

  async function killProcess(proc: ProcessInfo) {
    setProcBusy(true);
    setProcMsg(null);
    setProcMenuConfirm(null);
    try {
      const out = await terminateProcess(proc.pid, proc.name);
      const stillRunning = out.state !== "gone";
      setProcMsg(
        stillRunning
          ? {
              ok: false,
              text: t("tools.endStillRunning", {
                process: out.process,
                pid: out.pid,
                seconds: (out.waited_ms / 1000).toFixed(1),
              }),
            }
          : {
              ok: true,
              text:
                t("tools.procKilled", { process: out.process, pid: out.pid }) +
                (out.risky
                  ? t("tools.riskyKilledFor", { kind: riskyKindLabel(out.risky_kind) })
                  : ""),
            },
      );
      if (!stillRunning) setProcPicked((prev) => (prev?.pid === proc.pid ? null : prev));
      await loadProcesses();
    } catch (e) {
      setProcMsg({ ok: false, text: t("tools.procKillFailed", { reason: String(e) }) });
    } finally {
      setProcBusy(false);
    }
  }

  async function killPickedProcess() {
    if (!procPicked) return;
    await killProcess(procPicked);
  }

  /** Refusal codes the backend can return, each with a sentence of its own.
   *  Anything else falls back to the generic failure line plus Windows' words. */
  const SVC_FAIL_CODES = [
    "critical",
    "disabled",
    "denied",
    "not_found",
    "same_state",
    "busy",
    "driver",
    "bad_kind",
    "marked_for_delete",
    "failed",
  ] as const;

  function svcFailureText(e: unknown): string {
    const fail = e as { code?: unknown; detail?: unknown } | null;
    const code = typeof fail?.code === "string" ? fail.code : "";
    const detail = typeof fail?.detail === "string" ? fail.detail.trim() : "";
    const known = (SVC_FAIL_CODES as readonly string[]).includes(code);
    const base = t(known ? `tools.svcFail.${code}` : "tools.svcFail.failed");
    return detail ? `${base}（${detail}）` : base;
  }

  /** 改启动类型被拒的说法：同一批错误码，说的是档位不是运行状态。 */
  function svcStartFailureText(e: unknown): string {
    const fail = e as { code?: unknown; detail?: unknown } | null;
    const code = typeof fail?.code === "string" ? fail.code : "";
    const detail = typeof fail?.detail === "string" ? fail.detail.trim() : "";
    const known = (SVC_FAIL_CODES as readonly string[]).includes(code);
    const base = t(known ? `tools.svcStartFail.${code}` : "tools.svcStartFail.failed");
    return detail ? `${base}（${detail}）` : base;
  }

  async function setPickedServiceState(running: boolean) {
    if (!svcPicked) return;
    setSvcBusy(true);
    setSvcMsg(null);
    try {
      const out = await setServiceState(svcPicked.name, running);
      const label = out.display_name || out.name;
      setSvcMsg(
        out.applied
          ? {
              ok: true,
              text: t(running ? "tools.svcStarted" : "tools.svcStopped", {
                name: label,
                seconds: (out.waited_ms / 1000).toFixed(1),
              }),
            }
          : {
              ok: false,
              text: t("tools.svcNotSettled", {
                name: label,
                state: t(`tools.svcState.${out.state_after}`),
              }),
            },
      );
      // Re-point the bar at the freshly read row, so the next click acts on the
      // state the machine is actually in.
      const list = await loadServices();
      setSvcPicked(list.find((x) => x.name === out.name) ?? null);
    } catch (e) {
      setSvcMsg({ ok: false, text: t("tools.svcSetFailed", { reason: svcFailureText(e) }) });
    } finally {
      setSvcBusy(false);
    }
  }

  /**
   * 服务行内开关：管的是「下次开机还起不起」，与选中条的启停是两件事。
   *
   * 恢复时按账上记的原档位回退；没有账就退回「手动」——不默认恢复成「自动」，
   * 那等于替用户多开一个自启。
   */
  async function applyServiceStartType(svc: ServiceInfo, restore: boolean) {
    setSvcBusy(true);
    setSvcMsg(null);
    const remembered = svcDeeds?.receipts.find((d) => d.id === svc.name.toLowerCase())?.from;
    const target: "auto" | "demand" | "disabled" = !restore
      ? "disabled"
      : remembered === "auto"
        ? "auto"
        : "demand";
    try {
      const out = await setServiceStartType(svc.name, target);
      const label = out.display_name || out.name;
      setSvcMsg(
        out.applied
          ? {
              ok: true,
              text: t("tools.svcStartDone", {
                name: label,
                type: t(`tools.svcStart.${out.after}`),
              }),
            }
          : {
              ok: false,
              text: t("tools.svcStartNotSettled", {
                name: label,
                type: t(`tools.svcStart.${out.after}`),
              }),
            },
      );
      // 档位变了，行与原值都要重读：同一条服务下一笔账要记的是新档位。
      // 同样不因为点了行内开关就把这一行选进「现在这一次」的选中条。
      const list = await loadServices();
      setSvcPicked((prev) =>
        prev && prev.name === out.name ? list.find((x) => x.name === out.name) ?? null : prev,
      );
    } catch (e) {
      // 改写启动类型的拒绝理由和「停服务」不是一套：关键服务在这里的意思是
      // 「档位只许升」，不是「停下会让设备失效」，所以用自己那份词典。
      setSvcMsg({ ok: false, text: t("tools.svcStartFailed", { reason: svcStartFailureText(e) }) });
    } finally {
      setSvcBusy(false);
    }
  }

  async function loadFirewall(): Promise<FirewallSnapshot | null> {
    setLoading(true);
    setError(null);
    try {
      const snapshot = await queryFirewall();
      setFw(snapshot);
      return snapshot;
    } catch (e) {
      setError(String(e));
      return null;
    } finally {
      setLoading(false);
    }
  }

  /** Refusal codes the firewall write can return, each with its own sentence. */
  const FW_FAIL_CODES = ["denied", "not_found", "same_state", "failed"] as const;

  function fwFailureText(e: unknown): string {
    const fail = e as { code?: unknown; detail?: unknown } | null;
    const code = typeof fail?.code === "string" ? fail.code : "";
    const detail = typeof fail?.detail === "string" ? fail.detail.trim() : "";
    const known = (FW_FAIL_CODES as readonly string[]).includes(code);
    const base = t(known ? `tools.fwFail.${code}` : "tools.fwFail.failed");
    return detail ? `${base}（${detail}）` : base;
  }

  /** Turn a whole scope on or off. The bar re-points at the re-read scope, so the
   *  next click acts on the state the machine is actually in. */
  async function setPickedScopeEnabled(enabled: boolean) {
    if (!fwPicked) return;
    setFwBusy(true);
    setFwMsg(null);
    const label = fwPicked.label || t("tools.fwNoProgram");
    try {
      const out = await setFirewallScopeEnabled(fwPicked.id, enabled);
      setFwMsg(
        out.applied
          ? {
              ok: true,
              text: t(enabled ? "tools.fwScopeEnabled" : "tools.fwScopeDisabled", {
                label: out.label || label,
                count: out.rules_changed,
                seconds: (out.waited_ms / 1000).toFixed(1),
              }),
            }
          : {
              ok: false,
              text: t("tools.fwNotSettled", {
                label: out.label || label,
                enabled: out.enabled_after,
                total: out.rules_total,
              }),
            },
      );
      const snapshot = await loadFirewall();
      setFwPicked(snapshot?.scopes.find((s) => s.id === out.scope) ?? null);
    } catch (e) {
      setFwMsg({ ok: false, text: t("tools.fwSetFailed", { reason: fwFailureText(e) }) });
    } finally {
      setFwBusy(false);
    }
  }

  /** Refusal codes the connection write can return, each with its own sentence. */
  const ADAPTER_FAIL_CODES = ["denied", "not_found", "same_state", "failed"] as const;

  function adapterFailureText(e: unknown): string {
    const fail = e as { code?: unknown; detail?: unknown } | null;
    const code = typeof fail?.code === "string" ? fail.code : "";
    const detail = typeof fail?.detail === "string" ? fail.detail.trim() : "";
    const known = (ADAPTER_FAIL_CODES as readonly string[]).includes(code);
    const base = t(known ? `tools.adapterFail.${code}` : "tools.adapterFail.failed");
    return detail ? `${base}（${detail}）` : base;
  }

  /** Enable or disable one connection. The bar re-points at the re-read row, so
   *  the next click acts on the state the machine is actually in. */
  async function setPickedAdapterEnabled(enabled: boolean) {
    if (!adapterPicked) return;
    setAdapterBusy(true);
    setAdapterMsg(null);
    const name = adapterPicked.name;
    try {
      const out = await setNetworkAdapterEnabled(adapterPicked.guid, enabled);
      setAdapterMsg(
        out.applied
          ? {
              ok: true,
              text: t(enabled ? "tools.adapterEnabledMsg" : "tools.adapterDisabledMsg", {
                name: out.name || name,
                seconds: (out.waited_ms / 1000).toFixed(1),
                admin: t(`tools.adapterAdmin.${out.admin_after}`),
              }),
            }
          : {
              ok: false,
              text: t("tools.adapterNotSettled", {
                name: out.name || name,
                admin: t(`tools.adapterAdmin.${out.admin_after}`),
              }),
            },
      );
      const list = await loadAdapters();
      const guid = adapterPicked.guid;
      setAdapterPicked(list?.find((a) => a.guid === guid) ?? null);
    } catch (e) {
      setAdapterMsg({
        ok: false,
        text: t("tools.adapterSetFailed", { reason: adapterFailureText(e) }),
      });
    } finally {
      setAdapterBusy(false);
    }
  }

  async function activateScheme(scheme: PowerScheme) {
    setPowerBusy(true);
    setPowerMsg(null);
    try {
      const out = await activatePowerScheme(scheme.guid);
      setPowerMsg(
        out.applied
          ? { ok: true, text: t("tools.powerActivated", { name: out.name }) }
          : { ok: false, text: t("tools.powerActivateNoChange") },
      );
      // The row on screen is the old snapshot: re-point it at the re-read one so
      // the bar never offers to activate a plan that is already active.
      const list = await loadPowerSchemes();
      setPowerPicked(list.find((x) => x.guid === out.guid) ?? null);
    } catch (e) {
      setPowerMsg({ ok: false, text: t("tools.powerActivateFailed", { reason: String(e) }) });
    } finally {
      setPowerBusy(false);
    }
  }

  async function activatePickedScheme() {
    if (!powerPicked) return;
    await activateScheme(powerPicked);
  }

  /** Refusal codes a task write can return, each with a sentence of its own. */
  const TASK_FAIL_CODES = ["denied", "not_found", "invalid_path", "disabled", "failed"] as const;

  function taskFailureText(e: unknown): string {
    const fail = e as { code?: unknown; detail?: unknown } | null;
    const code = typeof fail?.code === "string" ? fail.code : "";
    const detail = typeof fail?.detail === "string" ? fail.detail.trim() : "";
    const known = (TASK_FAIL_CODES as readonly string[]).includes(code);
    const base = t(known ? `tools.taskFail.${code}` : "tools.taskFail.failed");
    return detail ? `${base}（${detail}）` : base;
  }

  /** Re-point the bar at the freshly read row, so the next click acts on the
   *  state the scheduler is actually in. */
  async function refreshTaskPicked(path: string) {
    const list = await queryScheduledTasks();
    setTasks(list);
    setTaskPicked(list.find((x) => x.path.toLowerCase() === path.toLowerCase()) ?? null);
    // 处置刚落账，回执跟着变（多一笔「仍保持禁用」或被标成已撤销）。
    void loadTaskDeeds();
    return list;
  }

  async function setPickedTaskEnabled(enabled: boolean) {
    if (!taskPicked) return;
    setTaskBusy(true);
    setTaskMsg(null);
    try {
      const out = await setScheduledTaskEnabled(taskPicked.path, enabled);
      setTaskMsg(
        out.applied
          ? {
              ok: true,
              text: t(enabled ? "tools.taskEnabledDone" : "tools.taskDisabledDone", {
                name: taskPicked.name,
              }),
            }
          : {
              ok: false,
              text: t("tools.taskNotSettled", {
                name: taskPicked.name,
                state: t(`tools.taskState.${out.state_after}`),
              }),
            },
      );
      await refreshTaskPicked(out.path);
    } catch (e) {
      setTaskMsg({ ok: false, text: t("tools.taskWriteFailed", { reason: taskFailureText(e) }) });
    } finally {
      setTaskBusy(false);
    }
  }

  /**
   * 行内开关：禁用/启用一条计划任务。
   *
   * 与选中条那套的分工同启动项：这里可逆、不弹确认，写完在回执里认账；
   * 要看清它归谁所有、会不会在你不注意时跑起来，走选中条。
   */
  async function applyTaskEnabled(task: ScheduledTask, enabled: boolean) {
    setTaskBusy(true);
    setTaskMsg(null);
    try {
      const out = await setScheduledTaskEnabled(task.path, enabled);
      setTaskMsg(
        out.applied
          ? {
              ok: true,
              text: t(enabled ? "tools.taskEnabledDone" : "tools.taskDisabledDone", {
                name: task.name,
              }),
            }
          : {
              ok: false,
              text: t("tools.taskNotSettled", {
                name: task.name,
                state: t(`tools.taskState.${out.state_after}`),
              }),
            },
      );
      // 行内开关只改「下次还起不起」，不顺手把这一行选进「现在这一次」的选中条：
      // 用户没说要停它。原本就选中的，跟着刷新读数即可。
      const list = await queryScheduledTasks();
      setTasks(list);
      setTaskPicked((prev) =>
        prev && prev.path.toLowerCase() === out.path.toLowerCase()
          ? list.find((x) => x.path.toLowerCase() === out.path.toLowerCase()) ?? null
          : prev,
      );
      void loadTaskDeeds();
    } catch (e) {
      setTaskMsg({ ok: false, text: t("tools.taskWriteFailed", { reason: taskFailureText(e) }) });
    } finally {
      setTaskBusy(false);
    }
  }

  async function runTask(task: ScheduledTask) {
    setTaskBusy(true);
    setTaskMsg(null);
    try {
      const out = await runScheduledTask(task.path);
      setTaskMsg({
        ok: true,
        text: t("tools.taskRan", {
          name: task.name,
          state: t(`tools.taskState.${out.state_after}`),
        }),
      });
      await refreshTaskPicked(out.path);
    } catch (e) {
      setTaskMsg({ ok: false, text: t("tools.taskWriteFailed", { reason: taskFailureText(e) }) });
    } finally {
      setTaskBusy(false);
    }
  }

  async function runPickedTask() {
    if (!taskPicked) return;
    await runTask(taskPicked);
  }

  async function loadContextMenu() {
    setLoading(true);
    setError(null);
    try {
      setMenuEntries(await queryContextMenu());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  async function runHash() {
    if (!hashPath.trim()) {
      setError(t("tools.hashInvalid"));
      return;
    }
    setHashBusy(true);
    setError(null);
    try {
      setHashResult(await computeFileHash(hashPath.trim(), hashAlg));
    } catch (e) {
      setError(String(e));
    } finally {
      setHashBusy(false);
    }
  }

  async function copyHash() {
    if (!hashResult?.hash) return;
    try {
      await navigator.clipboard.writeText(hashResult.hash);
      setHashCopied(true);
      window.setTimeout(() => setHashCopied(false), 1500);
    } catch {
      /* clipboard unavailable; ignore */
    }
  }

  async function runDuplicates() {
    const mb = Number.parseInt(dupThreshold, 10);
    if (Number.isNaN(mb) || mb < 1) {
      setError(t("tools.dupInvalid"));
      return;
    }
    setDupBusy(true);
    setError(null);
    try {
      setDupResult(await findDuplicates(mb * 1024 * 1024));
    } catch (e) {
      setError(String(e));
    } finally {
      setDupBusy(false);
    }
  }

  // 读剪贴板失败的原因由后端给码、界面查词条：以前是把 `no text on clipboard`
  // 原文直接端到中文界面上。
  const CLIP_READ_FAIL_CODES = ["no_text", "cannot_open", "cannot_lock"] as const;

  function clipFailureText(cur: ClipboardText): string {
    const code = typeof cur.code === "string" ? cur.code : "";
    const known = (CLIP_READ_FAIL_CODES as readonly string[]).includes(code);
    return t(known ? `tools.clipErr.${code}` : "tools.clipErr.failed");
  }

  async function readClipboard() {
    setClipBusy(true);
    setError(null);
    try {
      const current = await readClipboardText();
      setClipCurrent(current);
      if (current.has_text && current.text.trim()) {
        setClipHistory((prev) =>
          [current.text, ...prev.filter((x) => x !== current.text)].slice(0, 20)
        );
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setClipBusy(false);
    }
  }

  async function restoreClipboard(index: number, text: string) {
    setClipBusy(true);
    setError(null);
    try {
      await writeClipboardText(text);
      setClipRestored(index);
      window.setTimeout(() => setClipRestored(null), 1500);
    } catch (e) {
      setError(String(e));
    } finally {
      setClipBusy(false);
    }
  }

  async function loadRenameDir() {
    if (!renDir.trim()) {
      setError(t("tools.renInvalidDir"));
      return;
    }
    setRenBusy(true);
    setError(null);
    try {
      setRenEntries(await listDirectory(renDir.trim()));
    } catch (e) {
      setError(String(e));
    } finally {
      setRenBusy(false);
    }
  }

  async function applyRenamePlans(plans: RenamePlan[]) {
    if (plans.length === 0) return;
    setRenExecBusy(true);
    setError(null);
    try {
      const outcome = await applyRename(plans);
      setRenOutcome(outcome);
      setRenConfirm(false);
      await loadRenameDir();
    } catch (e) {
      setError(String(e));
    } finally {
      setRenExecBusy(false);
    }
  }

  async function loadTrayToggles() {
    setTrayBusy(true);
    setError(null);
    try {
      setTrayItems(await queryTrayToggles());
      // 快照读失败不该把整页拖红：托盘本身是否可用与这份读数无关。
      setTrayMenu(await trayMenuSnapshot().catch(() => null));
    } catch (e) {
      setError(String(e));
    } finally {
      setTrayBusy(false);
    }
  }

  async function toggleTray(item: TrayItem, promoted: boolean) {
    setBusyTray(item.id);
    try {
      await setTrayToggle(item.id, promoted);
      await loadTrayToggles();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyTray(null);
    }
  }

  useEffect(() => {
    if (view === "namespace") {
      void load();
    } else if (view === "policy") {
      void loadPolicy();
    } else if (view === "startup") {
      void loadStartup();
    } else if (view === "processes") {
      // 页签决定加载哪一份：体检页能把 procTab 直接设成 service 再进来，
      // 只认 view 的话会停在一份没加载过的「共 0 个服务」上。
      if (procTab === "service") void loadServices();
      else void loadProcesses();
    } else if (view === "systemInfo") {
      void loadSystemInfo();
    } else if (view === "contextMenu") {
      void loadContextMenu();
    } else if (view === "trayToggles") {
      void loadTrayToggles();
    } else if (view === "network") {
      void loadAdapters();
    } else if (view === "disks") {
      void loadVolumes();
    } else if (view === "envVars") {
      void loadEnvVars();
    } else if (view === "fonts") {
      void loadFonts();
    } else if (view === "tasks") {
      void loadTasks();
    } else if (view === "power") {
      void loadPowerSchemes();
    } else if (view === "profiles") {
      void loadUserProfiles();
    } else if (view === "updates") {
      void loadInstalledUpdates();
    } else if (view === "graphics") {
      void loadGraphicsAdapters();
    } else if (view === "diskDrives") {
      void loadDiskDrives();
    } else if (view === "memoryModules") {
      void loadMemoryModules();
    } else if (view === "networkShares") {
      void loadNetworkShares();
    } else if (view === "monitors") {
      void loadMonitors();
    } else if (view === "firewall") {
      void loadFirewall();
    } else if (view === "netdiag") {
      void loadNetDiag();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view, procTab]);

  // 报告页脚要写版本号；取不到就让它空着，宁可不写也不写错。
  useEffect(() => {
    void getBuildInfo()
      .then((info) => setDiagVersion(info.version))
      .catch(() => undefined);
  }, []);

  /** Refusal codes a startup write can return, each with a sentence of its own. */
  const START_FAIL_CODES = [
    "denied",
    "not_found",
    "invalid_id",
    "still_present",
    "failed",
  ] as const;

  function startFailureText(e: unknown): string {
    const fail = e as { code?: unknown; detail?: unknown } | null;
    const code = typeof fail?.code === "string" ? fail.code : "";
    const detail = typeof fail?.detail === "string" ? fail.detail.trim() : "";
    const known = (START_FAIL_CODES as readonly string[]).includes(code);
    const base = t(known ? `tools.startupFail.${code}` : "tools.startupFail.failed");
    return detail ? `${base}（${detail}）` : base;
  }

  /** Re-point the bar at the freshly read row, so the next click acts on the
   *  state the machine is actually in. */
  async function refreshStartupPicked(id: string) {
    const list = await queryStartupItems();
    setStartupItems(list);
    setStartupPicked(list.find((x) => x.id === id) ?? null);
    return list;
  }

  async function setPickedStartupEnabled(enabled: boolean) {
    if (!startupPicked) return;
    setStartupTypographyBusy(true);
    setStartupMsg(null);
    try {
      const out = await setStartupEnabled(startupPicked.id, enabled);
      setStartupMsg(
        out.applied
          ? {
              ok: true,
              text: t(enabled ? "tools.startupEnabledDone" : "tools.startupDisabledDone", {
                name: out.name,
              }),
            }
          : {
              ok: false,
              text: t("tools.startupNotSettled", {
                name: out.name,
                state: t(out.disabled ? "tools.startupDisabled" : "tools.startupEnabled"),
              }),
            },
      );
      await refreshStartupPicked(out.id);
    } catch (e) {
      setStartupMsg({ ok: false, text: t("tools.startupWriteFailed", { reason: startFailureText(e) }) });
    } finally {
      setStartupTypographyBusy(false);
    }
  }

  /** 重读启动项清单，但不让整页进 loading——行内开关不该把页面闪一下。 */
  async function reloadStartupItems() {
    const list = await queryStartupItems();
    setStartupItems(list);
    void loadStartupCosts(list);
    // 处置刚落账，回执要跟着变（多一笔「等着下次开机」）。
    void loadStartupDeeds();
    setStartupPicked((prev) => (prev ? list.find((x) => x.id === prev.id) ?? null : null));
  }

  /**
   * 行内开关：禁用/启用一条自启项。
   *
   * 与「选中 → 确认条」那套的分工：那条路是有人在犹豫、要看清后果；这里
   * 是「就想关掉它」——可逆，所以不弹确认，改成事后留一个「撤销」。真删
   * 除仍然走类型确认。
   */
  async function applyStartupEnabled(id: string, enabled: boolean) {
    setStartupTypographyBusy(true);
    setStartupMsg(null);
    try {
      const out = await setStartupEnabled(id, enabled);
      setStartupMsg(
        out.applied
          ? {
              ok: true,
              text: t(enabled ? "tools.startupEnabledDone" : "tools.startupDisabledDone", {
                name: out.name,
              }),
              undo: { id: out.id, enabled: !enabled },
            }
          : {
              ok: false,
              text: t("tools.startupNotSettled", {
                name: out.name,
                state: t(out.disabled ? "tools.startupDisabled" : "tools.startupEnabled"),
              }),
            },
      );
      await reloadStartupItems();
    } catch (e) {
      setStartupMsg({ ok: false, text: t("tools.startupWriteFailed", { reason: startFailureText(e) }) });
    } finally {
      setStartupTypographyBusy(false);
    }
  }

  async function removePickedStartup() {
    if (!startupPicked) return;
    setStartupTypographyBusy(true);
    setStartupMsg(null);
    try {
      const out = await removeStartupItem(startupPicked.id);
      setStartupRemoveOpen(false);
      setStartupMsg(
        out.removed
          ? { ok: true, text: t("tools.startupRemovedDone", { name: out.name }) }
          : { ok: false, text: t("tools.startupNotSettled", { name: out.name, state: "—" }) },
      );
      setStartupPicked(null);
      await loadStartup();
    } catch (e) {
      setStartupMsg({ ok: false, text: t("tools.startupWriteFailed", { reason: startFailureText(e) }) });
    } finally {
      setStartupTypographyBusy(false);
    }
  }

  async function toggleTweak(tweak: PolicyTweak, enabled: boolean) {
    setBusyTweak(tweak.id);
    try {
      await applyPolicyTweak(tweak.id, enabled);
      await loadPolicy();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyTweak(null);
    }
  }

  async function toggleAllow(icon: NamespaceIcon, allow: boolean) {
    setBusyClsid(icon.clsid);
    const next = allow
      ? blocklist.filter((c) => !sameClsid(c, icon.clsid))
      : [...blocklist.filter((c) => !sameClsid(c, icon.clsid)), icon.clsid];
    try {
      await updateBlockedNamespace(next);
      // Blocked: remove the current per-user entry right away; the scheduler
      // keeps it removed on later polls. Allowed: the existing entry stays.
      if (!allow && icon.deletable) {
        await deleteNamespaceIcon(icon.clsid, icon.scope).catch(() => undefined);
      }
      await load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyClsid(null);
    }
  }

  if (view === "policy") {
    const userTweaks = tweaks.filter((x) => x.scope === "hkcu");
    const machineTweaks = tweaks.filter((x) => x.scope === "hklm");
    const groups = [
      { title: t("tools.policyGroupUser"), items: userTweaks },
      { title: t("tools.policyGroupMachine"), items: machineTweaks },
    ];

    return (
      <div>
        <DetailHeader title={t("tools.policy")} subtitle={t("tools.policySubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end gap-1.5">
            <HelpTip text={t("tools.policyHint")} />
            <button
              className="btn btn-secondary"
              onClick={() => void loadPolicy()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.policyRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : (
            <div className="flex flex-col gap-6">
              {groups.map((group) => (
                <div key={group.title} className="flex flex-col gap-2">
                  <div className="text-footnote font-medium uppercase tracking-wide text-secondary">
                    {group.title}
                  </div>
                  {group.items.map((tweak) => (
                    <div
                      key={tweak.id}
                      className="flex items-center gap-3 rounded-lg border border-border px-4 py-3 row-hover"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5 text-body text-primary">
                          <span>{t(`tools.policyItem.${tweak.id}`)}</span>
                          <HelpTip text={t(`tools.policyDesc.${tweak.id}`)} />
                        </div>
                      </div>
                      {tweak.locked ? (
                        <span className="inline-flex items-center gap-1 text-footnote text-secondary">
                          <Lock className="h-4 w-4" />
                          {t("tools.policyMachineLocked")}
                        </span>
                      ) : (
                        <Switch
                          checked={tweak.enabled}
                          disabled={busyTweak === tweak.id}
                          onChange={(on) => void toggleTweak(tweak, on)}
                          label={t(`tools.policyItem.${tweak.id}`)}
                        />
                      )}
                    </div>
                  ))}
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    );
  }

  if (view === "namespace") {
    const thirdParty = icons.filter((i) => !i.is_system);
    const systemItems = icons.filter((i) => i.is_system);

    function titleOf(icon: NamespaceIcon): string {
      const kindKey = icon.kind ? `tools.nsKind.${icon.kind}` : "";
      return kindKey && i18n.exists(kindKey) ? t(kindKey) : icon.name || icon.clsid;
    }

    function iconThumb(icon: NamespaceIcon) {
      return icon.icon ? (
        <img src={icon.icon} alt="" className="h-5 w-5 shrink-0 object-contain" />
      ) : (
        <span className="icon-chip h-5 w-5 shrink-0 text-secondary">
          <Monitor className="h-3.5 w-3.5" />
        </span>
      );
    }
    const NS_COLS = "minmax(0, 1.2fr) minmax(0, 1fr) 168px 72px 50px";

    function openNsMenu(event: ReactMouseEvent, icon: NamespaceIcon, grouped = false) {
      const blocked = blocklist.some((c) => sameClsid(c, icon.clsid));
      const items: ContextMenuItem[] = [
        {
          key: "copy-name",
          label: t("tools.ctxCopyName"),
          icon: Copy,
          onSelect: () => copyField(titleOf(icon)),
        },
        {
          key: "copy-clsid",
          label: t("tools.ctxCopyClsid"),
          icon: Copy,
          onSelect: () => copyField(icon.clsid),
        },
      ];
      if (!grouped && icon.deletable) {
        items.push({
          key: "toggle-allow",
          label: blocked ? t("tools.nsAllow") : t("tools.nsBlock"),
          separatorBefore: true,
          disabled: busyClsid === icon.clsid,
          onSelect: () => void toggleAllow(icon, blocked),
        });
      }
      openRowMenu(event, "namespace", titleOf(icon), items);
    }

    return (
      <div>
        <DetailHeader
          title={t("tools.thisPc")}
          subtitle={t("tools.nsSubtitle")}
          group={groupOfView(view)}
          onBack={() => setView("grid")}
          action={
            <div className="flex items-center gap-2">
              <button className="btn btn-accent" onClick={() => void load()} disabled={loading}>
                <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
                {t("tools.nsRefresh")}
              </button>
            </div>
          }
        />

        {error && <div className="alert mb-4">{error}</div>}

        {loading ? (
          <div className="card text-body text-secondary">{t("common.loading")}</div>
        ) : thirdParty.length === 0 && systemItems.length === 0 ? (
          <div className="card text-body text-secondary">{t("tools.nsEmpty")}</div>
        ) : (
          <div className="flex flex-col gap-4">
            <div className="card p-0">
              <div className="flex items-center gap-2.5 border-b border-border px-5 py-4">
                <div className="tile tile-violet tile-sm">
                  <Wrench className="h-4 w-4" />
                </div>
                <span className="text-subhead font-semibold text-primary">
                  {t("tools.nsThirdPartyTitle")}
                </span>
                <span className="text-footnote text-tertiary">
                  {t("tools.nsThirdPartyCount", { count: thirdParty.length })}
                </span>
              </div>
              {thirdParty.length === 0 ? (
                <div className="px-5 py-5 text-body text-tertiary">{t("tools.nsThirdPartyEmpty")}</div>
              ) : (
                <div>
                  <div className="dtable-head" style={{ gridTemplateColumns: NS_COLS }}>
                    <span>{t("tools.nsColName")}</span>
                    <span>{t("tools.nsColProgram")}</span>
                    <span>{t("tools.nsColClsid")}</span>
                    <span>{t("tools.nsColScope")}</span>
                    <span className="text-right">{t("tools.nsColAction")}</span>
                  </div>
                  {thirdParty.map((icon) => {
                    const blocked = blocklist.some((c) => sameClsid(c, icon.clsid));
                    const owner =
                      icon.app || (!icon.deletable ? t("tools.nsMachineLocked") : "");
                    return (
                      <div
                        key={`${icon.scope}:${icon.clsid}`}
                        className="dtable-row row-hover"
                        style={{ gridTemplateColumns: NS_COLS }}
                        data-ns-row={icon.clsid}
                        onContextMenu={(event) => openNsMenu(event, icon)}
                      >
                        <span className="dtable-cell flex items-center gap-2">
                          {iconThumb(icon)}
                          <span className="truncate font-medium text-primary">{titleOf(icon)}</span>
                        </span>
                        <span className="dtable-cell" title={owner}>
                          {owner || "—"}
                        </span>
                        <span className="dtable-cell font-mono text-tertiary" title={icon.clsid}>
                          {icon.clsid}
                        </span>
                        <span className="dtable-cell">
                          <span className="badge">{t(scopeLabelKey(icon.scope))}</span>
                        </span>
                        <span className="dtable-cell flex justify-end">
                          {icon.deletable ? (
                            <Switch
                              checked={!blocked}
                              disabled={busyClsid === icon.clsid}
                              onChange={(allow) => void toggleAllow(icon, allow)}
                              label={blocked ? t("tools.nsBlock") : t("tools.nsAllow")}
                            />
                          ) : (
                            <span title={t("tools.nsMachineLocked")}>
                              <Lock className="h-4 w-4 text-tertiary" />
                            </span>
                          )}
                        </span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            {systemItems.length > 0 && (
              <div className="card p-0">
                <button
                  className="flex w-full items-center gap-2.5 px-5 py-4 text-left row-hover"
                  onClick={() => setShowSystem((v) => !v)}
                >
                  <div className="tile tile-blue tile-sm">
                    <Lock className="h-4 w-4" />
                  </div>
                  <span className="text-subhead font-semibold text-primary">
                    {t("tools.nsSystemGroup")}
                  </span>
                  <span className="text-footnote text-tertiary">({systemItems.length})</span>
                  <span className="ml-auto inline-flex items-center gap-1 text-footnote text-secondary">
                    {t("tools.nsSystemComponent")}
                  </span>
                  {showSystem ? (
                    <ChevronDown className="h-4 w-4 text-secondary" />
                  ) : (
                    <ChevronRight className="h-4 w-4 text-secondary" />
                  )}
                </button>
                {showSystem && (
                  <div className="border-t border-border">
                    <div className="dtable-head" style={{ gridTemplateColumns: NS_COLS }}>
                      <span>{t("tools.nsColName")}</span>
                      <span>{t("tools.nsColProgram")}</span>
                      <span>{t("tools.nsColClsid")}</span>
                      <span>{t("tools.nsColScope")}</span>
                      <span />
                    </div>
                    {systemItems.map((icon) => (
                      <div
                        key={`${icon.scope}:${icon.clsid}`}
                        className="dtable-row row-hover"
                        style={{ gridTemplateColumns: NS_COLS }}
                        data-ns-row={icon.clsid}
                        onContextMenu={(event) => openNsMenu(event, icon, true)}
                      >
                        <span className="dtable-cell flex items-center gap-2 opacity-80">
                          {iconThumb(icon)}
                          <span className="truncate text-primary">{titleOf(icon)}</span>
                        </span>
                        <span className="dtable-cell">{t("tools.nsSystemComponent")}</span>
                        <span className="dtable-cell font-mono text-tertiary" title={icon.clsid}>
                          {icon.clsid}
                        </span>
                        <span className="dtable-cell">
                          <span className="badge">{t(scopeLabelKey(icon.scope))}</span>
                        </span>
                        <span />
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
        )}
        {rowMenuNode}
      </div>
    );
  }

  if (view === "startup") {
    // 开机账是「逐条对账」用的：命令行归一到镜像名由后端做，这里只按顺序取。
    const startupCostOf = (id: string) => {
      if (!startupCosts) return null;
      const idx = startupItems.findIndex((item) => item.id === id);
      return idx >= 0 ? (startupCosts[idx] ?? null) : null;
    };
    const startupTotalMs = startupCosts
      ? startupCosts.reduce((sum, cost) => sum + (cost?.total_ms ?? 0), 0)
      : 0;
    // 合计仍是「上次开机」的真实数（那时候它们都跑了），但已禁用的几位得单独
    // 算出来——否则用户按下开关后看不到自己省下了什么，会以为没生效。
    const startupOffRows = startupItems.filter((item) => item.disabled);
    const startupOffMs = startupCosts
      ? startupOffRows.reduce((sum, item) => {
          const idx = startupItems.findIndex((row) => row.id === item.id);
          return sum + (idx >= 0 ? (startupCosts[idx]?.total_ms ?? 0) : 0);
        }, 0)
      : 0;
    const startupOrderable = startupCosts !== null;
    const startupRows =
      startupOrder === "cost" && startupCosts
        ? [...startupItems].sort(
            (a, b) =>
              (startupCostOf(b.id)?.total_ms ?? -1) - (startupCostOf(a.id)?.total_ms ?? -1),
          )
        : startupItems;
    const secs = (ms: number) => (ms / 1000).toFixed(1);
    /** 这条命令行归到了哪个可执行文件（后端算好的，这里只比较）。 */
    const startupImageOf = (id: string) => {
      if (!startupImages) return null;
      const idx = startupItems.findIndex((item) => item.id === id);
      return idx >= 0 ? (startupImages[idx] ?? null) : null;
    };
    // 从体检页「在启动项里看」过来时，要指出是哪一行。
    const startupFocusId = startupFocus
      ? (startupItems.find(
          (item) => (startupImageOf(item.id) ?? "").toLowerCase() === startupFocus.toLowerCase(),
        )?.id ?? null)
      : null;
    const START_COLS = "minmax(0, 1.15fr) minmax(0, 1.5fr) 84px 86px 66px 78px";
    const openStartupMenu = (event: ReactMouseEvent, item: StartupItem, locked: boolean) => {
      setStartupPicked(item);
      setStartupMsg(null);
      const items: ContextMenuItem[] = [
        {
          key: "copy-name",
          label: t("tools.ctxCopyName"),
          icon: Copy,
          onSelect: () => copyField(item.name),
        },
        {
          key: "copy-command",
          label: t("tools.ctxCopyCommand"),
          icon: Copy,
          onSelect: () => copyField(item.command),
        },
        {
          key: "toggle-enabled",
          label: item.disabled ? t("tools.startupEnable") : t("tools.startupDisable"),
          separatorBefore: true,
          disabled: locked || startupTypographyBusy,
          onSelect: () => void applyStartupEnabled(item.id, item.disabled),
        },
        {
          key: "remove",
          label: `${t("tools.startupRemove")}…`,
          danger: true,
          disabled: locked || startupTypographyBusy,
          onSelect: () => setStartupRemoveOpen(true),
        },
      ];
      openRowMenu(event, "startup", item.name, items);
    };
    return (
      <div className="write-shell">
        <DetailHeader title={t("tools.startup")} subtitle={t("tools.startupSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card write-pane">
          <div className="mb-4 flex shrink-0 items-center justify-between gap-3">
            <div className="flex min-w-0 items-center gap-3">
              <span className="truncate text-footnote text-tertiary" data-start-count="">
                {loading ? "" : t("tools.startupCount", { count: startupItems.length })}
                {!loading && startupCosts && startupTotalMs > 0
                  ? t("tools.startupCostTotal", { secs: secs(startupTotalMs) })
                  : ""}
                {!loading && startupOffRows.length > 0 && startupOffMs > 0
                  ? t("tools.startupCostOff", {
                      count: startupOffRows.length,
                      secs: secs(startupOffMs),
                    })
                  : ""}
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              {startupOrderable && (
                <div className="flex items-center gap-1" data-start-order="">
                  <button
                    className={`chip ${startupOrder === "source" ? "chip-on" : ""}`}
                    onClick={() => setStartupOrder("source")}
                  >
                    {t("tools.startupOrderSource")}
                  </button>
                  <button
                    className={`chip ${startupOrder === "cost" ? "chip-on" : ""}`}
                    onClick={() => setStartupOrder("cost")}
                  >
                    {t("tools.startupOrderCost")}
                  </button>
                </div>
              )}
              <button
                className="btn btn-secondary"
                onClick={() => void loadStartup()}
                disabled={loading}
              >
                <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
                {t("tools.startupRefresh")}
              </button>
            </div>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : startupItems.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.startupEmpty")}</div>
          ) : (
            <div className="write-pane-body">
              {startupCostBlocked && (
                <div
                  className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                  data-start-cost-blocked=""
                >
                  <div className="min-w-0 flex-1 text-footnote text-secondary">
                    {t("tools.startupCostBlocked")}
                  </div>
                  <button
                    className="btn btn-secondary"
                    onClick={() => {
                      // 提权副本起来后本进程就退出了，后面不用接。
                      void relaunchElevated().catch(() => {});
                    }}
                  >
                    {t("tools.startupCostElevate")}
                  </button>
                </div>
              )}
              {startupMsg && (
                <div
                  className={`flex flex-wrap items-center gap-3 text-footnote ${
                    startupMsg.ok ? "text-success" : "text-danger"
                  }`}
                  data-start-msg=""
                >
                  <span className="min-w-0 flex-1">{startupMsg.text}</span>
                  {startupMsg.undo && (
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      disabled={startupTypographyBusy}
                      onClick={() => {
                        const undo = startupMsg.undo;
                        if (undo) void applyStartupEnabled(undo.id, undo.enabled);
                      }}
                      data-start-undo=""
                    >
                      {t("tools.startupUndo")}
                    </button>
                  )}
                </div>
              )}
              {startupFocus && !loading && startupItems.length > 0 && !startupFocusId && (
                <div
                  className="rounded-lg border border-border bg-surface-raised px-3 py-2 text-footnote text-secondary"
                  data-start-focus-miss=""
                >
                  {t("tools.startupFocusMissing", { name: startupFocus })}
                </div>
              )}
              {startupFocusId && !loading && (
                <div
                  className="rounded-lg border border-accent-line bg-accent-soft px-3 py-2 text-footnote text-secondary"
                  data-start-focus-note=""
                >
                  {t("tools.startupFocusFrom", { name: startupFocus ?? "" })}
                </div>
              )}

              <DeedCard
                kind="startup"
                ledger={startupDeeds}
                open={startupDeedsOpen}
                onToggle={() => setStartupDeedsOpen((open) => !open)}
              />

              {startupPicked && (
                <div
                  className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                  data-start-picked=""
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-footnote text-primary">
                      {t("tools.startupPicked", {
                        name: startupPicked.name,
                        source: t(startupSourceKey(startupPicked.source)),
                      })}
                    </div>
                    <div className="text-footnote text-tertiary">
                      {startupPicked.disabled
                        ? t("tools.startupConsequenceEnable")
                        : t("tools.startupConsequenceDisable")}
                    </div>
                    <div className="text-footnote text-tertiary">
                      {t("tools.startupConsequenceRemove")}
                    </div>
                    {!startupPicked.deletable && (
                      <div className="text-footnote text-warning" data-start-admin="">
                        {t("tools.startupNeedsAdmin")}
                      </div>
                    )}
                  </div>
                  <ConfirmButton
                    label={
                      startupTypographyBusy
                        ? t("tools.startupBusy")
                        : startupPicked.disabled
                          ? t("tools.startupEnable")
                          : t("tools.startupDisable")
                    }
                    confirmLabel={
                      startupPicked.disabled
                        ? t("tools.startupConfirmEnable")
                        : t("tools.startupConfirmDisable")
                    }
                    cancelLabel={t("tools.startupCancel")}
                    onConfirm={() => void setPickedStartupEnabled(startupPicked.disabled)}
                    disabled={startupTypographyBusy}
                    className={startupPicked.disabled ? "btn-accent" : "btn-danger"}
                  />
                  <button
                    type="button"
                    className="btn btn-danger"
                    disabled={startupTypographyBusy}
                    onClick={() => setStartupRemoveOpen(true)}
                    data-start-remove-open=""
                  >
                    {t("tools.startupRemove")}
                  </button>
                  <button
                    className="btn btn-ghost"
                    onClick={() => {
                      setStartupPicked(null);
                      setStartupMsg(null);
                    }}
                  >
                    {t("tools.startupDeselect")}
                  </button>
                </div>
              )}

              <div data-start-list="">
                <div className="dtable-head" style={{ gridTemplateColumns: START_COLS }}>
                  <span>{t("tools.startupColName")}</span>
                  <span>{t("tools.startupColCommand")}</span>
                  <span>{t("tools.startupColSource")}</span>
                  <span className="dtable-num">{t("tools.startupColCost")}</span>
                  <span>{t("tools.startupColState")}</span>
                  <span className="text-right">{t("tools.startupColAction")}</span>
                </div>
                {startupRows.map((item) => {
                  const cost = startupCostOf(item.id);
                  // 只有「这次开机真把它记下来了」才显示数字；没记到就留空，
                  // 不写 0 秒——0 秒会被读成「它一点也没拖慢开机」。
                  // 已禁用的项不会再拖慢下一次开机：红色留着会让人以为「还没治」。
                  const costClass = item.disabled
                    ? "text-tertiary"
                    : cost && cost.extra_ms >= 5000
                      ? "text-danger"
                      : cost && cost.extra_ms >= 2000
                        ? "text-warning"
                        : "text-tertiary";
                  const focused = startupFocusId === item.id;
                  return (
                    // 行内要嵌一个开关按钮，所以行不能再是 <button>（按钮里套按钮
                    // 是非法结构，点击也会互相吞）。改成带 role 的可聚焦容器，
                    // 键盘 Enter/Space 与鼠标点击走同一件事。
                    <div
                      key={item.id}
                      role="button"
                      tabIndex={0}
                      className="dtable-row row-hover"
                      style={{ gridTemplateColumns: START_COLS }}
                      onClick={() => {
                        setStartupPicked(item);
                        setStartupMsg(null);
                      }}
                      onKeyDown={(e) => {
                        if (e.key !== "Enter" && e.key !== " ") return;
                        e.preventDefault();
                        setStartupPicked(item);
                        setStartupMsg(null);
                      }}
                      onContextMenu={(e) => openStartupMenu(e, item, !item.deletable)}
                      data-start-row=""
                      data-picked={startupPicked?.id === item.id ? "1" : undefined}
                      data-start-focus={focused ? "1" : undefined}
                    >
                      <span className="dtable-cell flex items-center gap-2">
                        <Rocket className="h-3.5 w-3.5 shrink-0 text-tertiary" aria-hidden="true" />
                        <span className="truncate text-primary" title={item.name}>
                          {item.name}
                        </span>
                      </span>
                      {/* 命令在窄窗会被截断，全文只能靠悬停补——不然用户看不到
                          它到底启的是哪个程序。 */}
                      <span
                        className="dtable-cell font-mono text-secondary"
                        title={item.command}
                      >
                        {item.command}
                      </span>
                      <span className="dtable-cell">
                        <span className="badge">{t(startupSourceKey(item.source))}</span>
                      </span>
                      <span className="dtable-cell dtable-num">
                        {cost && (
                          <span className={costClass} data-start-cost="">
                            {t("tools.startupCostCell", { secs: secs(cost.total_ms) })}
                          </span>
                        )}
                      </span>
                      <span className="dtable-cell">
                        <span
                          className={`badge ${item.disabled ? "text-danger" : "text-secondary"}`}
                        >
                          {item.disabled ? t("tools.startupDisabled") : t("tools.startupEnabled")}
                        </span>
                      </span>
                      <span className="dtable-actions">
                        {!item.deletable && (
                          <Lock
                            className="h-3.5 w-3.5 shrink-0 text-tertiary"
                            aria-label={t("tools.startupNeedsAdmin")}
                          />
                        )}
                        <button
                          type="button"
                          className="chip shrink-0"
                          disabled={!item.deletable || startupTypographyBusy}
                          title={item.deletable ? undefined : t("tools.startupNeedsAdmin")}
                          onClick={(e) => {
                            e.stopPropagation();
                            void applyStartupEnabled(item.id, item.disabled);
                          }}
                          data-start-toggle=""
                        >
                          {item.disabled ? t("tools.startupEnable") : t("tools.startupDisable")}
                        </button>
                      </span>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        {startupRemoveOpen && startupPicked && (
          <TypedConfirmDialog
            title={t("tools.startupTypedTitle")}
            description={t("tools.startupTypedBody", {
              name: startupPicked.name,
              command: startupPicked.command,
            })}
            phrase={t("tools.startupTypedPhrase")}
            hint={t("tools.startupTypedHint", { phrase: t("tools.startupTypedPhrase") })}
            inputLabel={t("tools.startupTypedInput")}
            confirmLabel={t("tools.startupTypedSubmit")}
            cancelLabel={t("tools.startupCancel")}
            busyLabel={t("tools.startupBusy")}
            busy={startupTypographyBusy}
            onConfirm={() => void removePickedStartup()}
            onCancel={() => {
              setStartupRemoveOpen(false);
            }}
          />
        )}
        {rowMenuNode}
      </div>
    );
  }

  if (view === "processes") {
    // 进程与服务都改成单行密集表：行高 36px（与 .dtable-row 一致），服务列表
    // 仍用虚拟滚动承接完整 Windows 的 330 行；gap 为 0，分隔线由行边框画。
    const SVC_CARD_H = 36;
    const SVC_ROW_H = SVC_CARD_H;
    const PROC_COLS = "minmax(0, 1.6fr) 84px 72px 96px";
    const SVC_COLS = "minmax(0, 1.25fr) minmax(0, 0.9fr) 74px 84px 112px";
    const refreshCurrent = () =>
      procTab === "process" ? void loadProcesses() : void loadServices();
    const stateClass = (s: string) =>
      s === "running"
        ? "text-success"
        : s === "pending"
          ? "text-warning"
          : s === "paused"
            ? "text-secondary"
            : "text-tertiary";
    const openProcMenu = (event: ReactMouseEvent, proc: ProcessInfo) => {
      setProcPicked(proc);
      setProcMsg(null);
      const canKill = proc.pid !== 0 && proc.terminable;
      const items: ContextMenuItem[] = [
        {
          key: "kill",
          label:
            proc.pid === 0
              ? t("tools.procKillUnknown")
              : !proc.terminable
                ? t("tools.procKillBlocked")
                : proc.risky
                  ? `${t("tools.procKill")}…`
                  : t("tools.procKill"),
          danger: canKill,
          disabled: !canKill || procBusy,
          onSelect: () => {
            if (proc.risky) setProcMenuConfirm(proc);
            else void killProcess(proc);
          },
        },
        {
          key: "copy-name",
          label: t("tools.ctxCopyName"),
          icon: Copy,
          separatorBefore: true,
          onSelect: () => copyField(proc.name),
        },
        {
          key: "copy-pid",
          label: t("tools.ctxCopyPid"),
          icon: Copy,
          onSelect: () => copyField(String(proc.pid)),
        },
      ];
      openRowMenu(event, "process", `${proc.name} · PID ${proc.pid}`, items);
    };
    const openSvcMenu = (event: ReactMouseEvent, svc: ServiceInfo) => {
      setSvcPicked(svc);
      setSvcMsg(null);
      const canToggleStart =
        svc.start_type !== "boot" && svc.start_type !== "system" && !svc.critical;
      const canState =
        !svc.critical && (svc.state === "running" || svc.state === "stopped");
      const items: ContextMenuItem[] = [];
      if (canState) {
        const stopping = svc.state === "running";
        items.push({
          key: "toggle-state",
          label: `${stopping ? t("tools.svcStopAction") : t("tools.svcStartAction")}…`,
          danger: stopping,
          disabled: svcBusy || (!stopping && svc.start_type === "disabled"),
          onSelect: () => {
            // 不改原有确认口径：选中条出现后由用户按确认按钮，不从这里直接发写请求。
            setSvcPicked(svc);
          },
        });
      }
      if (canToggleStart) {
        items.push({
          key: "toggle-start",
          label:
            svc.start_type === "disabled"
              ? t("tools.svcStartRestore")
              : t("tools.svcStartDisable"),
          separatorBefore: items.length > 0,
          disabled: svcBusy,
          onSelect: () => void applyServiceStartType(svc, svc.start_type === "disabled"),
        });
      }
      items.push({
        key: "copy-display-name",
        label: t("tools.ctxCopyDisplayName"),
        icon: Copy,
        separatorBefore: items.length > 0,
        onSelect: () => copyField(svc.display_name || svc.name),
      });
      items.push({
        key: "copy-service-name",
        label: t("tools.ctxCopyServiceName"),
        icon: Copy,
        onSelect: () => copyField(svc.name),
      });
      items.push({
        key: "copy-path",
        label: t("tools.ctxCopyPath"),
        icon: Copy,
        disabled: !svc.binary_path,
        onSelect: () => copyField(svc.binary_path),
      });
      openRowMenu(event, "service", svc.display_name || svc.name, items);
    };
    return (
      <div className="write-shell">
        <DetailHeader title={t("tools.processes")} subtitle={t("tools.processesSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card write-pane">
          <div className="mb-4 flex shrink-0 items-center justify-between">
            <div className="flex min-w-0 items-center gap-3">
              <span className="truncate text-footnote text-tertiary" data-proc-count="">
                {procTab === "process"
                  ? loading
                    ? ""
                    : t("tools.processesCount", { count: processes.length })
                  : loading
                    ? ""
                    : t("tools.svcCount", { count: services.length })}
              </span>
            </div>
            <div className="flex items-center gap-2">
              <div className="chipbar">
                <button
                  className={`chip ${procTab === "process" ? "chip-on" : ""}`}
                  onClick={() => setProcTab("process")}
                  data-proc-tab="process"
                >
                  {t("tools.procTabProcess")}
                </button>
                <button
                  className={`chip ${procTab === "service" ? "chip-on" : ""}`}
                  onClick={() => setProcTab("service")}
                  data-proc-tab="service"
                >
                  {t("tools.procTabService")}
                </button>
              </div>
              <button
                className="btn btn-secondary"
                onClick={refreshCurrent}
                disabled={loading}
              >
                <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
                {t("tools.processesRefresh")}
              </button>
            </div>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {procTab === "process" ? (
            loading ? (
              <div className="text-body text-secondary">{t("common.loading")}</div>
            ) : processes.length === 0 ? (
              <div className="text-body text-secondary">{t("tools.processesEmpty")}</div>
            ) : (
              <div className="write-pane-body">
                {procMsg && (
                  <div
                    className={`text-footnote ${procMsg.ok ? "text-success" : "text-danger"}`}
                    data-proc-msg=""
                  >
                    {procMsg.text}
                  </div>
                )}

                {procPicked && (
                  <div
                    className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                    data-proc-picked=""
                  >
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-footnote text-primary">
                        {t("tools.procPicked", {
                          process: procPicked.name,
                          pid: procPicked.pid,
                        })}
                      </div>
                      <div className="text-footnote text-tertiary">
                        {procPicked.pid === 0
                          ? t("tools.procKillUnknown")
                          : procPicked.terminable
                            ? t("tools.procKillWarn")
                            : t("tools.procKillBlocked")}
                      </div>
                      {procPicked.terminable && procPicked.risky && (
                        <div
                          className="text-footnote text-warning"
                          data-proc-risky=""
                          data-risky-kind={procPicked.risky_kind}
                        >
                          {t("tools.riskyWarnFor", { kind: riskyKindLabel(procPicked.risky_kind) })}
                        </div>
                      )}
                    </div>
                    {procPicked.pid !== 0 && procPicked.terminable && (
                      <EndProcessConfirm
                        name={procPicked.name}
                        pid={procPicked.pid}
                        riskyKind={procPicked.risky_kind}
                        mark="proc"
                        label={procBusy ? t("tools.procKillBusy") : t("tools.procKill")}
                        cancelLabel={t("tools.procKillCancel")}
                        busy={procBusy}
                        onConfirm={() => void killPickedProcess()}
                      />
                    )}
                    <button className="btn btn-ghost" onClick={() => setProcPicked(null)}>
                      {t("tools.procDeselect")}
                    </button>
                  </div>
                )}

                {procMenuConfirm && (
                  <div
                    className="flex flex-wrap items-center gap-2 rounded-lg border border-warning/40 bg-surface-raised px-3 py-2"
                    data-proc-menu-confirm=""
                  >
                    <span className="min-w-0 flex-1 text-footnote text-warning">
                      {t("tools.endAsk", {
                        process: procMenuConfirm.name,
                        pid: procMenuConfirm.pid,
                      })}
                    </span>
                    <button
                      type="button"
                      className="btn btn-danger btn-sm"
                      disabled={procBusy}
                      onClick={() => void killProcess(procMenuConfirm)}
                    >
                      {t("tools.endRiskyGo")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => setProcMenuConfirm(null)}
                    >
                      {t("common.cancel")}
                    </button>
                  </div>
                )}

                <div className="flex min-h-0 flex-auto flex-col" data-proc-list="">
                  <div className="dtable-head" style={{ gridTemplateColumns: PROC_COLS }}>
                    <span>{t("tools.procColName")}</span>
                    <span className="dtable-num">{t("tools.procColPid")}</span>
                    <span className="dtable-num">{t("tools.procColThreads")}</span>
                    <span className="dtable-num">{t("tools.procColMemory")}</span>
                  </div>
                  <div className="write-pane-rows">
                    {processes.map((proc) => (
                      <button
                        type="button"
                        key={proc.pid}
                        className="dtable-row row-hover"
                        style={{ gridTemplateColumns: PROC_COLS }}
                        onClick={() => {
                          setProcPicked(proc);
                          setProcMenuConfirm(null);
                          setProcMsg(null);
                        }}
                        onContextMenu={(event) => openProcMenu(event, proc)}
                        data-proc-row=""
                        data-picked={procPicked?.pid === proc.pid ? "1" : undefined}
                      >
                        <span className="dtable-cell flex items-center gap-2">
                          <Activity className="h-3.5 w-3.5 shrink-0 text-tertiary" aria-hidden="true" />
                          <span className="truncate text-primary">{proc.name}</span>
                          {proc.risky && <span className="badge shrink-0 text-warning">!</span>}
                        </span>
                        <span className="dtable-cell dtable-num font-mono">{proc.pid}</span>
                        <span className="dtable-cell dtable-num font-mono">{proc.threads}</span>
                        <span className="dtable-cell dtable-num font-mono">
                          {formatBytes(proc.memory_bytes)}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            )
          ) : loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : services.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.svcEmpty")}</div>
          ) : (
            <div className="write-pane-body">
              {svcFocus && (
                <div
                  className={`rounded-lg border px-3 py-2 text-footnote ${
                    services.some((svc) => (svc.image ?? "") === svcFocus)
                      ? "border-accent-line bg-accent-soft text-secondary"
                      : "border-border bg-surface-raised text-secondary"
                  }`}
                  data-svc-focus-note=""
                >
                  {services.some((svc) => (svc.image ?? "") === svcFocus)
                    ? t("tools.svcFocusFrom", { name: svcFocus })
                    : t("tools.svcFocusMissing", { name: svcFocus })}
                </div>
              )}
              {svcMsg && (
                <div
                  className={`text-footnote ${svcMsg.ok ? "text-success" : "text-danger"}`}
                  data-svc-msg=""
                >
                  {svcMsg.text}
                </div>
              )}

              <DeedCard
                kind="service"
                ledger={svcDeeds}
                open={svcDeedsOpen}
                onToggle={() => setSvcDeedsOpen((open) => !open)}
              />

              {svcPicked && (
                <div
                  className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                  data-svc-picked=""
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-footnote text-primary">
                      {t("tools.svcPicked", {
                        name: svcPicked.display_name || svcPicked.name,
                        state: t(`tools.svcState.${svcPicked.state}`),
                      })}
                    </div>
                    <div className="text-footnote text-tertiary">
                      {svcPicked.critical
                        ? t("tools.svcCritical")
                        : svcPicked.state === "running"
                          ? t("tools.svcStopConsequence")
                          : svcPicked.state === "stopped"
                            ? svcPicked.start_type === "disabled"
                              ? t("tools.svcDisabledConsequence")
                              : t("tools.svcStartConsequence")
                            : t("tools.svcPendingReason")}
                    </div>
                  </div>
                  {!svcPicked.critical &&
                    (svcPicked.state === "running" || svcPicked.state === "stopped") && (
                      <ConfirmButton
                        label={
                          svcBusy
                            ? t("tools.svcBusy")
                            : svcPicked.state === "running"
                              ? t("tools.svcStopAction")
                              : t("tools.svcStartAction")
                        }
                        confirmLabel={
                          svcPicked.state === "running"
                            ? t("tools.svcConfirmStop")
                            : t("tools.svcConfirmStart")
                        }
                        cancelLabel={t("tools.svcCancel")}
                        onConfirm={() => void setPickedServiceState(svcPicked.state !== "running")}
                        disabled={svcBusy}
                        className={svcPicked.state === "running" ? "btn-danger" : "btn-accent"}
                      />
                    )}
                  <button className="btn btn-ghost" onClick={() => setSvcPicked(null)}>
                    {t("tools.svcDeselect")}
                  </button>
                </div>
              )}

              <div className="dtable-head" style={{ gridTemplateColumns: SVC_COLS }}>
                <span>{t("tools.svcColName")}</span>
                <span>{t("tools.svcColService")}</span>
                <span>{t("tools.svcColState")}</span>
                <span>{t("tools.svcColStart")}</span>
                <span className="text-right">{t("tools.svcColAction")}</span>
              </div>
              <div className="write-pane-rows" data-svc-list="" ref={svcListRef}>
                <VirtualRows
                  items={services}
                  rowHeight={SVC_ROW_H}
                  gap={0}
                  scrollerRef={svcListRef}
                  remeasureKey={`${svcPicked?.name ?? ""}`}
                  rowKey={(svc) => svc.name}
                  renderRow={(svc) => {
                    // 驱动档与关键服务不许降档，行内就不给开关——点了只会拿到
                    // 后端一句拒，按钮摆在那里本身就是误导。关键服务只许升不许降，
                    // 而它已经是「自动」，实际没有可改的方向，所以整类都不给。
                    const canToggleStart =
                      svc.start_type !== "boot" &&
                      svc.start_type !== "system" &&
                      !svc.critical;
                    return (
                      // 行内要嵌开关，行不能再是 <button>（按钮套按钮非法）。
                    <div
                      role="button"
                      tabIndex={0}
                      style={{ height: SVC_CARD_H, gridTemplateColumns: SVC_COLS }}
                      className="dtable-row row-hover"
                      title={svc.binary_path || svc.name}
                      onClick={() => {
                        setSvcPicked(svc);
                        setSvcMsg(null);
                      }}
                      onKeyDown={(e) => {
                        if (e.key !== "Enter" && e.key !== " ") return;
                        e.preventDefault();
                        setSvcPicked(svc);
                        setSvcMsg(null);
                      }}
                      onContextMenu={(e) => openSvcMenu(e, svc)}
                      data-svc-row=""
                      data-svc-focus={
                        svcFocus && (svc.image ?? "") === svcFocus ? "1" : undefined
                      }
                      data-picked={svcPicked?.name === svc.name ? "1" : undefined}
                    >
                      <span className="dtable-cell flex items-center gap-1.5">
                        <span className="truncate text-primary">
                          {svc.display_name || svc.name}
                        </span>
                        {svc.critical && (
                          <span className="badge shrink-0 text-warning" data-svc-critical="">
                            {t("tools.svcCriticalBadge")}
                          </span>
                        )}
                      </span>
                      <span className="dtable-cell font-mono text-tertiary" title={svc.name}>
                        {svc.name}
                      </span>
                      <span className="dtable-cell">
                        <span className={`badge ${stateClass(svc.state)}`}>
                          {t(`tools.svcState.${svc.state}`)}
                        </span>
                      </span>
                      <span className="dtable-cell">
                        <span
                          className={`badge ${
                            svc.start_type === "disabled" ? "text-danger" : "text-tertiary"
                          }`}
                        >
                          {t(`tools.svcStart.${svc.start_type}`)}
                        </span>
                      </span>
                      <span className="dtable-actions">
                        {canToggleStart && (
                          <button
                            type="button"
                            className="chip shrink-0"
                            disabled={svcBusy}
                            title={t("tools.svcStartToggleHint")}
                            onClick={(e) => {
                              e.stopPropagation();
                              void applyServiceStartType(svc, svc.start_type === "disabled");
                            }}
                            data-svc-start-toggle=""
                          >
                            {svc.start_type === "disabled"
                              ? t("tools.svcStartRestore")
                              : t("tools.svcStartDisable")}
                          </button>
                        )}
                      </span>
                    </div>
                    );
                  }}
                />
              </div>
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "firewall") {
    const profileText = (mask: number) => {
      const parts = [1, 2, 4]
        .filter((m) => mask & m)
        .map((m) => t(`tools.fwProfile.${m === 1 ? "domain" : m === 2 ? "private" : "public"}`));
      return parts.length === 0 ? t("tools.fwProfile.none") : parts.join(" + ");
    };
    const allRules = fw?.rules ?? [];
    const scopes = fw?.scopes ?? [];
    const needle = fwFilter.trim().toLowerCase();
    const matches = (rule: FirewallRule) =>
      !needle ||
      `${rule.name} ${rule.group} ${rule.app} ${rule.service}`.toLowerCase().includes(needle);
    const rules = allRules.filter(matches);
    const scopeStateText = (scope: FirewallScope) =>
      scope.enabled === scope.rules
        ? t("tools.fwState.enabled")
        : scope.enabled === 0
          ? t("tools.fwState.disabled")
          : t("tools.fwState.partial");
    const scopeStateClass = (scope: FirewallScope) =>
      scope.enabled === scope.rules
        ? "text-success"
        : scope.enabled === 0
          ? "text-tertiary"
          : "text-warning";
    // One button does one thing: unless the scope is already fully on, it turns
    // everything on; once it is, it turns everything off again.
    const targetEnabled = fwPicked ? fwPicked.enabled !== fwPicked.rules : true;
    const FW_SCOPE_COLS = "minmax(0, 1.5fr) minmax(0, 1.2fr) 70px";
    const FW_RULE_COLS = "minmax(0, 1.3fr) minmax(0, 1fr) 150px 52px 52px 60px";
    const openScopeMenu = (event: ReactMouseEvent, scope: FirewallScope) => {
      setFwPicked(scope);
      setFwMsg(null);
      const label = scope.label || t("tools.fwNoProgram");
      const turnOn = scope.enabled !== scope.rules;
      const appNeedle =
        scope.kind === "group"
          ? scope.label
          : scope.id.startsWith("app:")
            ? (scope.id.slice(4).split(/[\\/]/).pop() ?? "")
            : scope.label;
      const items: ContextMenuItem[] = [
        {
          key: "view-rules",
          label: t("tools.ctxViewRules"),
          onSelect: () => {
            setFwFilter(appNeedle);
            setFwTab("rule");
          },
        },
        {
          key: "toggle-scope",
          label: `${turnOn ? t("tools.fwEnableAction") : t("tools.fwDisableAction")}…`,
          danger: !turnOn,
          disabled: fwBusy,
          onSelect: () => setFwPicked(scope),
        },
        {
          key: "copy-label",
          label: t("tools.ctxCopyName"),
          icon: Copy,
          separatorBefore: true,
          disabled: !scope.label,
          onSelect: () => copyField(scope.label),
        },
      ];
      openRowMenu(event, "firewall-scope", label, items);
    };

    const openRuleMenu = (event: ReactMouseEvent, rule: FirewallRule) => {
      const ports = t("tools.fwPorts", {
        protocol: rule.protocol,
        local: rule.local_ports === "any" ? t("tools.fwPortAny") : rule.local_ports,
        remote: rule.remote_ports === "any" ? t("tools.fwPortAny") : rule.remote_ports,
      });
      const items: ContextMenuItem[] = [
        {
          key: "copy-name",
          label: t("tools.ctxCopyName"),
          icon: Copy,
          onSelect: () => copyField(rule.name),
        },
        {
          key: "copy-ports",
          label: t("tools.ctxCopyPorts"),
          icon: Copy,
          onSelect: () => copyField(ports),
        },
        {
          key: "copy-app",
          label: t("tools.ctxCopyPath"),
          icon: Copy,
          disabled: !rule.app,
          onSelect: () => copyField(rule.app),
        },
      ];
      openRowMenu(event, "firewall-rule", rule.name, items);
    };

    return (
      <div className="write-shell">
        <DetailHeader title={t("tools.firewall")} subtitle={t("tools.firewallSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card write-pane">
          <div className="mb-4 flex shrink-0 items-center justify-between">
            <div className="flex min-w-0 items-center gap-3">
              <span className="truncate text-footnote text-tertiary" data-fw-count="">
                {loading && !fw
                  ? ""
                  : t("tools.fwCount", {
                      scopes: scopes.length,
                      rules: fw?.rules_total ?? 0,
                      enabled: fw?.rules_enabled ?? 0,
                    })}
              </span>
              <span className="badge flex items-center text-tertiary" data-fw-admin="">
                <Lock className="mr-1 h-3 w-3" />
                {t("tools.fwAdminBadge")}
              </span>
            </div>
            <div className="flex items-center gap-2">
              <div className="chipbar">
                <button
                  className={`chip ${fwTab === "scope" ? "chip-on" : ""}`}
                  onClick={() => setFwTab("scope")}
                >
                  {t("tools.fwTabScope")}
                </button>
                <button
                  className={`chip ${fwTab === "rule" ? "chip-on" : ""}`}
                  onClick={() => setFwTab("rule")}
                >
                  {t("tools.fwTabRule")}
                </button>
              </div>
              {fwTab === "rule" && <HelpTip text={t("tools.fwRuleHint")} />}
              <button
                className="btn btn-secondary"
                disabled={loading}
              >
                <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
                {t("tools.fwRefresh")}
              </button>
            </div>
          </div>

          {fw && (
            <div
              className={`mb-3 shrink-0 text-footnote ${
                fw.firewall_enabled ? "text-tertiary" : "text-warning"
              }`}
              data-fw-status=""
            >
              {t(fw.firewall_enabled ? "tools.fwStatusOn" : "tools.fwStatusOff", {
                profiles: profileText(fw.current_profiles),
              })}
            </div>
          )}

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading && !fw ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : allRules.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.fwEmpty")}</div>
          ) : fwTab === "scope" ? (
            <div className="write-pane-body">
              {fwMsg && (
                <div
                  className={`text-footnote ${fwMsg.ok ? "text-success" : "text-danger"}`}
                  data-fw-msg=""
                >
                  {fwMsg.text}
                </div>
              )}

              {fwPicked && (
                <div
                  className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                  data-fw-picked=""
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-footnote text-primary">
                      {t("tools.fwPicked", {
                        label: fwPicked.label || t("tools.fwNoProgram"),
                        enabled: fwPicked.enabled,
                        total: fwPicked.rules,
                      })}
                    </div>
                    <div className="text-footnote text-tertiary">
                      {fwPicked.enabled > 0 && fwPicked.enabled < fwPicked.rules
                        ? t("tools.fwPartialConsequence", {
                            enabled: fwPicked.enabled,
                            disabled: fwPicked.disabled,
                          })
                        : targetEnabled
                          ? t("tools.fwEnableConsequence", {
                              count: fwPicked.rules,
                              inbound: fwPicked.inbound,
                              outbound: fwPicked.outbound,
                            })
                          : t("tools.fwDisableConsequence", {
                              count: fwPicked.rules,
                              inbound: fwPicked.inbound,
                              outbound: fwPicked.outbound,
                            })}
                    </div>
                    {fwPicked.builtin && (
                      <div className="text-footnote text-warning" data-fw-builtin-warn="">
                        {t("tools.fwBuiltinNote", { count: fwPicked.rules })}
                      </div>
                    )}
                  </div>
                  <ConfirmButton
                    label={
                      fwBusy
                        ? t("tools.fwBusy")
                        : targetEnabled
                          ? t("tools.fwEnableAction")
                          : t("tools.fwDisableAction")
                    }
                    confirmLabel={
                      targetEnabled ? t("tools.fwConfirmEnable") : t("tools.fwConfirmDisable")
                    }
                    cancelLabel={t("tools.fwCancel")}
                    onConfirm={() => void setPickedScopeEnabled(targetEnabled)}
                    disabled={fwBusy}
                    className={targetEnabled ? "btn-accent" : "btn-danger"}
                  />
                  <button className="btn btn-ghost" onClick={() => setFwPicked(null)}>
                    {t("tools.fwDeselect")}
                  </button>
                </div>
              )}

              <div data-fw-list="">
                <div className="dtable-head" style={{ gridTemplateColumns: FW_SCOPE_COLS }}>
                  <span>{t("tools.fwColScope")}</span>
                  <span>{t("tools.fwColStats")}</span>
                  <span>{t("tools.fwColState")}</span>
                </div>
                <div className="write-pane-rows">
                  {scopes.map((scope) => (
                    <button
                      type="button"
                      key={scope.id}
                      className="dtable-row row-hover"
                      style={{ gridTemplateColumns: FW_SCOPE_COLS }}
                      onClick={() => {
                        setFwPicked(scope);
                        setFwMsg(null);
                      }}
                      onContextMenu={(event) => openScopeMenu(event, scope)}
                      data-fw-row=""
                      data-picked={fwPicked?.id === scope.id ? "1" : undefined}
                    >
                      <span className="dtable-cell flex items-center gap-2">
                        <Shield className="h-3.5 w-3.5 shrink-0 text-tertiary" aria-hidden="true" />
                        <span
                          className="truncate text-primary"
                          title={scope.label || t("tools.fwNoProgram")}
                        >
                          {scope.label || t("tools.fwNoProgram")}
                        </span>
                        {scope.builtin && (
                          <span className="badge shrink-0 text-warning" data-fw-builtin="">
                            {t("tools.fwBuiltinBadge")}
                          </span>
                        )}
                      </span>
                      <span
                        className="dtable-cell"
                        title={t("tools.fwScopeMeta", {
                          total: scope.rules,
                          enabled: scope.enabled,
                          inbound: scope.inbound,
                          outbound: scope.outbound,
                        })}
                      >
                        {t("tools.fwScopeMeta", {
                          total: scope.rules,
                          enabled: scope.enabled,
                          inbound: scope.inbound,
                          outbound: scope.outbound,
                        })}
                      </span>
                      <span className="dtable-cell">
                        <span className={`badge ${scopeStateClass(scope)}`}>
                          {scopeStateText(scope)}
                        </span>
                      </span>
                    </button>
                  ))}
                </div>
              </div>
            </div>
          ) : (
            <div className="write-pane-body">
              <div className="flex shrink-0 items-center gap-3">
                <input
                  className="input min-w-[200px] flex-1"
                  value={fwFilter}
                  onChange={(e) => setFwFilter(e.target.value)}
                  placeholder={t("tools.fwRuleFilter")}
                  data-fw-filter=""
                />
                <span className="text-footnote text-tertiary" data-fw-rule-count="">
                  {t("tools.fwRuleCount", { shown: rules.length, total: allRules.length })}
                </span>
              </div>
              {rules.length === 0 ? (
                // 「没有匹配的规则」有两种成因：筛选挡住了，或者这条目本来就没规则。
                // 前者必须能一键把筛选清掉，否则用户只能猜是不是自己输错了。
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                  <div className="text-body text-secondary">{t("tools.fwRuleEmpty")}</div>
                  {fwFilter.trim() !== "" && (
                    <button
                      type="button"
                      className="btn btn-sm btn-secondary"
                      onClick={() => setFwFilter("")}
                    >
                      {t("tools.fwRuleClearFilter")}
                    </button>
                  )}
                </div>
              ) : (
                <div data-fw-rule-list="">
                  <div className="dtable-head" style={{ gridTemplateColumns: FW_RULE_COLS }}>
                    <span>{t("tools.fwRuleColName")}</span>
                    <span>{t("tools.fwRuleColGroup")}</span>
                    <span>{t("tools.fwRuleColPorts")}</span>
                    <span>{t("tools.fwRuleColDirection")}</span>
                    <span>{t("tools.fwRuleColAction")}</span>
                    <span>{t("tools.fwRuleColState")}</span>
                  </div>
                  <div className="write-pane-rows">
                    {rules.map((rule, index) => (
                      <div
                        key={`${rule.scope}|${rule.name}|${rule.direction}|${index}`}
                        className="dtable-row row-hover"
                        style={{ gridTemplateColumns: FW_RULE_COLS }}
                        data-fw-rule-row=""
                        onContextMenu={(event) => openRuleMenu(event, rule)}
                      >
                        <span className="dtable-cell text-primary" title={rule.name}>
                          {rule.name}
                        </span>
                        <span
                          className="dtable-cell"
                          title={rule.group || rule.app || t("tools.fwRuleNoGroup")}
                        >
                          {rule.group || rule.app || t("tools.fwRuleNoGroup")}
                        </span>
                        <span
                          className="dtable-cell font-mono"
                          title={t("tools.fwPorts", {
                            protocol: rule.protocol,
                            local:
                              rule.local_ports === "any"
                                ? t("tools.fwPortAny")
                                : rule.local_ports,
                            remote:
                              rule.remote_ports === "any"
                                ? t("tools.fwPortAny")
                                : rule.remote_ports,
                          })}
                        >
                          {t("tools.fwPorts", {
                            protocol: rule.protocol,
                            local:
                              rule.local_ports === "any"
                                ? t("tools.fwPortAny")
                                : rule.local_ports,
                            remote:
                              rule.remote_ports === "any"
                                ? t("tools.fwPortAny")
                                : rule.remote_ports,
                          })}
                        </span>
                        <span className="dtable-cell">
                          <span className="badge text-tertiary">
                            {rule.direction === "in" ? t("tools.fwDirIn") : t("tools.fwDirOut")}
                          </span>
                        </span>
                        <span className="dtable-cell">
                          <span
                            className={`badge ${
                              rule.action === "allow" ? "text-secondary" : "text-warning"
                            }`}
                          >
                            {rule.action === "allow"
                              ? t("tools.fwActionAllow")
                              : t("tools.fwActionBlock")}
                          </span>
                        </span>
                        <span className="dtable-cell">
                          <span className={`badge ${rule.enabled ? "text-success" : "text-tertiary"}`}>
                            {rule.enabled ? t("tools.fwState.enabled") : t("tools.fwState.disabled")}
                          </span>
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "systemInfo") {
    const dash = (v: string) => (v && v.trim() ? v : "—");
    const groups = systemInfo
      ? [
          {
            title: t("tools.sysGroupSystem"),
            rows: [
              { label: t("tools.sysComputerName"), value: dash(systemInfo.computer_name) },
              { label: t("tools.sysOsName"), value: dash(systemInfo.os_name) },
              { label: t("tools.sysOsVersion"), value: dash(systemInfo.os_version) },
              { label: t("tools.sysOsBuild"), value: dash(systemInfo.os_build) },
              { label: t("tools.sysArchitecture"), value: dash(systemInfo.architecture) },
            ],
          },
          {
            title: t("tools.sysGroupCpu"),
            rows: [
              { label: t("tools.sysCpuName"), value: dash(systemInfo.cpu_name) },
              {
                label: t("tools.sysCpuCores"),
                value: systemInfo.cpu_cores > 0 ? String(systemInfo.cpu_cores) : "—",
              },
            ],
          },
          {
            title: t("tools.sysGroupMemory"),
            rows: [
              {
                label: t("tools.sysMemory"),
                value:
                  systemInfo.memory_total_bytes > 0
                    ? formatBytes(systemInfo.memory_total_bytes)
                    : "—",
              },
              {
                label: t("tools.sysDisk"),
                value:
                  systemInfo.disk_total_bytes > 0
                    ? `${formatBytes(systemInfo.disk_free_bytes)} / ${formatBytes(
                        systemInfo.disk_total_bytes
                      )}`
                    : "—",
              },
            ],
          },
        ]
      : [];

    return (
      <div>
        <DetailHeader title={t("tools.systemInfo")} subtitle={t("tools.sysSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <HardwareTabs current={view} onSelect={setView} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadSystemInfo()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.sysRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : !systemInfo ? (
            <div className="text-body text-secondary">{t("tools.sysEmpty")}</div>
          ) : (
            <div className="flex flex-col gap-6">
              {groups.map((group) => (
                <div key={group.title} className="flex flex-col gap-2">
                  <div className="text-footnote font-medium uppercase tracking-wide text-secondary">
                    {group.title}
                  </div>
                  <div className="flex flex-col rounded-lg border border-border">
                    {group.rows.map((row, i) => (
                      <div
                        key={row.label}
                        className={`flex items-center justify-between gap-4 px-4 py-2.5 row-hover ${
                          i > 0 ? "border-t border-border" : ""
                        }`}
                      >
                        <span className="text-body text-secondary">{row.label}</span>
                        <span className="truncate text-right text-body text-primary">
                          {row.value}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    );
  }

  if (view === "disks") {
    const usageClass = (pct: number) =>
      pct >= 90 ? "bg-danger" : pct >= 70 ? "bg-warning" : "bg-success";
    return (
      <div>
        <DetailHeader title={t("tools.disks")} subtitle={t("tools.disksSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <HardwareTabs current={view} onSelect={setView} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadVolumes()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.disksRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : volumes.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.disksEmpty")}</div>
          ) : (
            <div className="flex flex-col gap-3">
              {volumes.map((v) => {
                const used = v.total_bytes > 0 ? v.total_bytes - v.free_bytes : 0;
                const pct = v.total_bytes > 0 ? Math.round((used / v.total_bytes) * 100) : 0;
                const meta = [v.filesystem, t(`tools.diskType.${v.drive_type}`)]
                  .filter((x) => x && x.trim())
                  .join(" · ");
                return (
                  <div
                    key={v.root}
                    className="flex flex-col gap-2 rounded-lg border border-border px-4 py-3 row-hover"
                  >
                    <div className="flex items-center justify-between gap-3">
                      <div className="min-w-0">
                        <div className="truncate text-body text-primary">
                          {v.label || v.root}
                          <span className="ml-2 font-mono text-footnote text-tertiary">{v.root}</span>
                        </div>
                        <div className="truncate text-footnote text-secondary">{meta}</div>
                      </div>
                      {v.total_bytes > 0 && (
                        <span className="whitespace-nowrap text-footnote text-secondary">
                          {formatBytes(v.free_bytes)} / {formatBytes(v.total_bytes)}
                        </span>
                      )}
                    </div>
                    {v.total_bytes > 0 ? (
                      <div className="flex items-center gap-2">
                        <div className="h-1.5 w-full rounded-full bg-border">
                          <div
                            className={`h-1.5 rounded-full ${usageClass(pct)}`}
                            style={{ width: `${pct}%` }}
                          />
                        </div>
                        <span className="w-10 text-right text-footnote text-tertiary">{pct}%</span>
                      </div>
                    ) : (
                      <div className="text-footnote text-tertiary">{t("tools.diskNoMedia")}</div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    );
  }

  if (view === "envVars") {
    const groups = [
      {
        scope: "user",
        label: t("tools.envScopeUser"),
        items: envVars.filter((v) => v.scope === "user"),
      },
      {
        scope: "system",
        label: t("tools.envScopeSystem"),
        items: envVars.filter((v) => v.scope === "system"),
      },
    ];
    return (
      <div>
        <DetailHeader title={t("tools.envVars")} subtitle={t("tools.envSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadEnvVars()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.envRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : envVars.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.envEmpty")}</div>
          ) : (
            <div className="flex flex-col gap-5">
              {groups.map((g) =>
                g.items.length === 0 ? null : (
                  <div key={g.scope} className="flex flex-col gap-2">
                    <div className="text-footnote font-medium uppercase tracking-wide text-secondary">
                      {g.label} · {g.items.length}
                    </div>
                    <div className="rounded-lg border border-border">
                      <div
                        className="dtable-head"
                        style={{ gridTemplateColumns: "180px minmax(0, 1fr)" }}
                      >
                        <span>{t("tools.envColName")}</span>
                        <span>{t("tools.envColValue")}</span>
                      </div>
                      {g.items.map((v) => (
                        <div
                          key={v.name}
                          className="dtable-row row-hover"
                          style={{ gridTemplateColumns: "180px minmax(0, 1fr)" }}
                          data-env-row={v.name}
                          onContextMenu={(event) =>
                            openRowMenu(event, "env", v.name, [
                              {
                                key: "copy-name",
                                label: t("tools.ctxCopyName"),
                                icon: Copy,
                                onSelect: () => copyField(v.name),
                              },
                              {
                                key: "copy-value",
                                label: t("tools.ctxCopyValue"),
                                icon: Copy,
                                disabled: !v.value,
                                onSelect: () => copyField(v.value),
                              },
                              {
                                key: "copy-line",
                                label: t("tools.ctxCopyLine"),
                                icon: Copy,
                                onSelect: () => copyField(`${v.name}=${v.value}`),
                              },
                            ])
                          }
                        >
                          <span className="dtable-cell font-mono text-primary">{v.name}</span>
                          <span className="dtable-cell font-mono" title={v.value || "—"}>
                            {v.value || "—"}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                )
              )}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "fonts") {
    const groups = [
      {
        scope: "system",
        label: t("tools.fontScopeSystem"),
        items: fonts.filter((f) => f.scope === "system"),
      },
      {
        scope: "user",
        label: t("tools.fontScopeUser"),
        items: fonts.filter((f) => f.scope === "user"),
      },
    ];
    return (
      <div>
        <DetailHeader title={t("tools.fonts")} subtitle={t("tools.fontsSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadFonts()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.fontsRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : fonts.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.fontsEmpty")}</div>
          ) : (
            <div className="flex flex-col gap-5">
              {groups.map((g) =>
                g.items.length === 0 ? null : (
                  <div key={g.scope} className="flex flex-col gap-2">
                    <div className="text-footnote font-medium uppercase tracking-wide text-secondary">
                      {g.label} · {g.items.length}
                    </div>
                    <div className="rounded-lg border border-border">
                      <div
                        className="dtable-head"
                        style={{ gridTemplateColumns: "minmax(0, 1fr) minmax(160px, 0.8fr)" }}
                      >
                        <span>{t("tools.fontColName")}</span>
                        <span>{t("tools.fontColFile")}</span>
                      </div>
                      {g.items.map((f) => (
                        <div
                          key={f.name}
                          className="dtable-row row-hover"
                          style={{ gridTemplateColumns: "minmax(0, 1fr) minmax(160px, 0.8fr)" }}
                          data-font-row={f.name}
                          onContextMenu={(event) =>
                            openRowMenu(event, "font", f.name, [
                              {
                                key: "copy-name",
                                label: t("tools.ctxCopyName"),
                                icon: Copy,
                                onSelect: () => copyField(f.name),
                              },
                              {
                                key: "copy-file",
                                label: t("tools.ctxCopyFile"),
                                icon: Copy,
                                disabled: !f.file,
                                onSelect: () => copyField(f.file),
                              },
                            ])
                          }
                        >
                          <span className="dtable-cell text-primary">{f.name}</span>
                          <span className="dtable-cell font-mono" title={f.file || "—"}>
                            {f.file || "—"}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                )
              )}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "tasks") {
    const TASK_COLS = "minmax(0, 1.1fr) minmax(120px, 1fr) 76px 104px 82px";
    const stateClass = (s: string) =>
      s === "Running"
        ? "text-success"
        : s === "Queued"
          ? "text-warning"
          : s === "Disabled"
            ? "text-tertiary"
            : "text-secondary";
    const openTaskMenu = (event: ReactMouseEvent, task: ScheduledTask) => {
      setTaskPicked(task);
      setTaskMsg(null);
      const items: ContextMenuItem[] = [
        {
          key: "toggle-enabled",
          label: task.enabled ? t("tools.ctxDisableTask") : t("tools.ctxEnableTask"),
          disabled: taskBusy || task.needs_admin,
          onSelect: () => void applyTaskEnabled(task, !task.enabled),
        },
        {
          key: "run-now",
          label: t("tools.ctxRunTask"),
          disabled: taskBusy || task.needs_admin || !task.enabled,
          onSelect: () => void runTask(task),
        },
        {
          key: "copy-name",
          label: t("tools.ctxCopyName"),
          icon: Copy,
          separatorBefore: true,
          onSelect: () => copyField(task.name),
        },
        {
          key: "copy-path",
          label: t("tools.ctxCopyPath"),
          icon: Copy,
          onSelect: () => copyField(task.path),
        },
      ];
      openRowMenu(event, "task", task.name, items);
    };
    // 220 rows at ~59px each put a 13k-tall spacer in the page; the list scrolls
    // inside its own viewport, so only the visible window is rendered. Row height
    // must stay uniform for the spacer math: one line per cell, long paths ellipsized.
    return (
      <div className="write-shell">
        <DetailHeader title={t("tools.tasks")} subtitle={t("tools.tasksSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />        <div className="card write-pane">
          <div className="mb-4 flex shrink-0 items-center justify-between">
            <div className="flex min-w-0 items-center gap-3">
              <span className="truncate text-footnote text-tertiary" data-task-count="">
                {loading ? "" : t("tools.taskCount", { count: tasks.length })}
              </span>
            </div>
            <button
              className="btn btn-secondary"
              onClick={() => void loadTasks()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.tasksRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : tasks.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.tasksEmpty")}</div>
          ) : (
            <div className="write-pane-body">
              {taskFocusPath && (
                <div
                  className={`rounded-lg border px-3 py-2 text-footnote ${
                    tasks.some((task) => task.path === taskFocusPath)
                      ? "border-accent-line bg-accent-soft text-secondary"
                      : "border-border bg-surface-raised text-secondary"
                  }`}
                  data-task-focus-note=""
                >
                  {tasks.some((task) => task.path === taskFocusPath)
                    ? t("tools.taskFocusFrom", { path: taskFocusPath })
                    : t("tools.taskFocusMissing", { path: taskFocusPath })}
                </div>
              )}
              {taskMsg && (
                <div
                  className={`text-footnote ${taskMsg.ok ? "text-success" : "text-danger"}`}
                  data-task-msg=""
                >
                  {taskMsg.text}
                </div>
              )}

              <DeedCard
                kind="task"
                ledger={taskDeeds}
                open={taskDeedsOpen}
                onToggle={() => setTaskDeedsOpen((open) => !open)}
              />

              {taskPicked && (
                <div
                  className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                  data-task-picked=""
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-footnote text-primary">
                      {t("tools.taskPicked", { name: taskPicked.name })}
                    </div>
                    <div className="text-footnote text-tertiary">
                      {taskPicked.enabled
                        ? t("tools.taskConsequenceDisable")
                        : t("tools.taskConsequenceEnable")}
                    </div>
                    <div className="text-footnote text-tertiary">
                      {t("tools.taskConsequenceRun")}
                    </div>
                    {taskPicked.needs_admin && (
                      <div className="text-footnote text-warning" data-task-admin="">
                        {t("tools.taskOwnerWarn", { owner: taskPicked.owner })}
                      </div>
                    )}
                  </div>
                  <ConfirmButton
                    label={
                      taskBusy
                        ? t("tools.taskBusy")
                        : taskPicked.enabled
                          ? t("tools.taskDisable")
                          : t("tools.taskEnable")
                    }
                    confirmLabel={
                      taskPicked.enabled
                        ? t("tools.taskConfirmDisable")
                        : t("tools.taskConfirmEnable")
                    }
                    cancelLabel={t("tools.taskCancel")}
                    onConfirm={() => void setPickedTaskEnabled(!taskPicked.enabled)}
                    disabled={taskBusy}
                    className={taskPicked.enabled ? "btn-danger" : "btn-accent"}
                  />
                  {taskPicked.enabled && (
                    <ConfirmButton
                      label={t("tools.taskRun")}
                      confirmLabel={t("tools.taskConfirmRun")}
                      cancelLabel={t("tools.taskCancel")}
                      onConfirm={() => void runPickedTask()}
                      disabled={taskBusy}
                      className="btn-secondary"
                    />
                  )}
                  <button
                    className="btn btn-ghost"
                    onClick={() => {
                      setTaskPicked(null);
                      setTaskMsg(null);
                    }}
                  >
                    {t("tools.taskDeselect")}
                  </button>
                </div>
              )}

              <div
                className="dtable-head"
                style={{ gridTemplateColumns: TASK_COLS }}
                data-task-head=""
              >
                <span>{t("tools.taskColName")}</span>
                <span>{t("tools.taskColPath")}</span>
                <span>{t("tools.taskColState")}</span>
                <span>{t("tools.taskColOwner")}</span>
                <span className="text-right">{t("tools.taskColAction")}</span>
              </div>
              <div className="write-pane-rows" data-task-list="" ref={taskListRef}>
                <VirtualRows
                  items={tasks}
                  rowHeight={TASK_ROW_H}
                  scrollerRef={taskListRef}
                  remeasureKey={`${taskPicked?.path ?? ""}`}
                  rowKey={(task) => task.path}
                  renderRow={(task) => (
                    // 行内要嵌一个开关，行本身就不能是 <button>（按钮套按钮非法，
                    // 点击也会互相吞）。键盘 Enter/Space 与鼠标点击走同一件事。
                    <div
                      key={task.path}
                      role="button"
                      tabIndex={0}
                      style={{ gridTemplateColumns: TASK_COLS }}
                      className="dtable-row row-hover"
                      onClick={() => {
                        setTaskPicked(task);
                        setTaskMsg(null);
                      }}
                      onKeyDown={(e) => {
                        if (e.key !== "Enter" && e.key !== " ") return;
                        e.preventDefault();
                        setTaskPicked(task);
                        setTaskMsg(null);
                      }}
                      onContextMenu={(e) => openTaskMenu(e, task)}
                      data-task-row=""
                      data-task-focus={
                        taskFocusPath && task.path === taskFocusPath ? "1" : undefined
                      }
                      data-picked={taskPicked?.path === task.path ? "1" : undefined}
                    >
                      <span className="dtable-cell text-primary">{task.name}</span>
                      <span className="dtable-cell font-mono" title={task.path}>
                        {task.path}
                      </span>
                      <span className={`dtable-cell ${stateClass(task.state)}`}>
                        {t(`tools.taskState.${task.state}`)}
                      </span>
                      <span className="dtable-cell flex items-center gap-1">
                        <span className="truncate">{task.owner}</span>
                        {task.needs_admin && <Lock className="h-3.5 w-3.5 shrink-0 text-tertiary" />}
                      </span>
                      <span className="dtable-actions">
                        {task.needs_admin ? (
                          <span
                            className="badge shrink-0 text-tertiary"
                            title={t("tools.taskOwnerWarn", { owner: task.owner })}
                            data-task-locked=""
                          >
                            {t("tools.taskNeedsAdmin")}
                          </span>
                        ) : (
                          <button
                            type="button"
                            className="chip shrink-0"
                            disabled={taskBusy}
                            onClick={(e) => {
                              e.stopPropagation();
                              void applyTaskEnabled(task, !task.enabled);
                            }}
                            data-task-toggle=""
                          >
                            {task.enabled ? t("tools.taskDisable") : t("tools.taskEnable")}
                          </button>
                        )}
                      </span>
                    </div>
                  )}
                />
              </div>
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "power") {
    const POWER_COLS = "minmax(0, 1fr) 280px 96px";
    return (
      <div className="write-shell">
        <DetailHeader title={t("tools.powerSchemes")} subtitle={t("tools.powerSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card write-pane">
          <div className="mb-4 flex shrink-0 items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadPowerSchemes()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.powerRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : powerSchemes.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.powerEmpty")}</div>
          ) : (
            <div className="write-pane-body">
              {powerMsg && (
                <div
                  className={`text-footnote ${powerMsg.ok ? "text-success" : "text-danger"}`}
                  data-power-msg=""
                >
                  {powerMsg.text}
                </div>
              )}

              {powerPicked && (
                <div
                  className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                  data-power-picked=""
                >
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-footnote text-primary">
                      {t("tools.powerPicked", { name: powerPicked.name })}
                    </div>
                    <div className="text-footnote text-tertiary">
                      {powerPicked.active ? t("tools.powerAlreadyActive") : t("tools.powerActivateWarn")}
                    </div>
                  </div>
                  {!powerPicked.active && (
                    <ConfirmButton
                      label={powerBusy ? t("tools.powerBusy") : t("tools.powerActivate")}
                      confirmLabel={t("tools.powerConfirmActivate")}
                      cancelLabel={t("tools.powerActivateCancel")}
                      onConfirm={() => void activatePickedScheme()}
                      disabled={powerBusy}
                      className="btn-accent"
                    />
                  )}
                  <button className="btn btn-ghost" onClick={() => setPowerPicked(null)}>
                    {t("tools.powerDeselect")}
                  </button>
                </div>
              )}

              <div className="dtable-head" style={{ gridTemplateColumns: POWER_COLS }} data-power-head="">
                <span>{t("tools.powerColName")}</span>
                <span>{t("tools.powerColGuid")}</span>
                <span>{t("tools.powerColStatus")}</span>
              </div>
              <div className="write-pane-rows" data-power-list="">
                {powerSchemes.map((scheme) => (
                  <button
                    type="button"
                    key={scheme.guid}
                    className="dtable-row row-hover"
                    style={{ gridTemplateColumns: POWER_COLS }}
                    onClick={() => {
                      setPowerPicked(scheme);
                      setPowerMsg(null);
                    }}
                    onContextMenu={(event) => {
                      setPowerPicked(scheme);
                      setPowerMsg(null);
                      openRowMenu(event, "power", scheme.name, [
                        {
                          key: "activate",
                          label: t("tools.ctxActivatePower"),
                          disabled: scheme.active || powerBusy,
                          onSelect: () => void activateScheme(scheme),
                        },
                        {
                          key: "copy-name",
                          label: t("tools.ctxCopyName"),
                          icon: Copy,
                          separatorBefore: true,
                          onSelect: () => copyField(scheme.name),
                        },
                        {
                          key: "copy-guid",
                          label: t("tools.ctxCopyGuid"),
                          icon: Copy,
                          onSelect: () => copyField(scheme.guid),
                        },
                      ]);
                    }}
                    data-power-row=""
                    data-picked={powerPicked?.guid === scheme.guid ? "1" : undefined}
                  >
                    <span className="dtable-cell text-primary">{scheme.name}</span>
                    <span className="dtable-cell font-mono" title={scheme.guid}>
                      {scheme.guid}
                    </span>
                    <span className={`dtable-cell ${scheme.active ? "text-success" : "text-tertiary"}`}>
                      {scheme.active ? t("tools.powerActive") : t("tools.powerInactive")}
                    </span>
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "profiles") {
    const PROFILES_COLS = "minmax(0, 1fr) 280px minmax(0, 1fr) 100px";
    return (
      <div>
        <DetailHeader title={t("tools.userProfiles")} subtitle={t("tools.profilesSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadUserProfiles()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.profilesRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : profiles.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.profilesEmpty")}</div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: PROFILES_COLS }}>
                <span>{t("tools.profilesColAccount")}</span>
                <span>{t("tools.profilesColSid")}</span>
                <span>{t("tools.profilesColPath")}</span>
                <span>{t("tools.profilesColBuiltin")}</span>
              </div>
              {profiles.map((profile) => (
                <div
                  key={profile.sid}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: PROFILES_COLS }}
                  onContextMenu={(event) =>
                    openRowMenu(event, "profile", profile.account, [
                      {
                        key: "copy-account",
                        label: t("tools.ctxCopyAccount"),
                        icon: Copy,
                        onSelect: () => copyField(profile.account),
                      },
                      {
                        key: "copy-sid",
                        label: t("tools.ctxCopySid"),
                        icon: Copy,
                        onSelect: () => copyField(profile.sid),
                      },
                      {
                        key: "copy-path",
                        label: t("tools.ctxCopyPath"),
                        icon: Copy,
                        disabled: !profile.image_path,
                        onSelect: () => copyField(profile.image_path),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell text-primary">{profile.account}</span>
                  <span className="dtable-cell font-mono" title={profile.sid}>
                    {profile.sid}
                  </span>
                  <span className="dtable-cell" title={profile.image_path}>
                    {profile.image_path}
                  </span>
                  <span className={`dtable-cell ${profile.builtin ? "text-success" : "text-tertiary"}`}>
                    {profile.builtin ? t("tools.profilesBuiltin") : t("tools.profilesUser")}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "updates") {
    const UPDATES_COLS = "160px minmax(0, 1fr) 140px minmax(0, 0.8fr)";
    return (
      <div>
        <DetailHeader title={t("tools.installedUpdates")} subtitle={t("tools.updatesSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadInstalledUpdates()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.updatesRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : updates.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.updatesEmpty")}</div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: UPDATES_COLS }}>
                <span>{t("tools.updatesColHotfix")}</span>
                <span>{t("tools.updatesColDescription")}</span>
                <span>{t("tools.updatesColDate")}</span>
                <span>{t("tools.updatesColBy")}</span>
              </div>
              {updates.map((update) => (
                <div
                  key={update.hotfix_id}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: UPDATES_COLS }}
                  onContextMenu={(event) =>
                    openRowMenu(event, "update", update.hotfix_id, [
                      {
                        key: "copy-hotfix",
                        label: t("tools.ctxCopyHotfix"),
                        icon: Copy,
                        onSelect: () => copyField(update.hotfix_id),
                      },
                      {
                        key: "copy-description",
                        label: t("tools.ctxCopyName"),
                        icon: Copy,
                        disabled: !update.description,
                        onSelect: () => copyField(update.description),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell font-mono text-primary">{update.hotfix_id}</span>
                  <span className="dtable-cell" title={update.description}>
                    {update.description}
                  </span>
                  <span className="dtable-cell">{update.installed_on}</span>
                  <span className="dtable-cell text-tertiary" title={update.installed_by}>
                    {update.installed_by}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "graphics") {
    const GRAPHICS_COLS = "minmax(0, 1fr) minmax(0, 1fr) 150px minmax(0, 1fr) 64px";
    return (
      <div>
        <DetailHeader title={t("tools.graphicsAdapters")} subtitle={t("tools.graphicsSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <HardwareTabs current={view} onSelect={setView} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadGraphicsAdapters()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.graphicsRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : graphicsAdapters.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.graphicsEmpty")}</div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: GRAPHICS_COLS }}>
                <span>{t("tools.graphicsColName")}</span>
                <span>{t("tools.graphicsColProcessor")}</span>
                <span>{t("tools.graphicsColDriver")}</span>
                <span>{t("tools.graphicsColMode")}</span>
                <span>{t("tools.graphicsColStatus")}</span>
              </div>
              {graphicsAdapters.map((adapter) => (
                <div
                  key={adapter.name}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: GRAPHICS_COLS }}
                  onContextMenu={(event) =>
                    openRowMenu(event, "graphics", adapter.name, [
                      {
                        key: "copy-name",
                        label: t("tools.ctxCopyName"),
                        icon: Copy,
                        onSelect: () => copyField(adapter.name),
                      },
                      {
                        key: "copy-driver",
                        label: t("tools.ctxCopyDriver"),
                        icon: Copy,
                        disabled: !adapter.driver_version,
                        onSelect: () => copyField(adapter.driver_version),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell text-primary">{adapter.name}</span>
                  <span className="dtable-cell" title={adapter.processor}>
                    {adapter.processor}
                  </span>
                  <span className="dtable-cell font-mono">{adapter.driver_version}</span>
                  <span className="dtable-cell" title={adapter.mode}>
                    {adapter.mode}
                  </span>
                  <span className={`dtable-cell ${adapter.status === "OK" ? "text-success" : "text-tertiary"}`}>
                    {adapter.status}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "diskDrives") {
    const DRIVES_COLS = "minmax(0, 1fr) 100px minmax(0, 1fr) 64px";
    return (
      <div>
        <DetailHeader title={t("tools.diskDrives")} subtitle={t("tools.diskDrivesSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <HardwareTabs current={view} onSelect={setView} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadDiskDrives()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.diskDrivesRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : diskDrives.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.diskDrivesEmpty")}</div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: DRIVES_COLS }}>
                <span>{t("tools.diskDrivesColModel")}</span>
                <span>{t("tools.diskDrivesColInterface")}</span>
                <span>{t("tools.diskDrivesColSerial")}</span>
                <span>{t("tools.diskDrivesColStatus")}</span>
              </div>
              {diskDrives.map((drive) => (
                <div
                  key={`${drive.model}-${drive.serial}`}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: DRIVES_COLS }}
                  onContextMenu={(event) =>
                    openRowMenu(event, "diskDrive", drive.model, [
                      {
                        key: "copy-model",
                        label: t("tools.ctxCopyName"),
                        icon: Copy,
                        onSelect: () => copyField(drive.model),
                      },
                      {
                        key: "copy-serial",
                        label: t("tools.ctxCopySerial"),
                        icon: Copy,
                        disabled: !drive.serial,
                        onSelect: () => copyField(drive.serial),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell text-primary">{drive.model}</span>
                  <span className="dtable-cell">{drive.interface}</span>
                  <span className="dtable-cell font-mono">{drive.serial}</span>
                  <span className={`dtable-cell ${drive.status === "OK" ? "text-success" : "text-tertiary"}`}>
                    {drive.status}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "memoryModules") {
    const MEMORY_COLS = "110px minmax(0, 1fr) minmax(0, 1fr) minmax(0, 0.7fr)";
    return (
      <div>
        <DetailHeader title={t("tools.memoryModules")} subtitle={t("tools.memoryModulesSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <HardwareTabs current={view} onSelect={setView} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadMemoryModules()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.memoryModulesRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : memoryModules.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.memoryModulesEmpty")}</div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: MEMORY_COLS }}>
                <span>{t("tools.memoryModulesColManufacturer")}</span>
                <span>{t("tools.memoryModulesColPartNumber")}</span>
                <span>{t("tools.memoryModulesColSerial")}</span>
                <span>{t("tools.memoryModulesColSlot")}</span>
              </div>
              {memoryModules.map((mod) => (
                <div
                  key={mod.slot || mod.serial}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: MEMORY_COLS }}
                  onContextMenu={(event) =>
                    openRowMenu(event, "memoryModule", mod.part_number || mod.slot, [
                      {
                        key: "copy-part",
                        label: t("tools.ctxCopyName"),
                        icon: Copy,
                        disabled: !mod.part_number,
                        onSelect: () => copyField(mod.part_number),
                      },
                      {
                        key: "copy-serial",
                        label: t("tools.ctxCopySerial"),
                        icon: Copy,
                        disabled: !mod.serial,
                        onSelect: () => copyField(mod.serial),
                      },
                      {
                        key: "copy-slot",
                        label: t("tools.ctxCopySlot"),
                        icon: Copy,
                        disabled: !mod.slot,
                        onSelect: () => copyField(mod.slot),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell">{mod.manufacturer}</span>
                  <span className="dtable-cell font-mono text-primary">{mod.part_number}</span>
                  <span className="dtable-cell font-mono">{mod.serial}</span>
                  <span className="dtable-cell">{mod.slot}</span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "networkShares") {
    const SHARES_COLS = "140px minmax(0, 1fr) minmax(0, 1fr) 64px";
    return (
      <div>
        <DetailHeader title={t("tools.networkShares")} subtitle={t("tools.networkSharesSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadNetworkShares()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.networkSharesRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : networkShares.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.networkSharesEmpty")}</div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: SHARES_COLS }}>
                <span>{t("tools.networkSharesColName")}</span>
                <span>{t("tools.networkSharesColPath")}</span>
                <span>{t("tools.networkSharesColDescription")}</span>
                <span>{t("tools.networkSharesColStatus")}</span>
              </div>
              {networkShares.map((share) => (
                <div
                  key={share.name}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: SHARES_COLS }}
                  onContextMenu={(event) =>
                    openRowMenu(event, "share", share.name, [
                      {
                        key: "copy-share",
                        label: t("tools.ctxCopyShareName"),
                        icon: Copy,
                        onSelect: () => copyField(share.name),
                      },
                      {
                        key: "copy-path",
                        label: t("tools.ctxCopyPath"),
                        icon: Copy,
                        disabled: !share.path,
                        onSelect: () => copyField(share.path),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell font-mono text-primary">{share.name}</span>
                  <span className="dtable-cell font-mono" title={share.path}>
                    {share.path}
                  </span>
                  <span className="dtable-cell" title={share.description}>
                    {share.description}
                  </span>
                  <span className={`dtable-cell ${share.status === "OK" ? "text-success" : "text-tertiary"}`}>
                    {share.status}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "monitors") {
    const MONITORS_COLS = "minmax(0, 1fr) minmax(0, 1fr) minmax(0, 0.6fr)";
    return (
      <div>
        <DetailHeader title={t("tools.monitors")} subtitle={t("tools.monitorsSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <HardwareTabs current={view} onSelect={setView} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadMonitors()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.monitorsRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : monitors.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.monitorsEmpty")}</div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: MONITORS_COLS }}>
                <span>{t("tools.monitorsColName")}</span>
                <span>{t("tools.monitorsColManufacturer")}</span>
                <span>{t("tools.monitorsColType")}</span>
              </div>
              {monitors.map((monitor) => (
                <div
                  key={`${monitor.name}-${monitor.kind}`}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: MONITORS_COLS }}
                  onContextMenu={(event) =>
                    openRowMenu(event, "monitor", monitor.name, [
                      {
                        key: "copy-name",
                        label: t("tools.ctxCopyName"),
                        icon: Copy,
                        onSelect: () => copyField(monitor.name),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell text-primary">{monitor.name}</span>
                  <span className="dtable-cell">{monitor.manufacturer}</span>
                  <span className="dtable-cell">{monitor.kind}</span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "netdiag") {
    const ms = (value: number | null) => (value === null ? "—" : `${value} ms`);
    // 目标名、失败分类、结论优先级、回归判定与折叠阈值都在 @/lib/diagReport：
    // 导出报告和这一页读同一份判断，界面说「没有变慢」时报告不会自己另说一套。
    const label = (key: string) => targetLabel(key, t);
    const errLabel = (kind: string | null) => errorLabel(kind, t);
    const verdict = t(diagVerdictKey(netDiag));
    const regressionLinesNow = netDiag ? regressionLines(netDiag, diagPrev, t) : [];
    // 只有「去哪儿看」真的存在时才给出口：网关和 DNS 都能在网卡页上核对到具体字段，
    // 某个站点连不上则没有确定去处，宁可不给按钮，也不把人领到一个帮不上忙的页面。
    const handoffOf = (probe: NetdiagProbe) => {
      if (probe.ok) return null;
      if (probe.name === "gateway")
        return { kind: "gateway" as const, value: netDiag?.gateway ?? "" };
      if (probe.error_kind === "dns" || probe.error_kind === "empty")
        return { kind: "dns" as const, value: "" };
      return null;
    };
    return (
      <div>
        <DetailHeader title={t("tools.netdiag")} subtitle={t("tools.netdiagSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <div className="flex items-center gap-2">
              {netDiag && (
                <button
                  className="btn btn-secondary"
                  onClick={() => void exportDiagReport()}
                  disabled={diagExportBusy}
                  title={t("tools.netdiagReportHint")}
                >
                  <Download className={`h-4 w-4 ${diagExportBusy ? "animate-pulse" : ""}`} />
                  {diagExportBusy ? t("tools.netdiagReportBusy") : t("tools.netdiagReport")}
                </button>
              )}
              <button
                className="btn btn-secondary"
                onClick={() => void loadNetDiag()}
                disabled={diagBusy}
              >
                <RefreshCw className={`h-4 w-4 ${diagBusy ? "animate-spin" : ""}`} />
                {diagBusy
                  ? t("tools.netdiagRunning")
                  : netDiag
                    ? t("tools.netdiagRerun")
                    : t("tools.netdiagRun")}
              </button>
            </div>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}
          {/* 存到哪儿必须写出来：报告是拿去别处用的，用户得知道文件在哪。 */}
          {diagSaved && (
            <div className="mb-3 text-footnote text-secondary">
              {t("tools.netdiagReportSaved")}{" "}
              <span className="select-all font-mono text-primary">{diagSaved}</span>
            </div>
          )}
          {diagExportError && (
            <div className="mb-3 text-footnote text-danger">
              {t("tools.netdiagReportFail")} · {diagExportError}
            </div>
          )}

          {!netDiag ? (
            <div className="text-body text-secondary">
              {diagBusy ? t("tools.netdiagRunning") : t("tools.netdiagEmpty")}
            </div>
          ) : (
            <>
              <div className="mb-4 grid grid-cols-3 gap-3">
                <div className="rounded-md border border-border px-4 py-3">
                  <div className="text-footnote text-secondary">{t("tools.netdiagGateway")}</div>
                  <div className="mt-1 truncate font-mono text-body text-primary">
                    {netDiag.gateway ?? t("tools.netdiagGatewayNone")}
                  </div>
                </div>
                <div className="rounded-md border border-border px-4 py-3">
                  <div className="truncate text-footnote text-secondary">
                    {/* On failure there is no "source" to name — every candidate failed,
                        and printing the last one would read as if it had answered. */}
                    {t("tools.netdiagEgress")}
                    {netDiag.egress.ip ? ` · ${netDiag.egress.source}` : ""}
                  </div>
                  <div
                    className={`mt-1 truncate font-mono text-body ${
                      netDiag.egress.ip ? "text-primary" : "text-danger"
                    }`}
                  >
                    {netDiag.egress.ip ?? t("tools.netdiagEgressFail")}
                  </div>
                  {netDiag.egress.ip ? (
                    netDiag.egress.attempts.length > 1 && (
                      <div className="mt-1 truncate text-footnote text-secondary">
                        {t("tools.netdiagEgressTried", {
                          list: netDiag.egress.attempts.join(" · "),
                        })}
                      </div>
                    )
                  ) : (
                    // Failure keeps both halves: the localized class and the raw text,
                    // and the whole tried chain lives in the tooltip so a single dead
                    // service never reads as "the egress is broken".
                    <div
                      className="mt-1 truncate text-footnote text-secondary"
                      title={netDiag.egress.attempts.join(" · ")}
                    >
                      {errLabel(netDiag.egress.error_kind)}
                      {netDiag.egress.error ? ` · ${netDiag.egress.error}` : ""}
                    </div>
                  )}
                </div>
                <div className="rounded-md border border-border px-4 py-3">
                  <div className="text-footnote text-secondary">{t("tools.netdiagCheckedAt")}</div>
                  <div className="mt-1 truncate font-mono text-body text-primary">
                    {new Date(netDiag.checked_at_ms).toLocaleTimeString()}
                  </div>
                </div>
              </div>

              {diagPrev && (
                // 一行说清「和上次比」：没有退化就明说没有，免得用户以为对比没做。
                <div className="mt-3 mb-2 flex flex-wrap items-baseline gap-x-2 gap-y-1 text-footnote">
                  <span className="text-secondary">
                    {t("tools.netdiagCompare", {
                      at: new Date(diagPrev.checked_at_ms).toLocaleTimeString(),
                    })}
                  </span>
                  {regressionLinesNow.length === 0 ? (
                    <span className="text-primary">{t("tools.netdiagCompareSame")}</span>
                  ) : (
                    <span className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                      {regressionLinesNow.map((item) => (
                        <span key={item.key} className={item.failed ? "text-danger" : "text-primary"}>
                          {item.label ? `${item.label} ` : ""}
                          {item.text}
                        </span>
                      ))}
                    </span>
                  )}
                </div>
              )}

              {repairReran && (
                <div className="mb-2 flex items-center gap-1.5 text-caption text-primary">
                  <RefreshCw className="h-3.5 w-3.5" />
                  {t("tools.netdiagRepairRerun")}
                </div>
              )}

              {(() => {
                // 修复区只在真的有失败时出现：没坏也列一排按钮，等于教人乱点。
                const plan = repairPlan(netDiag);
                if (plan.length === 0) return null;
                return (
                  <div className="mb-4 rounded-md border border-border">
                    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-2.5">
                      <div className="flex min-w-0 items-center gap-2">
                        <Wrench className="h-4 w-4 shrink-0 text-secondary" />
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5 text-footnote font-medium text-primary">
                            <span>{t("tools.netdiagRepairTitle")}</span>
                            <HelpTip
                              text={`${t("tools.netdiagRepairHint")} ${t("tools.netdiagRepairAdminNote")}`}
                            />
                          </div>
                        </div>
                      </div>
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          className="btn btn-ghost"
                          onClick={() => void elevateForRepair()}
                          disabled={repairElevating}
                          title={t("tools.netdiagRepairElevateHint")}
                        >
                          <Shield className="h-4 w-4" />
                          {repairElevating
                            ? t("tools.netdiagRepairElevating")
                            : t("tools.netdiagRepairElevate")}
                        </button>
                      </div>
                    </div>
                    {repairError && (
                      <div className="px-4 pt-2 text-footnote text-danger">{repairError}</div>
                    )}
                    <div className="flex flex-col">
                      {plan.map((id, i) => {
                        const outcome = repairOutcomes[id];
                        const busy = repairBusy === id;
                        const risky = REPAIR_RISKY.includes(id);
                        const stateText =
                          outcome?.status === "ok"
                            ? t("tools.netdiagRepairDone")
                            : outcome?.status === "needs_admin"
                              ? t("tools.netdiagRepairAdminBlocked")
                              : outcome?.status === "failed"
                                ? `${t("tools.netdiagRepairFailed")}${
                                    outcome.exit_code === null
                                      ? ""
                                      : ` · ${t("tools.netdiagRepairExit", { code: outcome.exit_code })}`
                                  }`
                                : null;
                        return (
                          <div
                            key={id}
                            className={`flex flex-wrap items-center justify-between gap-2 px-4 py-2 ${
                              i > 0 ? "border-t border-border" : ""
                            }`}
                          >
                            <div className="min-w-0">
                              <div className="flex flex-wrap items-baseline gap-x-2">
                                <span className="text-footnote text-primary">
                                  {t(`tools.netdiagRepairItem.${id}.name`)}
                                </span>
                                {outcome?.needs_reboot && (
                                  <span className="text-caption text-secondary">
                                    {t("tools.netdiagRepairReboot")}
                                  </span>
                                )}
                                <HelpTip text={t(`tools.netdiagRepairItem.${id}.hint`)} />
                              </div>
                              {outcome?.output && (
                                <div className="mt-1 max-w-[42rem] whitespace-pre-wrap break-words font-mono text-caption text-secondary">
                                  {outcome.output}
                                </div>
                              )}
                            </div>
                            <div className="flex shrink-0 items-center gap-2">
                              {stateText && (
                                <span
                                  className={`text-caption ${
                                    outcome?.status === "ok"
                                      ? "text-primary"
                                      : outcome?.status === "failed"
                                        ? "text-danger"
                                        : "text-secondary"
                                  }`}
                                >
                                  {stateText}
                                </span>
                              )}
                              {risky ? (
                                <ConfirmButton
                                  label={
                                    busy
                                      ? t("tools.netdiagRepairRunning")
                                      : t("tools.netdiagRepairRun")
                                  }
                                  confirmLabel={t("tools.netdiagRepairConfirm")}
                                  cancelLabel={t("tools.netdiagRepairCancel")}
                                  className="btn btn-secondary"
                                  confirmClassName="btn btn-danger"
                                  disabled={busy}
                                  onConfirm={() => void repairAction(id)}
                                />
                              ) : (
                                <button
                                  type="button"
                                  className="btn btn-secondary"
                                  disabled={busy}
                                  onClick={() => void repairAction(id)}
                                >
                                  {busy
                                    ? t("tools.netdiagRepairRunning")
                                    : t("tools.netdiagRepairRun")}
                                </button>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                );
              })()}

              <div className="flex flex-col">
                <div className="grid grid-cols-[1.1fr_1.6fr_80px_88px_88px] gap-4 border-b border-border px-4 py-2 text-footnote font-medium uppercase tracking-wide text-secondary">
                  <span className="flex items-center gap-1.5">
                    {t("tools.netdiagColTarget")}
                    <HelpTip text={t("tools.netdiagHint")} />
                  </span>
                  <span>{t("tools.netdiagColAddress")}</span>
                  <span className="text-right">{t("tools.netdiagColDns")}</span>
                  <span className="text-right">{t("tools.netdiagColConnect")}</span>
                  <span className="pl-3">{t("tools.netdiagColResult")}</span>
                </div>
                {netDiag.probes.map((probe, i) => {
                  const rowKey = `${probe.name}-${probe.host}`;
                  // A dual-stack name answers with a short list; showing only the head
                  // truncates the very address someone came here to copy.
                  const listed =
                    probe.addresses.length > 0
                      ? probe.addresses
                      : [`${probe.host}:${probe.port}`];
                  const rest = listed.length - 1;
                  const open = diagOpen.includes(rowKey);
                  return (
                    <div key={rowKey}>
                      <div
                        className={`grid grid-cols-[1.1fr_1.6fr_80px_88px_88px] items-center gap-4 px-4 py-2.5 row-hover ${
                          i > 0 ? "border-t border-border" : ""
                        }`}
                      >
                        <span className="truncate text-footnote text-primary">
                          {label(probe.name)}
                        </span>
                        <span className="flex min-w-0 items-center gap-2 font-mono text-footnote text-secondary">
                          <button
                            type="button"
                            title={t("tools.netdiagCopyHint")}
                            onClick={() => void copyDiagText(listed[0])}
                            className="min-w-0 truncate text-left hover:text-primary"
                          >
                            {diagCopied === listed[0]
                              ? t("tools.netdiagCopied")
                              : listed[0]}
                          </button>
                          {rest > 0 && (
                            <button
                              type="button"
                              aria-expanded={open}
                              onClick={() =>
                                setDiagOpen((prev) =>
                                  prev.includes(rowKey)
                                    ? prev.filter((k) => k !== rowKey)
                                    : [...prev, rowKey],
                                )
                              }
                              className="shrink-0 rounded-sm border border-border px-1.5 text-caption text-secondary hover:text-primary"
                            >
                              {open ? t("tools.netdiagFold") : `+${rest}`}
                            </button>
                          )}
                        </span>
                        <span className="text-right font-mono text-footnote text-secondary">
                          {probe.dns_ms === null ? t("tools.netdiagNoDns") : ms(probe.dns_ms)}
                        </span>
                        <span className="text-right font-mono text-footnote text-secondary">
                          {ms(probe.connect_ms)}
                          {slowdownOf(probe, diagPrev) !== null && (
                            // 行内只标回归值，不重复「变慢」两个字：那张汇总行已经说了。
                            <span className="block text-caption text-secondary">
                              ↑ +{slowdownOf(probe, diagPrev)}
                            </span>
                          )}
                        </span>
                        <span
                          className={`pl-3 text-footnote ${probe.ok ? "text-success" : "text-danger"}`}
                        >
                          {probe.ok ? t("tools.netdiagOk") : t("tools.netdiagFail")}
                        </span>
                      </div>
                      {open && (
                        // Same grid as the row, so the unfolded addresses sit under the
                        // address column instead of drifting to the left edge. The head
                        // address stays in the cell above; this lists only the rest.
                        <div className="grid grid-cols-[1.1fr_1.6fr_80px_88px_88px] gap-4 px-4 pb-2">
                          <span />
                          <span className="flex flex-col gap-1">
                            {listed.slice(1).map((addr) => (
                              <button
                                key={addr}
                                type="button"
                                title={t("tools.netdiagCopyHint")}
                                onClick={() => void copyDiagText(addr)}
                                className="w-fit text-left font-mono text-footnote text-secondary hover:text-primary"
                              >
                                {diagCopied === addr ? t("tools.netdiagCopied") : addr}
                              </button>
                            ))}
                          </span>
                        </div>
                      )}
                      {probe.error_kind && (
                        <div className="flex flex-wrap items-center gap-2 px-4 pb-2 text-footnote text-secondary">
                          <span className="min-w-0">
                            {errLabel(probe.error_kind)}
                            {probe.error ? ` · ${probe.error}` : ""}
                          </span>
                          {(() => {
                            const handoff = handoffOf(probe);
                            return handoff ? (
                              <button
                                type="button"
                                title={t("tools.netdiagGoAdapterHint")}
                                onClick={() => {
                                  setDiagHandoff(handoff);
                                  setNetTab("adapters");
                                  setView("network");
                                }}
                                className="shrink-0 rounded-sm border border-border px-1.5 text-caption text-secondary hover:text-primary"
                              >
                                {t("tools.netdiagGoAdapter")}
                              </button>
                            ) : null;
                          })()}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>

              <div className="mt-4 flex items-start gap-2 border-t border-border pt-3">
                <span className="text-footnote text-primary">{verdict}</span>
              </div>
            </>
          )}
        </div>
      </div>
    );
  }

  if (view === "uninstall") {
    return <UninstallView onBack={() => setView("grid")} />;
  }

  if (view === "network") {
    const adapterStatusClass = (s: string) =>
      s === "up" ? "text-success" : s === "down" ? "text-danger" : "text-tertiary";
    // Admin state is what the write path changes; oper state is what the cable and
    // the Wi-Fi link decide. Both read "down" when a connection is off, so the page
    // shows admin as the primary badge and oper beside it.
    const adapterAdminClass = (s: string) =>
      s === "up" ? "text-success" : s === "down" ? "text-tertiary" : "text-secondary";
    const adapterAdminText = (s: string) =>
      t(`tools.adapterAdmin.${["up", "down", "testing"].includes(s) ? s : "unknown"}`);
    const adapterStatusText = (s: string) =>
      t(`tools.adapterStatus.${["up", "down"].includes(s) ? s : "unknown"}`);
    // Only admin-up + oper-up + a default gateway can be carrying traffic right now;
    // that count is what decides whether turning one connection off drops the PC.
    // Admin state per row is already on every row, so the toolbar states only what
    // the list cannot: the total and how many of them are actually online.
    const carrying = adapters.filter(
      (a) => a.admin === "up" && a.status === "up" && a.gateways.length > 0
    );
    const adapterTargetEnabled = adapterPicked
      ? adapterPicked.admin !== "up"
      : true;
    // The consequence sentence names the addresses that actually stop working, so
    // it drops the link-local ones (fe80::, ::) — no program dials those, and they
    // are the longest string on the bar for no information.
    const pickedAddresses = (adapterPicked?.addresses ?? []).filter(
      (addr) => !/^fe80/i.test(addr) && addr !== "::" && addr !== ""
    );
    // Disabling the only connection that carries traffic is the one case where a
    // second click is not enough: it cuts the whole PC off, and the way back is
    // "open the app while offline". So that case asks for a typed word, and the
    // bar button opens the dialog instead of arming in place.
    const pickedIsLastOnline =
      !adapterTargetEnabled &&
      adapterPicked !== null &&
      carrying.length === 1 &&
      carrying[0].guid === adapterPicked.guid;
    // 诊断页带过来的线索只指向「哪一块配置值得先看」：网关按 IP 认网卡，
    // DNS 则认所有报了 DNS 服务器的网卡——谁配的谁是嫌疑，不在这里断定对错。
    const diagMatches = (a: AdapterInfo) =>
      diagHandoff === null
        ? false
        : diagHandoff.kind === "gateway"
          ? diagHandoff.value !== "" && a.gateways.includes(diagHandoff.value)
          : a.dns.length > 0;
    const diagMatched = adapters.filter(diagMatches).length;
    const portStateClass = (s: string) =>
      s === "listen"
        ? "text-success"
        : s === "established"
          ? "text-secondary"
          : s === "syn_sent" || s === "syn_received"
            ? "text-warning"
            : "text-tertiary";
    const portQueryText = portsQuery.trim().toLowerCase();
    const portMatches = (r: PortEntry) =>
      portQueryText.length === 0 ||
      r.process.toLowerCase().includes(portQueryText) ||
      r.local_addr.toLowerCase().includes(portQueryText) ||
      r.remote_addr.toLowerCase().includes(portQueryText) ||
      r.protocol.toLowerCase().includes(portQueryText) ||
      String(r.local_port).includes(portQueryText) ||
      String(r.remote_port).includes(portQueryText);
    const portsFiltered = portRows.filter(
      (r) => (portsFilter === "all" || r.state === portsFilter) && portMatches(r)
    );
    const portsListening = portRows.filter((r) => r.state === "listen").length;
    const portsConnected = portRows.filter((r) => r.state === "established").length;
    const portsOther = portRows.length - portsListening - portsConnected;
    const portsStuck = portRows.filter((r) => r.gone_for_ms >= PORT_STUCK_MS);
    const portsStuckMs = portsStuck.reduce((max, r) => Math.max(max, r.gone_for_ms), 0);
    // 「谁留下的」：同一个程序反复漏才有意义，所以按名字归集，叫不出名字的单独一档。
    const portsStuckNames = (() => {
      const byName = new Map<string, number>();
      for (const r of portsStuck) {
        const key = r.gone_owner_name || "";
        byName.set(key, (byName.get(key) ?? 0) + 1);
      }
      return [...byName.entries()]
        .sort((a, b) => b[1] - a[1])
        .map(([name, count]) =>
          name
            ? t("tools.portsStuckOne", { process: name, count })
            : t("tools.portsStuckNoName", { count }),
        )
        .join(t("tools.portsStuckSep"));
    })();
    const portStateRank = (state: string) =>
      state === "listen" ? 0 : state === "established" ? 1 : 2;
    const portsOrdered =
      portsSort === null
        ? portsFiltered
        : [...portsFiltered].sort((a, b) => {
            const dir = portsSort.dir === "asc" ? 1 : -1;
            let diff = 0;
            switch (portsSort.key) {
              case "port":
                diff = a.local_port - b.local_port;
                break;
              case "proto":
                diff = `${a.protocol} ${a.family}`.localeCompare(`${b.protocol} ${b.family}`);
                break;
              case "addr":
                diff = a.local_addr.localeCompare(b.local_addr);
                break;
              case "owner":
                diff =
                  a.process.toLowerCase().localeCompare(b.process.toLowerCase()) || a.pid - b.pid;
                break;
              case "state":
                diff = portStateRank(a.state) - portStateRank(b.state);
                break;
            }
            // Ties fall back to the port number so the list never reshuffles
            // between two renders with equal keys.
            return diff * dir || a.local_port - b.local_port;
          });
    const portGroups = (() => {
      const map = new Map<number, { pid: number; process: string; rows: PortEntry[] }>();
      for (const r of portsFiltered) {
        const g = map.get(r.pid) ?? { pid: r.pid, process: r.process, rows: [] as PortEntry[] };
        g.rows.push(r);
        map.set(r.pid, g);
      }
      const list = [...map.values()].map((g) => ({
        ...g,
        count: g.rows.length,
        listen: g.rows.filter((r) => r.state === "listen").length,
        established: g.rows.filter((r) => r.state === "established").length,
        ports: [...new Set(g.rows.map((r) => r.local_port))].sort((a, b) => a - b),
        terminable: g.rows.some((r) => r.terminable),
      }));
      if (portsGroupSort === null) {
        // Biggest holder first: that is the question this view answers.
        return list.sort(
          (a, b) => b.count - a.count || b.listen - a.listen || a.process.localeCompare(b.process)
        );
      }
      const dir = portsGroupSort.dir === "asc" ? 1 : -1;
      return list.sort((a, b) => {
        const diff =
          portsGroupSort.key === "count"
            ? a.count - b.count
            : portsGroupSort.key === "listen"
              ? a.listen - b.listen
              : `${a.process} ${a.pid}`
                  .toLowerCase()
                  .localeCompare(`${b.process} ${b.pid}`.toLowerCase());
        return diff * dir || b.count - a.count;
      });
    })();
    const pickedPorts = portsPicked ? portRows.filter((r) => r.pid === portsPicked.pid) : [];
    const pickedListen = pickedPorts.filter((r) => r.state === "listen").length;
    const renderChips = (list: string[]) =>
      list.length === 0 ? (
        <span className="text-footnote text-tertiary">—</span>
      ) : (
        <div className="flex flex-wrap gap-1">
          {list.map((a) => (
            <span
              key={a}
              className="badge font-mono"
            >
              {a}
            </span>
          ))}
        </div>
      );
    return (
      <div className="write-shell">
        <DetailHeader title={t("tools.network")} subtitle={t("tools.netSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card write-pane">
          <div className="mb-4 flex shrink-0 items-center justify-between">
            <div className="flex min-w-0 items-center gap-3">
              {/* Count is the least load-bearing item in this row and the list
                  already shows every connection: at 1024 it would only ever be
                  readable as "共 8 个连接 · 2 个正在…", so it yields whole rather
                  than truncating mid-phrase. */}
              <span className="hidden truncate text-footnote text-tertiary min-[1240px]:inline" data-net-count="">
                {netTab === "adapters"
                  ? adaptersBusy
                    ? ""
                    : t("tools.adapterCountFull", {
                        count: adapters.length,
                        carrying: carrying.length,
                      })
                  : ""}
              </span>
              {/* Standing notice, not an action: it yields before the toolbar's
                  own controls do. The bar sentence and the refusal message both
                  carry the same requirement, so dropping it at 1024 loses nothing. */}
              {netTab === "adapters" && (
                <span
                  className="badge hidden shrink-0 items-center whitespace-nowrap text-tertiary min-[1240px]:flex"
                  data-adapter-admin=""
                >
                  <Lock className="mr-1 h-3 w-3" />
                  {t("tools.adapterAdminBadge")}
                </span>
              )}
            </div>
            <div className="flex shrink-0 items-center gap-2">
              {/* The toolbar never wraps: at 1024 the middle text truncates and
                  these controls keep their full labels. */}
              {/* 段切用 chip 语言，不借主按钮形态：`.btn-accent` 是这一屏「要执行的那个动作」
                  （渐变底 + 投影），选中态借用它就等于把三个页签都说成动作。
                  chip 的选中只给 accent-soft 底 + accent 字，28px 还让工具条从 40 降到 32。 */}
              <div className="chipbar shrink-0">
                <button
                  className={`chip ${netTab === "adapters" ? "chip-on" : ""}`}
                  onClick={() => setNetTab("adapters")}
                >
                  {t("tools.netTabAdapters")}
                </button>
                <button
                  className={`chip ${netTab === "probe" ? "chip-on" : ""}`}
                  onClick={() => setNetTab("probe")}
                >
                  {t("tools.netTabProbe")}
                </button>
                <button
                  className={`chip ${netTab === "ports" ? "chip-on" : ""}`}
                  onClick={() => {
                    setNetTab("ports");
                    if (portRows.length === 0) void loadPorts();
                  }}
                  data-net-tab="ports"
                >
                  {t("tools.netTabPorts")}
                </button>
              </div>
              {netTab !== "probe" && (
                <>
                  {/* 切换与动作分家：左边「看哪一段」，右边「重新去问一次」。 */}
                  <span className="chip-sep" aria-hidden />
                  <button
                    className="btn-secondary btn-sm whitespace-nowrap"
                    onClick={() =>
                      netTab === "adapters" ? void loadAdapters() : void loadPorts()
                    }
                    disabled={netTab === "adapters" ? adaptersBusy : portsBusy}
                  >
                    <RefreshCw
                      className={`h-3.5 w-3.5 ${
                        (netTab === "adapters" ? adaptersBusy : portsBusy)
                          ? "animate-spin"
                          : ""
                      }`}
                    />
                    {t("tools.netRefresh")}
                  </button>
                </>
              )}
            </div>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {netTab === "adapters" && diagHandoff && (
            // 来了就先说清楚「为什么把你带到这页」，否则用户只看到一堆网卡，
            // 不知道该看哪一行。
            <div className="mb-3 flex flex-wrap items-center gap-x-3 gap-y-1 rounded-md border border-accent-line bg-accent-soft px-3 py-2 text-footnote">
              <span className="min-w-0 text-primary">
                {diagHandoff.kind === "gateway"
                  ? t("tools.adapterDiagGateway", { gateway: diagHandoff.value || "—" })
                  : diagMatched > 0
                    ? t("tools.adapterDiagDns")
                    : t("tools.adapterDiagDnsNone")}
              </span>
              <button
                type="button"
                className="shrink-0 rounded-sm border border-border px-1.5 text-caption text-secondary hover:text-primary"
                onClick={() => setDiagHandoff(null)}
              >
                {t("tools.adapterDiagDismiss")}
              </button>
            </div>
          )}

          {netTab === "adapters" ? (
            adaptersBusy && adapters.length === 0 ? (
              <div className="text-body text-secondary">{t("common.loading")}</div>
            ) : adapters.length === 0 ? (
              <div className="text-body text-secondary">{t("tools.adapterEmpty")}</div>
            ) : (
              <div className="write-pane-body">
                {adapterMsg && (
                  <div
                    className={`text-footnote ${adapterMsg.ok ? "text-success" : "text-danger"}`}
                    data-adapter-msg=""
                  >
                    {adapterMsg.text}
                  </div>
                )}

                {adapterPicked && (
                  <div
                    className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                    data-adapter-picked=""
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5 text-footnote text-primary">
                        <span className="truncate">
                          {t("tools.adapterPicked", {
                            name: adapterPicked.name,
                            admin: adapterAdminText(adapterPicked.admin),
                            status: adapterStatusText(adapterPicked.status),
                          })}
                        </span>
                        {!adapterTargetEnabled && <HelpTip text={t("tools.adapterDisableKeeps")} />}
                      </div>
                      <div className="text-footnote text-tertiary">
                        {adapterTargetEnabled
                          ? t("tools.adapterEnableConsequence")
                          : adapterPicked.gateways.length > 0
                            ? t("tools.adapterDisableNetConsequence", {
                                addresses: pickedAddresses.slice(0, 2).join(", "),
                                gateway: adapterPicked.gateways.join(", "),
                              })
                            : t("tools.adapterDisableIdleConsequence")}
                      </div>
                      {!adapterTargetEnabled &&
                        carrying.length === 1 &&
                        carrying[0].guid === adapterPicked.guid && (
                          <div className="text-footnote text-danger" data-adapter-last-warn="">
                            {t("tools.adapterLastGatewayWarn")}
                          </div>
                        )}
                    </div>
                    {pickedIsLastOnline ? (
                      <button
                        type="button"
                        className="btn btn-danger"
                        disabled={adapterBusy}
                        onClick={() => setAdapterTypedOpen(true)}
                        data-adapter-typed-open=""
                      >
                        {adapterBusy ? t("tools.adapterBusy") : t("tools.adapterDisableAction")}
                      </button>
                    ) : (
                      <ConfirmButton
                        label={
                          adapterBusy
                            ? t("tools.adapterBusy")
                            : adapterTargetEnabled
                              ? t("tools.adapterEnableAction")
                              : t("tools.adapterDisableAction")
                        }
                        confirmLabel={
                          adapterTargetEnabled
                            ? t("tools.adapterConfirmEnable")
                            : t("tools.adapterConfirmDisable")
                        }
                        cancelLabel={t("tools.adapterCancel")}
                        onConfirm={() => void setPickedAdapterEnabled(adapterTargetEnabled)}
                        disabled={adapterBusy}
                        className={adapterTargetEnabled ? "btn-accent" : "btn-danger"}
                      />
                    )}
                    <button
                      className="btn btn-ghost"
                      onClick={() => {
                        setAdapterPicked(null);
                        setAdapterMsg(null);
                      }}
                    >
                      {t("tools.adapterDeselect")}
                    </button>
                  </div>
                )}

                <div className="write-pane-list" data-adapter-list="">
                {adapters.map((a) => (
                  <button
                    type="button"
                    key={a.guid}
                    className={`flex flex-col gap-2 rounded-lg border px-4 py-3 text-left ${
                      diagMatches(a) ? "border-accent-line" : "border-border"
                    } ${adapterPicked?.guid === a.guid ? "bg-surface-raised" : "row-hover"}`}
                    onClick={() => {
                      setAdapterPicked(a);
                      setAdapterMsg(null);
                    }}
                    data-adapter-row=""
                    data-picked={adapterPicked?.guid === a.guid ? "1" : undefined}
                  >
                    <div className="flex items-center justify-between gap-3">
                      <div className="min-w-0">
                        <div className="truncate text-body text-primary">{a.name}</div>
                        <div className="truncate text-footnote text-secondary">{a.description}</div>
                      </div>
                      <div className="flex items-center gap-2">
                        {diagMatches(a) && (
                          <span className="badge text-accent">{t("tools.adapterDiagBadge")}</span>
                        )}
                        {a.mac && (
                          <span className="font-mono text-footnote text-tertiary">{a.mac}</span>
                        )}
                        <span className={`badge ${adapterAdminClass(a.admin)}`}>
                          {adapterAdminText(a.admin)}
                        </span>
                        <span className={`badge ${adapterStatusClass(a.status)}`}>
                          {adapterStatusText(a.status)}
                        </span>
                      </div>
                    </div>
                    <div className="grid gap-1.5">
                      <div className="flex gap-2">
                        <span className="w-16 shrink-0 text-footnote text-tertiary">
                          {t("tools.adapterAddress")}
                        </span>
                        {renderChips(a.addresses)}
                      </div>
                      <div className="flex gap-2">
                        <span className="w-16 shrink-0 text-footnote text-tertiary">
                          {t("tools.adapterGateway")}
                        </span>
                        {renderChips(a.gateways)}
                      </div>
                      <div className="flex gap-2">
                        <span className="w-16 shrink-0 text-footnote text-tertiary">
                          {t("tools.adapterDns")}
                        </span>
                        {renderChips(a.dns)}
                      </div>
                    </div>
                  </button>
                ))}
                </div>

                {adapterTypedOpen && adapterPicked && (
                  <TypedConfirmDialog
                    title={t("tools.adapterTypedTitle")}
                    description={t("tools.adapterTypedBody", { name: adapterPicked.name })}
                    phrase={t("tools.adapterTypedPhrase")}
                    hint={t("tools.adapterTypedHint", { phrase: t("tools.adapterTypedPhrase") })}
                    inputLabel={t("tools.adapterTypedInput")}
                    confirmLabel={t("tools.adapterTypedSubmit")}
                    cancelLabel={t("tools.adapterCancel")}
                    busyLabel={t("tools.adapterBusy")}
                    busy={adapterBusy}
                    onCancel={() => setAdapterTypedOpen(false)}
                    onConfirm={() => {
                      setAdapterTypedOpen(false);
                      void setPickedAdapterEnabled(false);
                    }}
                  />
                )}
              </div>
            )
          ) : netTab === "probe" ? (
            <div className="write-pane-list" data-probe-list="">
              <div className="flex flex-wrap items-end gap-3">
                <label className="flex flex-col gap-1 text-footnote text-secondary">
                  {t("tools.netHost")}
                  <input
                    className="input"
                    value={netHost}
                    onChange={(e) => setNetHost(e.target.value)}
                    placeholder="example.com"
                  />
                </label>
                <label className="flex flex-col gap-1 text-footnote text-secondary">
                  {t("tools.netPort")}
                  <input
                    className="input w-24"
                    value={netPort}
                    onChange={(e) => setNetPort(e.target.value)}
                    inputMode="numeric"
                  />
                </label>
                <div className="flex items-center gap-1.5">
                  <button
                    className="btn btn-secondary"
                    disabled={netBusy}
                    onClick={() => void runNetworkProbe()}
                  >
                    {netBusy ? (
                      <RefreshCw className="h-4 w-4 animate-spin" />
                    ) : (
                      <Globe className="h-4 w-4" />
                    )}
                    {t("tools.netProbe")}
                  </button>
                  <HelpTip text={t("tools.netHint")} />
                </div>
              </div>

              {netProbe && (
                <div className="flex flex-col gap-2 rounded-lg border border-border px-4 py-3 row-hover">
                  <div className="flex items-center gap-2">
                    <span
                      className={`inline-flex h-2.5 w-2.5 rounded-full ${
                        netProbe.reachable ? "bg-success" : "bg-danger"
                      }`}
                    />
                    <span className="text-body text-primary">
                      {netProbe.reachable
                        ? t("tools.netReachable")
                        : t("tools.netUnreachable")}
                    </span>
                    <span className="text-footnote text-secondary">
                      {netProbe.host}:{netProbe.port}
                    </span>
                  </div>
                  {netProbe.reachable ? (
                    <div className="text-footnote text-secondary">
                      {t("tools.netLatency", { ms: netProbe.latency_ms ?? 0 })}
                    </div>
                  ) : (
                    <div className="truncate text-footnote text-danger">{netProbe.error}</div>
                  )}
                </div>
              )}
            </div>
          ) : (
            <div className="write-pane-body">
              <div className="flex shrink-0 flex-wrap items-center gap-3">
                <input
                  className="input min-w-[200px] flex-1"
                  value={portsQuery}
                  onChange={(e) => setPortsQuery(e.target.value)}
                  placeholder={t("tools.portsSearch")}
                  aria-label={t("tools.portsSearch")}
                  data-ports-search=""
                />
                <div className="chipbar" data-ports-view="">
                  {(
                    [
                      ["port", "tools.portsViewByPort"],
                      ["process", "tools.portsViewByProcess"],
                    ] as const
                  ).map(([key, label]) => (
                    <button
                      key={key}
                      className={`chip ${portsView === key ? "chip-on" : ""}`}
                      onClick={() => setPortsView(key)}
                    >
                      {t(label)}
                    </button>
                  ))}
                </div>
                {/* 左边「怎么分组看」，右边「只看哪几种」，两组之间留一道缝。 */}
                <span className="chip-sep" aria-hidden />
                <div className="chipbar">
                  {(
                    [
                      ["all", "tools.portsFilterAll"],
                      ["listen", "tools.portsFilterListen"],
                      ["established", "tools.portsFilterEstablished"],
                    ] as const
                  ).map(([key, label]) => (
                    <button
                      key={key}
                      className={`chip ${portsFilter === key ? "chip-on" : ""}`}
                      onClick={() => setPortsFilter(key)}
                    >
                      {t(label)}
                    </button>
                  ))}
                </div>
                <HelpTip
                  text={`${t("tools.portsHint")}${
                    portRows.some((r) => r.protocol === "UDP")
                      ? ` ${t("tools.portsUdpNote")}`
                      : ""
                  }`}
                />
                {!portsBusy && portRows.length > 0 && (
                  <div
                    /* 读数不是控件：宽窗靠右对齐筛选组，窄窗整行落到下面一行去。
                       不加 basis-full 的话它会被 ml-auto 顶到「已连接」右边贴住，
                       两段文案挤成一句，读数是几还是筛选名分不清。 */
                    className="ml-auto flex flex-wrap items-baseline gap-x-2 text-footnote text-tertiary max-[1119px]:ml-0 max-[1119px]:basis-full"
                    data-ports-count=""
                  >
                    <span>
                      {portsView === "port"
                        ? t("tools.portsCount", {
                            count: portRows.length,
                            listen: portsListening,
                            established: portsConnected,
                          })
                        : t("tools.portsGroupCount", {
                            processes: portGroups.length,
                            ports: portRows.length,
                          })}
                    </span>
                    {portsView === "port" && portsOther > 0 && (
                      <span>{t("tools.portsOtherCount", { count: portsOther })}</span>
                    )}
                    {portsFiltered.length !== portRows.length && (
                      <span className="text-secondary">
                        {portsView === "port"
                          ? t("tools.portsMatched", { count: portsFiltered.length })
                          : t("tools.portsGroupMatched", { count: portGroups.length })}
                      </span>
                    )}
                  </div>
                )}
              </div>

              {portsBusy ? (
                <div className="text-body text-secondary">{t("common.loading")}</div>
              ) : portRows.length === 0 ? (
                <div className="text-body text-secondary">{t("tools.portsEmpty")}</div>
              ) : (
                <div className="flex min-h-0 flex-auto flex-col gap-2">

                  {portsStuck.length > 0 && (
                    <div
                      className="text-footnote text-warning"
                      data-ports-stuck=""
                      data-ports-stuck-count={portsStuck.length}
                    >
                      {t("tools.portsStuck", {
                        count: portsStuck.length,
                        seconds: Math.round(portsStuckMs / 1000),
                      })}
                      {" "}
                      {t("tools.portsStuckFrom", { names: portsStuckNames })}
                    </div>
                  )}

                  {portsKillMsg && (
                    <div
                      className={`text-footnote ${portsKillMsg.ok ? "text-success" : "text-danger"}`}
                      data-ports-killmsg=""
                    >
                      {portsKillMsg.text}
                    </div>
                  )}

                  {portsPicked && (
                    <div
                      className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-raised px-3 py-2"
                      data-ports-picked=""
                    >
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-footnote text-primary">
                          {t("tools.portsPicked", {
                            process: portsPicked.process || t("tools.portsUnknownOwner"),
                            pid: portsPicked.pid,
                            ports: pickedPorts.length,
                            listen: pickedListen,
                          })}
                        </div>
                        <div
                          className="text-footnote text-tertiary"
                          data-ports-picked-note=""
                        >
                          {portsPicked.owner_gone
                            ? t("tools.portsGoneHint")
                            : portsPicked.pid === 0
                              ? t("tools.portsKillUnknown")
                              : !portsPicked.terminable
                                ? t("tools.portsKillBlocked")
                                : t("tools.portsKillWarn")}
                        </div>
                        {portsPicked.terminable && portsPicked.risky && (
                          <div
                            className="text-footnote text-warning"
                            data-ports-risky=""
                            data-risky-kind={portsPicked.risky_kind}
                          >
                            {t("tools.riskyWarnFor", { kind: riskyKindLabel(portsPicked.risky_kind) })}
                          </div>
                        )}
                      </div>
                      {portsPicked.pid !== 0 &&
                        portsPicked.terminable &&
                        !portsPicked.owner_gone && (
                        <EndProcessConfirm
                          name={portsPicked.process || t("tools.portsUnknownOwner")}
                          pid={portsPicked.pid}
                          riskyKind={portsPicked.risky_kind}
                          mark="ports"
                          label={portsKillBusy ? t("tools.portsKillBusy") : t("tools.portsKill")}
                          cancelLabel={t("tools.portsKillCancel")}
                          busy={portsKillBusy}
                          onConfirm={() => void killPickedOwner()}
                        />
                      )}
                      <button className="btn btn-ghost" onClick={() => setPortsPicked(null)}>
                        {t("tools.portsDeselect")}
                      </button>
                    </div>
                  )}

                  {portsView === "port" ? (
                    <div
                      className="flex min-h-0 flex-auto flex-col overflow-hidden rounded-lg border border-border"
                      data-ports-table=""
                    >
                      <div
                        className={`write-pane-head flex shrink-0 items-center border-b border-border bg-surface-raised text-footnote text-tertiary ${PORT_ROW_BOX}`}
                        data-ports-head=""
                      >
                        <SortHeader
                          label={t("tools.portsColPort")}
                          className={`${PORT_COL_PORT} flex items-center gap-1 text-left`}
                          sorting={portsSort?.key === "port" ? portsSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPorts("port")}
                        />
                        <SortHeader
                          label={t("tools.portsColProto")}
                          className={`${PORT_COL_PROTO} flex items-center gap-1 text-left`}
                          sorting={portsSort?.key === "proto" ? portsSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPorts("proto")}
                        />
                        <SortHeader
                          label={t("tools.portsColEndpoint")}
                          className={`${PORT_COL_ENDPOINT} flex items-center gap-1 text-left`}
                          sorting={portsSort?.key === "addr" ? portsSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPorts("addr")}
                        />
                        <SortHeader
                          label={t("tools.portsColOwner")}
                          className={`${PORT_COL_OWNER} flex items-center gap-1 text-left`}
                          sorting={portsSort?.key === "owner" ? portsSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPorts("owner")}
                        />
                        <SortHeader
                          label={t("tools.portsColState")}
                          className={`${PORT_COL_STATE} flex items-center gap-1 text-left`}
                          sorting={portsSort?.key === "state" ? portsSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPorts("state")}
                        />
                      </div>
                      {portsFiltered.length === 0 ? (
                        <div className="px-4 py-6 text-body text-secondary">
                          {t("tools.portsNoMatch")}
                        </div>
                      ) : (
                        <div className="write-pane-rows divide-y divide-border" data-ports-rows="">
                          {portsOrdered.map((r, i) => (
                            <button
                              type="button"
                              key={`${r.protocol}-${r.family}-${r.local_addr}-${r.local_port}-${r.remote_addr}-${r.pid}-${i}`}
                              className={`flex w-full items-center text-left ${PORT_ROW_BOX} ${
                                portsPicked?.pid === r.pid && portsPicked?.local_port === r.local_port
                                  ? "bg-surface-raised"
                                  : "row-hover"
                              }`}
                              onClick={() => {
                                setPortsPicked(r);
                                setPortsKillMsg(null);
                              }}
                              data-port-row=""
                              data-picked={
                                portsPicked?.pid === r.pid && portsPicked?.local_port === r.local_port
                                  ? "1"
                                  : undefined
                              }
                            >
                              <span
                                className={`${PORT_COL_PORT} font-mono text-body text-primary`}
                              >
                                {r.local_port}
                              </span>
                              <span
                                className={`${PORT_COL_PROTO} text-footnote text-secondary`}
                                title={r.family}
                              >
                                {r.protocol}
                              </span>
                              <div
                                className={`${PORT_COL_ENDPOINT} font-mono text-footnote text-secondary`}
                                title={
                                  r.state === "established" && r.remote_addr
                                    ? `${fmtAddr(r.local_addr, r.family)} → ${fmtAddr(r.remote_addr, r.family)}:${r.remote_port}`
                                    : fmtAddr(r.local_addr, r.family)
                                }
                              >
                                {fmtAddr(r.local_addr, r.family)}
                                {r.state === "established" && r.remote_addr && (
                                  <span className="text-tertiary">
                                    {" → "}
                                    {fmtAddr(r.remote_addr, r.family)}:{r.remote_port}
                                  </span>
                                )}
                              </div>
                              <div
                                className={`${PORT_COL_OWNER} flex items-baseline gap-1.5 text-footnote`}
                              >
                                <span
                                  className={`min-w-0 truncate ${
                                    r.process ? "text-primary" : "text-tertiary"
                                  }`}
                                >
                                  {r.process ||
                                    (r.owner_gone
                                      ? r.gone_owner_name || t("tools.portsGoneOwner")
                                      : t("tools.portsUnknownOwner"))}
                                </span>
                                <span className="shrink-0 text-tertiary">PID {r.pid}</span>
                                {r.owner_gone && (
                                  <span
                                    className="badge shrink-0 text-warning"
                                    data-port-gone="1"
                                  >
                                    {t("tools.portsGoneTag")}
                                  </span>
                                )}
                              </div>
                              <span className={PORT_COL_STATE}>
                                <span className={`badge ${portStateClass(r.state)}`}>
                                  {t(`tools.portsState.${r.state}`)}
                                </span>
                              </span>
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  ) : (
                    <div
                      className="flex min-h-0 flex-auto flex-col overflow-hidden rounded-lg border border-border"
                      data-ports-groups=""
                    >
                      <div
                        className={`write-pane-head flex shrink-0 items-center border-b border-border bg-surface-raised text-footnote text-tertiary ${PORT_ROW_BOX}`}
                        data-ports-grouphead=""
                      >
                        <SortHeader
                          label={t("tools.portsColProcess")}
                          className={`${PORT_COL_OWNER} flex items-center gap-1 text-left`}
                          sorting={portsGroupSort?.key === "process" ? portsGroupSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPortGroups("process")}
                        />
                        <SortHeader
                          label={t("tools.portsColCount")}
                          className={`${PORT_COL_PORT} flex items-center gap-1 text-left`}
                          sorting={portsGroupSort?.key === "count" ? portsGroupSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPortGroups("count")}
                        />
                        <SortHeader
                          label={t("tools.portsFilterListen")}
                          className={`${PORT_COL_PROTO} flex items-center gap-1 text-left`}
                          sorting={portsGroupSort?.key === "listen" ? portsGroupSort.dir : null}
                          hint={t("tools.portsSortHint")}
                          onClick={() => sortPortGroups("listen")}
                        />
                        <span className={PORT_COL_STATE}>{t("tools.portsFilterEstablished")}</span>
                        <span className={`${PORT_COL_SAMPLE} truncate`}>
                          {t("tools.portsColSample")}
                        </span>
                      </div>
                      {portGroups.length === 0 ? (
                        <div className="px-4 py-6 text-body text-secondary">
                          {t("tools.portsGroupEmpty")}
                        </div>
                      ) : (
                        <div className="write-pane-rows divide-y divide-border" data-ports-grows="">
                          {portGroups.map((g) => (
                            <button
                              type="button"
                              key={`group-${g.pid}`}
                              className={`flex w-full items-center text-left ${PORT_ROW_BOX} ${
                                portsPicked?.pid === g.pid ? "bg-surface-raised" : "row-hover"
                              }`}
                              onClick={() => {
                                setPortsPicked(g.rows[0]);
                                setPortsKillMsg(null);
                              }}
                              data-port-group=""
                              data-group-pid={g.pid}
                            >
                              <div
                                className={`${PORT_COL_OWNER} flex items-baseline gap-1.5 text-footnote`}
                              >
                                <span
                                  className={`min-w-0 truncate ${
                                    g.process ? "text-primary" : "text-tertiary"
                                  }`}
                                >
                                  {g.process ||
                                    (g.rows.some((r) => r.owner_gone)
                                      ? g.rows.find((r) => r.gone_owner_name)?.gone_owner_name ||
                                        t("tools.portsGoneOwner")
                                      : t("tools.portsUnknownOwner"))}
                                </span>
                                <span className="shrink-0 text-tertiary">PID {g.pid}</span>
                                {g.rows.some((r) => r.owner_gone) && (
                                  <span
                                    className="badge shrink-0 text-warning"
                                    data-group-gone="1"
                                  >
                                    {t("tools.portsGoneTag")}
                                  </span>
                                )}
                              </div>
                              <span className={`${PORT_COL_PORT} font-mono text-body text-primary`}>
                                {g.count}
                              </span>
                              <span className={`${PORT_COL_PROTO} font-mono text-footnote text-secondary`}>
                                {g.listen}
                              </span>
                              <span className={`${PORT_COL_STATE} font-mono text-footnote text-secondary`}>
                                {g.established}
                              </span>
                              <span className={`${PORT_COL_SAMPLE} truncate font-mono text-footnote text-secondary`}>
                                {g.ports
                                  .slice(0, 5)
                                  .map((p) => `:${p}`)
                                  .join("  ")}
                                {g.ports.length > 5 && (
                                  <span className="text-tertiary">
                                    {"  "}
                                    {t("tools.portsGroupMore", { count: g.ports.length - 5 })}
                                  </span>
                                )}
                              </span>
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    );
  }

  if (view === "contextMenu") {
    const MENU_COLS = "minmax(0, 1fr) minmax(0, 1.6fr) 92px 72px";
    return (
      <div>
        <DetailHeader title={t("tools.contextMenu")} subtitle={t("tools.menuSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end">
            <button
              className="btn btn-secondary"
              onClick={() => void loadContextMenu()}
              disabled={loading}
            >
              <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
              {t("tools.menuRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {loading ? (
            <div className="text-body text-secondary">{t("common.loading")}</div>
          ) : menuEntries.length === 0 ? (
            <div className="text-body text-secondary">{t("tools.menuEmpty")}</div>
          ) : (
            <div>
              <div className="mb-2 flex items-center gap-1.5 text-footnote text-tertiary">
                <span>{t("tools.menuCount", { count: menuEntries.length })}</span>
                <HelpTip text={t("tools.menuHint")} />
              </div>
              <div className="dtable-head" style={{ gridTemplateColumns: MENU_COLS }}>
                <span>{t("tools.menuColName")}</span>
                <span>{t("tools.menuColCommand")}</span>
                <span>{t("tools.menuColPosition")}</span>
                <span>{t("tools.menuColScope")}</span>
              </div>
              {menuEntries.map((m) => (
                <div
                  key={m.id}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: MENU_COLS }}
                  data-menu-row={m.id}
                  onContextMenu={(event) =>
                    openRowMenu(event, "shell-menu", m.name, [
                      {
                        key: "copy-name",
                        label: t("tools.ctxCopyName"),
                        icon: Copy,
                        onSelect: () => copyField(m.name),
                      },
                      {
                        key: "copy-command",
                        label: t("tools.ctxCopyCommand"),
                        icon: Copy,
                        disabled: !m.command,
                        onSelect: () => copyField(m.command),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell flex items-center gap-2">
                    <MousePointerClick
                      className="h-3.5 w-3.5 shrink-0 text-tertiary"
                      aria-hidden="true"
                    />
                    <span className="truncate text-primary">{m.name}</span>
                  </span>
                  <span className="dtable-cell font-mono" title={m.command || "—"}>
                    {m.command || "—"}
                  </span>
                  <span className="dtable-cell">
                    <span className="badge">{t(menuMountKey(m.mount))}</span>
                  </span>
                  <span className="dtable-cell">
                    <span className="badge">
                      {m.scope === "hkcu"
                        ? t("tools.menuScopeHkcu")
                        : t("tools.menuScopeHklm")}
                    </span>
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "hash") {
    return (
      <div>
        <DetailHeader title={t("tools.hash")} subtitle={t("tools.hashSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-end gap-3">
              <div
                className="flex flex-col gap-1 text-footnote text-secondary"
                style={{ minWidth: 240, flex: 1 }}
              >
                <span className="flex items-center gap-1.5">
                  {t("tools.hashPath")}
                  <HelpTip text={t("tools.hashHint")} />
                </span>
                <input
                  className="input"
                  value={hashPath}
                  onChange={(e) => setHashPath(e.target.value)}
                  placeholder="C:\path\to\file"
                  aria-label={t("tools.hashPath")}
                />
              </div>
              <label className="flex flex-col gap-1 text-footnote text-secondary">
                {t("tools.hashAlgorithm")}
                <select
                  className="input"
                  value={hashAlg}
                  onChange={(e) => setHashAlg(e.target.value)}
                >
                  <option value="sha256">SHA-256</option>
                </select>
              </label>
              <button
                className="btn btn-secondary"
                disabled={hashBusy}
                onClick={() => void runHash()}
              >
                {hashBusy ? (
                  <RefreshCw className="h-4 w-4 animate-spin" />
                ) : (
                  <Hash className="h-4 w-4" />
                )}
                {t("tools.hashCompute")}
              </button>
            </div>

            {hashResult &&
              (hashResult.ok ? (
                <div className="flex flex-col gap-2 rounded-lg border border-border px-4 py-3 row-hover">
                  <div className="flex items-center gap-2">
                    <span className="badge">
                      SHA-256
                    </span>
                    <span className="text-footnote text-secondary">
                      {formatBytes(hashResult.size_bytes)}
                    </span>
                    <button
                      className="btn btn-ghost ml-auto"
                      onClick={() => void copyHash()}
                    >
                      <Copy className="h-4 w-4" />
                      {hashCopied ? t("tools.hashCopied") : t("tools.hashCopy")}
                    </button>
                  </div>
                  <div className="break-all font-mono text-footnote text-primary">
                    {hashResult.hash}
                  </div>
                  <div className="truncate font-mono text-footnote text-tertiary">
                    {hashResult.path}
                  </div>
                </div>
              ) : (
                <div className="text-footnote text-danger">{hashResult.error}</div>
              ))}
          </div>
        </div>
      </div>
    );
  }

  if (view === "largeFiles") {
    return (
      <div>
        <DetailHeader title={t("tools.largeFiles")} subtitle={t("tools.lfSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <LargeFilesView />
      </div>
    );
  }

  if (view === "duplicates") {
    const totalReclaim = dupResult
      ? dupResult.groups.reduce(
          (sum, g) => sum + g.size_bytes * (g.entries.length - 1),
          0
        )
      : 0;

    return (
      <div>
        <DetailHeader title={t("tools.duplicates")} subtitle={t("tools.dupSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-end gap-3">
              <div className="flex flex-col gap-1 text-footnote text-secondary">
                <span className="flex items-center gap-1.5">
                  {t("tools.dupThreshold")}
                  <HelpTip text={t("tools.dupHint")} />
                </span>
                <input
                  className="input w-24"
                  value={dupThreshold}
                  onChange={(e) => setDupThreshold(e.target.value)}
                  inputMode="numeric"
                  aria-label={t("tools.dupThreshold")}
                />
              </div>
              <button
                className="btn btn-secondary"
                disabled={dupBusy}
                onClick={() => void runDuplicates()}
              >
                {dupBusy ? (
                  <RefreshCw className="h-4 w-4 animate-spin" />
                ) : (
                  <Copy className="h-4 w-4" />
                )}
                {t("tools.dupScan")}
              </button>
            </div>

            {dupResult &&
              (dupResult.groups.length === 0 ? (
                <div className="text-body text-secondary">{t("tools.dupEmpty")}</div>
              ) : (
                <div className="flex flex-col gap-3">
                  <div className="text-footnote text-tertiary">
                    {t("tools.dupSummary", {
                      groups: dupResult.groups.length,
                      scanned: dupResult.scanned_files,
                      reclaim: formatBytes(totalReclaim),
                    })}
                  </div>
                  {dupResult.groups.map((g, gi) => (
                    <div
                      key={`${g.hash}-${gi}`}
                      className="flex flex-col gap-2 rounded-lg border border-border px-4 py-3 row-hover"
                    >
                      <div className="flex items-center gap-2">
                        <span className="font-mono text-footnote text-secondary">
                          {formatBytes(g.size_bytes)}
                        </span>
                        <span className="badge">
                          {t("tools.dupCopies", { count: g.entries.length })}
                        </span>
                        <span className="ml-auto text-footnote text-tertiary">
                          {t("tools.dupReclaim", {
                            size: formatBytes(g.size_bytes * (g.entries.length - 1)),
                          })}
                        </span>
                      </div>
                      {g.entries.map((f, fi) => (
                        <div key={`${f.path}-${fi}`} className="flex items-center gap-3">
                          <div className="min-w-0 flex-1">
                            <div className="truncate text-body text-primary">{f.name}</div>
                            <div className="truncate font-mono text-footnote text-secondary">
                              {f.path}
                            </div>
                          </div>
                          <span className="font-mono text-footnote text-tertiary">
                            {formatBytes(f.size_bytes)}
                          </span>
                        </div>
                      ))}
                    </div>
                  ))}
                </div>
              ))}
          </div>
        </div>
      </div>
    );
  }

  if (view === "clipboard") {
    return (
      <div>
        <DetailHeader title={t("tools.clipboard")} subtitle={t("tools.clipSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end gap-1.5">
            <HelpTip text={t("tools.clipHint")} />
            <button
              className="btn btn-secondary"
              disabled={clipBusy}
              onClick={() => void readClipboard()}
            >
              {clipBusy ? (
                <RefreshCw className="h-4 w-4 animate-spin" />
              ) : (
                <ClipboardList className="h-4 w-4" />
              )}
              {t("tools.clipRead")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          <div className="flex flex-col gap-4">
            <div className="flex flex-col gap-2 rounded-lg border border-border px-4 py-3 row-hover">
              <div className="text-footnote font-medium uppercase tracking-wide text-secondary">
                {t("tools.clipCurrent")}
              </div>
              {clipCurrent == null ? (
                <div className="text-body text-secondary">{t("tools.clipNotRead")}</div>
              ) : clipCurrent.has_text ? (
                <div className="whitespace-pre-wrap break-all text-body text-primary">
                  {clipCurrent.text}
                </div>
              ) : (
                <div className="text-body text-secondary" data-clip-fail={clipCurrent.code || "failed"}>
                  {clipFailureText(clipCurrent)}
                </div>
              )}
            </div>

            {clipHistory.length > 0 && (
              <div className="flex flex-col gap-2">
                <div className="text-footnote font-medium uppercase tracking-wide text-secondary">
                  {t("tools.clipHistory", { count: clipHistory.length })}
                </div>
                {clipHistory.map((text, i) => (
                  <div
                    key={`${i}-${text.slice(0, 12)}`}
                    className="flex items-center gap-3 rounded-lg border border-border px-4 py-3 row-hover"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="truncate break-all text-body text-primary">{text}</div>
                    </div>
                    <button
                      className="btn btn-secondary"
                      disabled={clipBusy}
                      onClick={() => void restoreClipboard(i, text)}
                    >
                      {clipRestored === i
                        ? t("tools.clipRestored")
                        : t("tools.clipRestore")}
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>
    );
  }

  if (view === "rename") {
    const start = Number.parseInt(renStart, 10) || 1;
    const digits = Math.max(1, Number.parseInt(renDigits, 10) || 3);
    const existing = new Set(renEntries.map((e) => e.name.toLowerCase()));
    const planned = renEntries.map((entry, i) => {
      const { stem, ext } = splitName(entry.name);
      let nextStem = stem;
      if (renMode === "replace") {
        nextStem = renFind ? stem.split(renFind).join(renReplace) : stem;
      } else if (renMode === "prefix") {
        nextStem = renPrefix + stem;
      } else {
        nextStem = `${renPrefix}${String(start + i).padStart(digits, "0")}`;
      }
      return { entry, newName: nextStem + ext };
    });
    const used = new Map<string, number>();
    planned.forEach((p) => {
      const k = p.newName.toLowerCase();
      used.set(k, (used.get(k) ?? 0) + 1);
    });
    const plans = planned.map((p) => {
      const lower = p.newName.toLowerCase();
      const duplicated = (used.get(lower) ?? 0) > 1;
      const collidesExisting =
        existing.has(lower) && lower !== p.entry.name.toLowerCase();
      const unchanged = p.newName === p.entry.name;
      const status: "ok" | "unchanged" | "conflict" = unchanged
        ? "unchanged"
        : duplicated || collidesExisting
          ? "conflict"
          : "ok";
      return { ...p, status };
    });
    const changeCount = plans.filter((p) => p.status === "ok").length;
    const okPlans: RenamePlan[] = plans
      .filter((p) => p.status === "ok")
      .map((p) => ({ old_path: p.entry.path, new_name: p.newName }));

    return (
      <div>
        <DetailHeader title={t("tools.rename")} subtitle={t("tools.renSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-end gap-3">
              <label
                className="flex flex-col gap-1 text-footnote text-secondary"
                style={{ minWidth: 240, flex: 1 }}
              >
                {t("tools.renDir")}
                <input
                  className="input"
                  value={renDir}
                  onChange={(e) => setRenDir(e.target.value)}
                  placeholder="C:\path\to\folder"
                />
              </label>
              <div className="flex items-center gap-1.5">
                <button
                  className="btn btn-secondary"
                  disabled={renBusy}
                  onClick={() => void loadRenameDir()}
                >
                  {renBusy ? (
                    <RefreshCw className="h-4 w-4 animate-spin" />
                  ) : (
                    <Shuffle className="h-4 w-4" />
                  )}
                  {t("tools.renList")}
                </button>
                <HelpTip text={t("tools.renHint")} />
              </div>
            </div>

            {renEntries.length > 0 && (
              <>
                <div className="flex flex-wrap items-end gap-3">
                  <label className="flex flex-col gap-1 text-footnote text-secondary">
                    {t("tools.renMode")}
                    <select
                      className="input"
                      value={renMode}
                      onChange={(e) =>
                        setRenMode(e.target.value as typeof renMode)
                      }
                    >
                      <option value="replace">{t("tools.renModeReplace")}</option>
                      <option value="prefix">{t("tools.renModePrefix")}</option>
                      <option value="number">{t("tools.renModeNumber")}</option>
                    </select>
                  </label>
                  {renMode === "replace" && (
                    <>
                      <label className="flex flex-col gap-1 text-footnote text-secondary">
                        {t("tools.renFind")}
                        <input
                          className="input"
                          value={renFind}
                          onChange={(e) => setRenFind(e.target.value)}
                        />
                      </label>
                      <label className="flex flex-col gap-1 text-footnote text-secondary">
                        {t("tools.renReplace")}
                        <input
                          className="input"
                          value={renReplace}
                          onChange={(e) => setRenReplace(e.target.value)}
                        />
                      </label>
                    </>
                  )}
                  {(renMode === "prefix" || renMode === "number") && (
                    <label className="flex flex-col gap-1 text-footnote text-secondary">
                      {t("tools.renPrefix")}
                      <input
                        className="input"
                        value={renPrefix}
                        onChange={(e) => setRenPrefix(e.target.value)}
                      />
                    </label>
                  )}
                  {renMode === "number" && (
                    <>
                      <label className="flex flex-col gap-1 text-footnote text-secondary">
                        {t("tools.renStart")}
                        <input
                          className="input w-20"
                          value={renStart}
                          onChange={(e) => setRenStart(e.target.value)}
                          inputMode="numeric"
                        />
                      </label>
                      <label className="flex flex-col gap-1 text-footnote text-secondary">
                        {t("tools.renDigits")}
                        <input
                          className="input w-20"
                          value={renDigits}
                          onChange={(e) => setRenDigits(e.target.value)}
                          inputMode="numeric"
                        />
                      </label>
                    </>
                  )}
                </div>

                <div className="text-footnote text-tertiary">
                  {t("tools.renSummary", { count: changeCount, total: plans.length })}
                </div>

                <div className="flex flex-col gap-2">
                  {plans.map((p, i) => (
                    <div
                      key={`${p.entry.path}-${i}`}
                      className="flex items-center gap-3 rounded-lg border border-border px-4 py-3 row-hover"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-body text-secondary">
                          {p.entry.name}
                        </div>
                        <div className="truncate text-body text-primary">
                          {p.newName}
                        </div>
                      </div>
                      <span
                        className={`rounded-sm border px-2 py-1 text-footnote ${
                          p.status === "conflict"
                            ? "border-danger/30 text-danger"
                            : p.status === "unchanged"
                              ? "border-border text-tertiary"
                              : "border-border text-success"
                        }`}
                      >
                        {t(`tools.renStatus.${p.status}`)}
                      </span>
                    </div>
                  ))}
                </div>

                {renOutcome && (
                  <div className="rounded-lg border border-border px-4 py-3 row-hover">
                    <div className="text-body text-secondary">
                      {t("tools.renDone", {
                        renamed: renOutcome.renamed,
                        skipped: renOutcome.skipped,
                      })}
                    </div>
                    {renOutcome.failures.length > 0 && (
                      <div className="mt-2 flex flex-col gap-1">
                        {renOutcome.failures.map((f, i) => (
                          <div key={i} className="truncate text-footnote text-danger">
                            {f.old_name} — {f.reason}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                {okPlans.length > 0 && !renConfirm && (
                  <button
                    className="btn btn-secondary"
                    disabled={renExecBusy}
                    onClick={() => setRenConfirm(true)}
                  >
                    <Shuffle className="h-4 w-4" />
                    {t("tools.renApply", { count: okPlans.length })}
                  </button>
                )}

                {okPlans.length > 0 && renConfirm && (
                  <div className="flex flex-wrap items-center gap-3 rounded-lg border border-border px-4 py-3 row-hover">
                    <span className="text-body text-secondary">
                      {t("tools.renConfirmPrompt", { count: okPlans.length })}
                    </span>
                    <button
                      className="btn btn-danger"
                      disabled={renExecBusy}
                      onClick={() => void applyRenamePlans(okPlans)}
                    >
                      {renExecBusy && (
                        <RefreshCw className="h-4 w-4 animate-spin" />
                      )}
                      {t("tools.renConfirm")}
                    </button>
                    <button
                      className="btn btn-ghost"
                      disabled={renExecBusy}
                      onClick={() => setRenConfirm(false)}
                    >
                      {t("tools.renCancel")}
                    </button>
                  </div>
                )}
              </>
            )}
          </div>
        </div>
      </div>
    );
  }

  if (view === "trayToggles") {
    const TRAY_COLS = "minmax(0, 1fr) minmax(0, 1.3fr) 148px";
    return (
      <div>
        <DetailHeader title={t("tools.trayToggles")} subtitle={t("tools.traySubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <div className="card">
          <div className="mb-4 flex items-center justify-end gap-1.5">
            <HelpTip text={t("tools.trayHint")} />
            <button
              className="btn btn-secondary"
              disabled={trayBusy}
              onClick={() => void loadTrayToggles()}
            >
              {trayBusy ? (
                <RefreshCw className="h-4 w-4 animate-spin" />
              ) : (
                <RefreshCw className="h-4 w-4" />
              )}
              {t("tools.trayRefresh")}
            </button>
          </div>

          {error && <div className="mb-3 text-body text-danger">{error}</div>}

          {trayItems.length === 0 && !trayBusy ? (
            <div className="py-8 text-center text-body text-tertiary">
              {t("tools.trayEmpty")}
            </div>
          ) : (
            <div>
              <div className="dtable-head" style={{ gridTemplateColumns: TRAY_COLS }}>
                <span>{t("tools.trayColName")}</span>
                <span>{t("tools.trayColExecutable")}</span>
                <span className="text-right">{t("tools.trayColStatus")}</span>
              </div>
              {trayItems.map((item) => (
                <div
                  key={item.id}
                  className="dtable-row row-hover"
                  style={{ gridTemplateColumns: TRAY_COLS }}
                  data-tray-row={item.id}
                  onContextMenu={(event) =>
                    openRowMenu(event, "tray", item.name, [
                      {
                        key: "toggle-tray",
                        label: item.promoted
                          ? t("tools.ctxHideTray")
                          : t("tools.ctxShowTray"),
                        disabled: busyTray === item.id,
                        onSelect: () => void toggleTray(item, !item.promoted),
                      },
                      {
                        key: "copy-name",
                        label: t("tools.ctxCopyName"),
                        icon: Copy,
                        separatorBefore: true,
                        onSelect: () => copyField(item.name),
                      },
                      {
                        key: "copy-exe",
                        label: t("tools.ctxCopyExecutable"),
                        icon: Copy,
                        disabled: !item.executable,
                        onSelect: () => copyField(item.executable),
                      },
                    ])
                  }
                >
                  <span className="dtable-cell flex items-center gap-2">
                    <span className="truncate text-primary">{item.name}</span>
                    {item.packaged && (
                      <span className="badge shrink-0 text-tertiary">
                        {t("tools.trayPackaged")}
                      </span>
                    )}
                  </span>
                  <span className="dtable-cell" title={item.executable || item.id}>
                    {item.executable || item.id}
                  </span>
                  <span className="dtable-cell flex justify-end">
                    <Switch
                      checked={item.promoted}
                      disabled={busyTray === item.id}
                      onChange={(on) => void toggleTray(item, on)}
                      label={item.name}
                    />
                  </span>
                </div>
              ))}
            </div>
          )}

          <div className="mt-4 rounded-lg border border-border px-4 py-3" data-tray-menu-block="1">
            <div className="flex flex-wrap items-baseline gap-2 text-body">
              <span className="text-secondary">{t("tools.trayFanMenu")}</span>
              <span className="text-primary" data-tray-menu-count={trayMenu?.items?.length ?? 0}>
                {trayMenu?.items?.length ?? 0} {t("tools.trayFanMenuUnit")}
              </span>
              {trayMenu?.generatedAt && (
                <span className="text-footnote text-tertiary" data-tray-menu-at={trayMenu.generatedAt}>
                  {t("tools.trayFanMenuRebuilt")}{" "}
                  {new Date(trayMenu.generatedAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
                </span>
              )}
            </div>
            {trayMenu && trayMenu.status === "error" && (
              <div className="mt-1 text-footnote text-danger" data-tray-menu-error={trayMenu.detail || trayMenu.status}>
                {t("tools.trayFanMenuBroken")}
                {trayMenu.error ? `：${trayMenu.error}` : ""}
              </div>
            )}
            {trayMenu?.status === "ok" && (trayMenu.items?.length ?? 0) > 0 && (
              // 托盘那栏点开才看得见；这里逐条镜像出来，用户对着托盘看一眼就能核对
              // 「菜单里有没有这条、勾在哪条」，不必截图也不必数条数。
              <ul className="mt-2 flex flex-col gap-1">
                {trayMenu.items!.map((item) => (
                  <li
                    key={item.id}
                    className="flex items-center gap-2 text-footnote"
                    data-tray-menu-item={item.id}
                    data-tray-menu-checked={item.checked ? "1" : "0"}
                  >
                    <span className={item.checked ? "text-primary" : "text-tertiary"}>
                      {item.checked ? "✓" : "·"}
                    </span>
                    <span className="truncate text-secondary">{item.label}</span>
                    <span className="text-tertiary">
                      {item.checked ? t("tools.trayFanMenuOn") : t("tools.trayFanMenuOff")}
                    </span>
                  </li>
                ))}
              </ul>
            )}
            {trayMenu && trayMenu.status !== "ok" && trayMenu.status !== "error" && (
              <div className="mt-1 text-footnote text-tertiary" data-tray-menu-missing={trayMenu.status}>
                {trayMenu.status === "missing"
                  ? t("tools.trayFanMenuMissing")
                  : t("tools.trayFanMenuUnreadable")}
              </div>
            )}
            {!trayMenu && !trayBusy && (
              <div className="mt-1 text-footnote text-tertiary" data-tray-menu-missing="unloaded">
                {t("tools.trayFanMenuMissing")}
              </div>
            )}
          </div>
        </div>
        {rowMenuNode}
      </div>
    );
  }

  if (view === "diskUsage") {
    return <DiskUsageView onBack={() => setView("grid")} />;
  }

  if (view === "wsl") {
    return <WslView onBack={() => setView("grid")} />;
  }

  if (view === "traffic") {
    return <TrafficView onBack={() => setView("grid")} />;
  }

  if (view === "cleanupPlan") {
    return <CleanupPlanView onBack={() => setView("grid")} onGoLog={() => setView("cleanupLog")} />;
  }

  if (view === "systemJunk") {
    return (
      <div>
        <DetailHeader title={t("tools.systemJunk")} subtitle={t("tools.sysJunkSubtitle")} group={groupOfView(view)} onBack={() => setView("grid")} />
        <SystemJunkView />
      </div>
    );
  }

  if (view === "cleanupLog") {
    return (
      <CleanupLogView
        onBack={() => setView("grid")}
        onGoPlans={() => setView("cleanupPlan")}
        onGoRule={(ruleId) => navigate(`/rules?rule=${encodeURIComponent(ruleId)}`)}
        onGoJunk={() => setView("systemJunk")}
      />
    );
  }

  return (
    <div>
      <PageHeader
        title={t("tools.title")}
        action={
          <div className="flex items-center gap-2">
            <button className="btn btn-secondary" onClick={() => setView("updates")}>
              <RefreshCw className="h-4 w-4" />
              {t("tools.updateEntry")}
            </button>
            <button className="btn btn-secondary" onClick={() => navigate("/settings")}>
              <Settings className="h-4 w-4" />
              {t("nav.settings")}
            </button>
          </div>
        }
      />
      {/* design-05: grouped sections + a category filter. The old single grid
          flowed 28 cards across rows, so a group ended mid-row and the order was
          invisible — the catalogue said "cleanup → hardware → network →
          interaction" and the screen said nothing. Each section now carries its
          own heading, count and hairline; the chips hide everything but one
          group. Colour answers one question only (which group), see GROUP_TONE.
          Columns are derived from the space the grid actually gets (container,
          not viewport): a card needs 44px tile + 12px gap + 32px padding +
          ~150px of text, so 240px is the floor and 15px titles fit. */}
      <div className="mb-5 flex flex-wrap items-center gap-2">
        <button
          type="button"
          onClick={() => setGroupFilter("all")}
          aria-pressed={groupFilter === "all"}
          className={`chip ${groupFilter === "all" ? "chip-on" : ""}`}
        >
          {t("tools.filterAll")}
          <span className="chip-n">{TOOL_GROUPS.reduce((n, g) => n + gridToolsInGroup(g).length, 0)}</span>
        </button>
        {TOOL_GROUPS.map((group) => (
          <button
            key={group}
            type="button"
            onClick={() => setGroupFilter(group)}
            aria-pressed={groupFilter === group}
            className={`chip ${groupFilter === group ? "chip-on" : ""}`}
          >
            {t(`tools.group.${group}`)}
            <span className="chip-n">{gridToolsInGroup(group).length}</span>
          </button>
        ))}
        {/* 排序不是第五个分类，所以用一条竖线隔开：左边是「看哪一类」，右边是「怎么排」。
            混在一排不加分隔，用户会点开「最近用过」以为它是类目。 */}
        <span className="chip-sep" aria-hidden />
        <button
          type="button"
          onClick={() => setSortMode(sortMode === "recent" ? "group" : "recent")}
          aria-pressed={sortMode === "recent"}
          className={`chip ${sortMode === "recent" ? "chip-on" : ""}`}
          title={t("tools.sortRecentHint")}
        >
          <Clock3 className="h-3.5 w-3.5" />
          {t("tools.sortRecent")}
          <span className="chip-n">{usedCount}</span>
        </button>
      </div>
      {sortMode === "recent" ? (
        <section className="mb-6">
          <div className="mb-2.5 flex items-center gap-2.5">
            <span className="section-title">{t("tools.sortRecent")}</span>
            <span className="text-caption tabular-nums text-tertiary">{recentTools.length}</span>
            <HelpTip text={t("tools.sortRecentHint")} />
            <span className="sec-rule" aria-hidden />
          </div>
          <div className="grid gap-3 [grid-template-columns:repeat(auto-fill,minmax(240px,1fr))]">
            {recentTools.map(({ entry, count }) => (
              <ToolGridCard key={entry.key} entry={entry} count={count} onOpen={setView} />
            ))}
          </div>
        </section>
      ) : (
        visibleGroups.map((group) => (
          <section key={group} className="mb-6">
            {/* 单类筛选时 chip 已经把这类写在上面了，标题行会变成同一句话念两遍；
                只有「全部」视图才需要分节标题把四段隔开。 */}
            {groupFilter === "all" && (
              <div className="mb-2.5 flex items-center gap-2.5">
                <span className="section-title">{t(`tools.group.${group}`)}</span>
                <span className="text-caption tabular-nums text-tertiary">
                  {gridToolsInGroup(group).length}
                </span>
                <span className="sec-rule" aria-hidden />
              </div>
            )}
            <div className="grid gap-3 [grid-template-columns:repeat(auto-fill,minmax(240px,1fr))]">
              {gridToolsInGroup(group).map((entry) => (
                <ToolGridCard key={entry.key} entry={entry} onOpen={setView} />
              ))}
            </div>
          </section>
        ))
      )}
    </div>
  );
}
