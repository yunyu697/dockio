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
  | "cleanupPlan"
  | "cleanupLog"
  | "systemJunk";

/** Detail views reachable from the grid (everything except the grid itself). */
export type ToolDetailView = Exclude<ToolView, "grid">;

export type ToolGroup = "cleanup" | "hardware" | "network" | "interaction";

/** Grid groups, in display order. */
export const TOOL_GROUPS: readonly ToolGroup[] = [
  "cleanup",
  "hardware",
  "network",
  "interaction",
];

/** Tile flavours the .tile-* CSS still defines. The grid itself only uses the
 * two families below, but Cleanup / Rules / inline chips keep the older pair. */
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
 * Eight colours made the grid read like a toy shelf and left the user guessing
 * what a colour meant. Two families now carry the only distinction that
 * matters at a glance:
 *
 *   cyan   — read-only: looks at the machine, changes nothing
 *   orange — writes: uninstalls, renames, deletes, flips a system setting
 *
 * Violet is deliberately unused: colour on this page is a semantics channel,
 * not decoration.
 */
const TOOL_TONES: Record<string, ToolTone> = {
  // Read-only
  largeFiles: "cyan",
  duplicates: "cyan",
  diskUsage: "cyan",
  hardware: "cyan",
  systemInfo: "cyan",
  processes: "cyan",
  disks: "cyan",
  diskDrives: "cyan",
  memoryModules: "cyan",
  graphics: "cyan",
  monitors: "cyan",
  tasks: "cyan",
  envVars: "cyan",
  fonts: "cyan",
  network: "cyan",
  netdiag: "cyan",
  firewall: "orange",
  networkShares: "cyan",
  hash: "cyan",
  profiles: "cyan",
  updates: "cyan",

  // Writes system or file state
  uninstall: "orange",
  startup: "orange",
  thisPc: "orange",
  contextMenu: "orange",
  clipboard: "orange",
  rename: "orange",
  trayToggles: "orange",
  policy: "orange",
  power: "orange",
  wsl: "orange",
  cleanupPlan: "orange",
  cleanupLog: "cyan",
  systemJunk: "orange",
};

export function toneForTool(key: string): ToolTone {
  return TOOL_TONES[key] ?? "cyan";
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