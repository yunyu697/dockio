import {
  Activity,
  AlarmClock,
  CalendarClock,
  ClipboardList,
  Container,
  Copy,
  Cylinder,
  FileSearch,
  Globe,
  HardDrive,
  Hash,
  Info,
  MemoryStick,
  Monitor,
  MousePointerClick,
  Package,
  PackageX,
  PanelTop,
  PieChart,
  Radar,
  Rocket,
  ScrollText,
  Share2,
  Shield,
  Shuffle,
  SlidersHorizontal,
  Terminal,
  Tv,
  Trash2,
  Type,
  Users,
  Video,
  Zap,
  type LucideIcon,
} from "lucide-react";

/**
 * Single catalog for the Tools grid, the top-bar search and the hardware tabs.
 * Adding a tool means adding one entry here; the grid, search and grouping all
 * read from it, so they cannot drift apart.
 */

export type ToolView =
  | "grid"
  | "namespace"
  | "policy"
  | "startup"
  | "processes"
  | "systemInfo"
  | "uninstall"
  | "network"
  | "firewall"
  | "contextMenu"
  | "hash"
  | "largeFiles"
  | "diskUsage"
  | "duplicates"
  | "clipboard"
  | "rename"
  | "trayToggles"
  | "disks"
  | "envVars"
  | "fonts"
  | "tasks"
  | "power"
  | "profiles"
  | "updates"
  | "graphics"
  | "diskDrives"
  | "memoryModules"
  | "networkShares"
  | "monitors"
  | "wsl"
  | "netdiag"
  | "traffic"
  | "cleanupPlan"
  | "cleanupLog"
  | "systemJunk";

/** Detail views reachable from the grid (everything except the grid itself). */
export type ToolDetailView = Exclude<ToolView, "grid">;

/** 仪表盘顶部常用工具条：右侧自定义最多固定 3 个，与左侧最近 3 个对齐。 */
export const QUICK_TOOL_LIMIT = 3;
/** 最近使用序列上限，与后端 `TOOL_RECENT_LIMIT` 同口径。 */
export const TOOL_RECENT_LIMIT = 32;

export type ToolGroup = "cleanup" | "hardware" | "network" | "interaction";

/** Grid groups, in display order. */
export const TOOL_GROUPS: readonly ToolGroup[] = [
  "cleanup",
  "hardware",
  "network",
  "interaction",
];

/** Tile flavours the .tile-* CSS still defines. The grid uses one tone per
 * group (GROUP_TONE); Cleanup / Rules / inline chips keep reusing the names. */
export type ToolTone =
  | "blue"
  | "teal"
  | "green"
  | "orange"
  | "red"
  | "violet"
  | "amber"
  | "cyan";

/**
 * 分类色：颜色只回答一个问题——这张卡属于哪一类。
 *
 * 2026-12-25 之前这里是按「只读 / 会写」分两族（青 / 橙）。问题是网格上还有
 * 第二个维度（功能分类），一条颜色通道塞不下两件事：要么分类看不见，要么读写
 * 看不见。用户要的是分类，所以颜色让给分类，「会不会改系统」交给详情页的确认框。
 *
 * 四色取自既有 tile 词表，紫色不用（它是 Palune 之类的可选支，不当语义色）：
 * 青 172° / 蓝 199° / 绿 142° / 橙 32°，最小色相隔 32°。
 */
export const GROUP_TONE: Record<ToolGroup, ToolTone> = {
  cleanup: "teal",
  hardware: "blue",
  network: "green",
  interaction: "orange",
};

export function toneForGroup(group: ToolGroup): ToolTone {
  return GROUP_TONE[group];
}

export interface ToolEntry {
  /** i18n key suffix: the card title is `tools.<key>`. */
  key: string;
  view: ToolDetailView;
  icon: LucideIcon;
  group: ToolGroup;
}

