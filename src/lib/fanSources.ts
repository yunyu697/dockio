import type { FanProfileSource } from "@/bridge/tauri";

/** 上次选过的温度源。31 路里挑过一次，下次不该再从头上找一遍。 */
export const SOURCE_LAST_KEY = "dockio.fan.lastSource";

/**
 * 温度源按硬件归类。只用来给选择面板分组，不参与任何匹配或判断——
 * 归错组最多是位置不理想，不会让人选不到。
 */
export type SourceGroup = "cpu" | "board" | "gpu" | "drive" | "other";

const GROUP_ORDER: SourceGroup[] = ["cpu", "board", "gpu", "drive", "other"];

export function groupOfSource(source: FanProfileSource): SourceGroup {
  const text = `${source.id} ${source.name}`.toLowerCase();
  // 显卡先判：AMD 的显存/热点温度叫 GPU Core、GPU Hot Spot，名字里带 core，
  // 先判处理器会把它们归到处理器组（机侧已复现）。
  if (/(gpu|radeon|geforce|nvidia|amdgpu|vddc|hot ?spot|vram)/.test(text)) return "gpu";
  if (/(cpu|core|ryzen|intel|package|ccd|tdie|threadripper)/.test(text)) return "cpu";
  if (/(nuvoton|it87|super io|board|mainboard|mag |tomahawk|chipset|vrm|motherboard|acpi)/.test(text)) {
    return "board";
  }
  if (/(drive|ssd|hdd|nvme|samsung|wdc|seagate|toshiba|crucial|disk|hgst|evo)/.test(text)) return "drive";
  return "other";
}

export function readLastSourceId(): string {
  try {
    return window.localStorage.getItem(SOURCE_LAST_KEY) ?? "";
  } catch {
    return "";
  }
}

export function rememberSourceId(id: string) {
  try {
    window.localStorage.setItem(SOURCE_LAST_KEY, id);
  } catch {
    // 记不住就算了，不影响选择本身。
  }
}

export type SourceBucket = { key: string; label: string; items: FanProfileSource[] };

/**
 * 分组顺序：最近用过的一组置顶（没有搜索词时），其余按 CPU / 主板 / 显卡 / 硬盘 / 其他。
 * 搜索词直接过滤名字与 id —— 「core」「radeon」「nvme」都能打。
 */
export function buildSourceGroups(
  sources: FanProfileSource[],
  query: string,
  labels: { group: (group: SourceGroup) => string; recent: string },
): { groups: SourceBucket[]; matched: FanProfileSource[] } {
  const q = query.trim().toLowerCase();
  const matched = q
    ? sources.filter((s) => s.name.toLowerCase().includes(q) || s.id.toLowerCase().includes(q))
    : sources;
  const lastId = readLastSourceId();
  const recent = q ? undefined : matched.find((s) => s.id === lastId);
  const groups: SourceBucket[] = [];
  if (recent) {
    groups.push({ key: "recent", label: labels.recent, items: [recent] });
  }
  for (const group of GROUP_ORDER) {
    const items = matched.filter((s) => groupOfSource(s) === group && s.id !== recent?.id);
    if (items.length > 0) {
      groups.push({ key: group, label: labels.group(group), items });
    }
  }
  return { groups, matched };
}
