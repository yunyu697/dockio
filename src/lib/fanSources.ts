import type { TFunction } from "i18next";
import type { FanProfileSource } from "@/bridge/tauri";

/** 上次选过的温度源。31 路里挑过一次，下次不该再从头上找一遍。 */
export const SOURCE_LAST_KEY = "dockio.fan.lastSource";

/**
 * 温度源按硬件归类。只用来给选择面板分组，不参与任何匹配或判断——
 * 归错组最多是位置不理想，不会让人选不到。
 */
export type SourceGroup = "cpu" | "board" | "gpu" | "drive" | "other";

const GROUP_ORDER: SourceGroup[] = ["cpu", "board", "gpu", "drive", "other"];

type SourceLike = { id: string; name?: string };

export function groupOfSource(source: SourceLike): SourceGroup {
  const text = `${source.id} ${source.name ?? ""}`.toLowerCase();
  // 显卡先判：AMD 的显存/热点温度叫 GPU Core、GPU Hot Spot，名字里带 core，
  // 先判处理器会把它们归到处理器组（机侧已复现）。
  if (/(gpu|radeon|geforce|nvidia|amdgpu|vddc|hot ?spot|vram)/.test(text)) return "gpu";
  // 主板也先于处理器：Nuvoton 的 CPU Core 属于主板 SuperIO 的一路，
  // 它名字里同样带 cpu/core，先判处理器会被错分到处理器组。
  if (/(nuvoton|it87|super io|board|mainboard|mag |tomahawk|chipset|vrm|motherboard|acpi)/.test(text)) {
    return "board";
  }
  if (/(cpu|core|ryzen|intel|package|ccd|tdie|threadripper)/.test(text)) return "cpu";
  if (/(drive|ssd|hdd|nvme|samsung|wds|wdc|micron|asgard|seagate|toshiba|crucial|disk|hgst|evo)/.test(text)) return "drive";
  return "other";
}

function splitSource(source: SourceLike): { hw: string; sensor: string } {
  const rawId = (source.id ?? "").trim();
  const cut = rawId.indexOf("::");
  const hw = (cut >= 0 ? rawId.slice(0, cut) : "").trim();
  const tail = (cut >= 0 ? rawId.slice(cut + 2) : rawId).trim();
  const sensor = (source.name ?? "").trim() || tail;
  return { hw, sensor };
}

/**
 * 硬盘硬件短名。
 *
 * 一块机器上可能挂多块盘，原始传感器都叫 Temperature / Composite Temperature；
 * 「硬盘」组里只写「综合温度」会分不清是哪块盘，所以带上前缀：
 * 西部数据 SN750 500G / 阿斯加特 AN3 / 东芝 Q300 / 镁光 M600。
 * 认得的型号只做展示层归一，不参与任何匹配，也不写回 source id。
 */
function driveHardwareShort(hwRaw: string, t: TFunction): string {
  const clean = hwRaw.replace(/_/g, " ").replace(/\s+/g, " ").trim().replace(/\.$/, "");
  if (!clean) return "";
  const wdSn750 = clean.match(/^WDS(\d+)G3X0C/i);
  if (wdSn750) return t("monitor.fan.sourceName.wdSn750", { cap: wdSn750[1] });
  const base = clean.split(" ").slice(0, 2).join(" ");
  if (/^WDS/i.test(base)) {
    return `${t("monitor.fan.sourceBrand.wd")} ${base}`;
  }
  if (/^WD\b|^Western Digital\b/i.test(base)) {
    return base.replace(/^Western Digital\b|^WD\b/i, t("monitor.fan.sourceBrand.wd"));
  }
  if (/^Asgard\b/i.test(base)) {
    return base.replace(/^Asgard\b/i, t("monitor.fan.sourceBrand.asgard"));
  }
  if (/^TOSHIBA\b/i.test(base)) {
    return base.replace(/^TOSHIBA\b/i, t("monitor.fan.sourceBrand.toshiba"));
  }
  if (/^Micron\b/i.test(base)) {
    return base.replace(/^Micron\b/i, t("monitor.fan.sourceBrand.micron"));
  }
  return base || clean;
}

/**
 * 温度源的易懂显示名。
 *
 * sidecar 报上来的是硬件原始传感器名（Core Max / GPU Hot Spot / Temperature #2 /
 * Composite Temperature），直接铺到界面上，不熟硬件的人看不懂哪一路对应 CPU、显卡还是硬盘。
 * 这里只改显示：按传感器类型 + 硬件归属翻成「CPU 最高核心温度」「显卡热点温度」
 * 「西部数据 SN750 500G · 综合温度」这类说法；保存与匹配仍用原始 source.id。
 */
export function friendlySourceName(source: SourceLike, t: TFunction): string {
  const { hw, sensor } = splitSource(source);
  const s = sensor.trim();
  if (!s) return t("monitor.fan.fieldSource");
  const group = groupOfSource({ id: source.id ?? "", name: s });

  if (/^core max$/i.test(s)) return t("monitor.fan.sourceName.cpuCoreMax");
  if (/^core average$/i.test(s)) return t("monitor.fan.sourceName.cpuCoreAvg");
  if (/^cpu package$/i.test(s)) return t("monitor.fan.sourceName.cpuPackage");
  if (/^cpu core$/i.test(s)) {
    return group === "board" ? t("monitor.fan.sourceName.boardCpu") : t("monitor.fan.sourceName.cpuCore");
  }
  let m = s.match(/^cpu core\s*#?\s*(\d+)$/i);
  if (m) return t("monitor.fan.sourceName.cpuCoreN", { n: m[1] });
  if (/^gpu core$/i.test(s)) return t("monitor.fan.sourceName.gpuCore");
  if (/^gpu hot ?spot$/i.test(s)) return t("monitor.fan.sourceName.gpuHotSpot");
  if (/^gpu memory$/i.test(s)) return t("monitor.fan.sourceName.gpuMemory");
  if (/^gpu vr\b/i.test(s)) return t("monitor.fan.sourceName.gpuVr");

  if (/^composite temperature$/i.test(s)) {
    if (group === "drive") {
      return t("monitor.fan.sourceName.driveComposite", { drive: driveHardwareShort(hw, t) });
    }
    return t("monitor.fan.sourceName.temp");
  }
  m = s.match(/^temperature\s*#?\s*(\d+)$/i);
  if (m) {
    if (group === "drive") {
      return t("monitor.fan.sourceName.driveSensorN", { drive: driveHardwareShort(hw, t), n: m[1] });
    }
    if (group === "board") return t("monitor.fan.sourceName.boardSensorN", { n: m[1] });
    return t("monitor.fan.sourceName.sensorN", { n: m[1] });
  }
  if (/^temperature$/i.test(s)) {
    if (group === "drive") {
      return t("monitor.fan.sourceName.driveTemp", { drive: driveHardwareShort(hw, t) });
    }
    return t("monitor.fan.sourceName.temp");
  }

  if (group === "drive" && hw) {
    return t("monitor.fan.sourceName.driveGeneric", { drive: driveHardwareShort(hw, t), sensor: s });
  }
  return s;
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
  labels: {
    group: (group: SourceGroup) => string;
    recent: string;
    name: (source: FanProfileSource) => string;
  },
): { groups: SourceBucket[]; matched: FanProfileSource[] } {
  const q = query.trim().toLowerCase();
  const matched = q
    ? sources.filter((s) => {
        const label = labels.name(s).toLowerCase();
        return label.includes(q) || s.name.toLowerCase().includes(q) || s.id.toLowerCase().includes(q);
      })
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