export const TOOLS: readonly ToolEntry[] = [
  // 清理与空间
  { key: "largeFiles", view: "largeFiles", icon: FileSearch, group: "cleanup" },
  { key: "duplicates", view: "duplicates", icon: Copy, group: "cleanup" },
  { key: "diskUsage", view: "diskUsage", icon: PieChart, group: "cleanup" },
  { key: "wsl", view: "wsl", icon: Container, group: "cleanup" },
  { key: "cleanupPlan", view: "cleanupPlan", icon: AlarmClock, group: "cleanup" },
  { key: "cleanupLog", view: "cleanupLog", icon: ScrollText, group: "cleanup" },
  { key: "systemJunk", view: "systemJunk", icon: Trash2, group: "cleanup" },
  { key: "uninstall", view: "uninstall", icon: PackageX, group: "cleanup" },

  // 系统与硬件
  { key: "systemInfo", view: "systemInfo", icon: Info, group: "hardware" },
  { key: "processes", view: "processes", icon: Activity, group: "hardware" },
  { key: "disks", view: "disks", icon: HardDrive, group: "hardware" },
  { key: "diskDrives", view: "diskDrives", icon: Cylinder, group: "hardware" },
  { key: "memoryModules", view: "memoryModules", icon: MemoryStick, group: "hardware" },
  { key: "graphics", view: "graphics", icon: Video, group: "hardware" },
  { key: "monitors", view: "monitors", icon: Tv, group: "hardware" },
  { key: "tasks", view: "tasks", icon: CalendarClock, group: "hardware" },
  { key: "power", view: "power", icon: Zap, group: "hardware" },
  { key: "envVars", view: "envVars", icon: Terminal, group: "hardware" },
  { key: "fonts", view: "fonts", icon: Type, group: "hardware" },

  // 网络
  { key: "network", view: "network", icon: Globe, group: "network" },
  { key: "netdiag", view: "netdiag", icon: Radar, group: "network" },
  { key: "traffic", view: "traffic", icon: Activity, group: "network" },
  { key: "networkShares", view: "networkShares", icon: Share2, group: "network" },
  { key: "firewall", view: "firewall", icon: Shield, group: "network" },

  // 交互与外观
  { key: "startup", view: "startup", icon: Rocket, group: "interaction" },
  { key: "thisPc", view: "namespace", icon: Monitor, group: "interaction" },
  { key: "contextMenu", view: "contextMenu", icon: MousePointerClick, group: "interaction" },
  { key: "clipboard", view: "clipboard", icon: ClipboardList, group: "interaction" },
  { key: "rename", view: "rename", icon: Shuffle, group: "interaction" },
  { key: "hash", view: "hash", icon: Hash, group: "interaction" },
  { key: "profiles", view: "profiles", icon: Users, group: "interaction" },
  { key: "updates", view: "updates", icon: Package, group: "interaction" },
  { key: "trayToggles", view: "trayToggles", icon: PanelTop, group: "interaction" },
  { key: "policy", view: "policy", icon: SlidersHorizontal, group: "interaction" },
];

/** Detail views that share the hardware tab strip, in tab order. */
export const HARDWARE_TABS: readonly ToolDetailView[] = [
  "systemInfo",
  "disks",
  "diskDrives",
  "memoryModules",
  "graphics",
  "monitors",
];

export function toolsInGroup(group: ToolGroup): readonly ToolEntry[] {
  return TOOLS.filter((tool) => tool.group === group);
}

/**
 * The six read-only hardware views share one page with a tab strip, so the grid
 * shows a single entry for them instead of six near-duplicate cards.
 */
export const HARDWARE_ENTRY: ToolEntry = {
  key: "hardware",
  view: "systemInfo",
  icon: HardDrive,
  group: "hardware",
};

/** Entries rendered in the grid for one group, in display order. */
export function gridToolsInGroup(group: ToolGroup): ToolEntry[] {
  if (group !== "hardware") return [...toolsInGroup(group)];
  const rest = toolsInGroup("hardware").filter(
    (tool) => !HARDWARE_TABS.includes(tool.view),
  );
  return [HARDWARE_ENTRY, ...rest];
}

/**
 * Which group a detail view belongs to — the detail header shows it as a badge,
 * so a tool opened from the palette or a deep link still says where it lives.
 * The six hardware views are in TOOLS already; anything unmapped falls back to
 * the group that owns the most views, never to a silent "no category".
 */
export function groupOfView(view: ToolView): ToolGroup {
  const hit = TOOLS.find((tool) => tool.view === view);
  return hit ? hit.group : "interaction";
}