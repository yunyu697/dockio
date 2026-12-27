/**
 * 监控页的启动预热。
 *
 * 为什么要有它：温度与风扇卡片原来都是「Mount 才去问」——用户在仪表盘停留两秒再点开监控，
 * 见面先是一张空卡，然后等管道往返（服务 280 ms 起，读不出一律走兜底还要更久）。
 * 这些读数跟「用户点没点开这一页」无关，硬件一直在那儿，所以应用一启动就该读。
 *
 * 这里只做一件事：启动时并发拉一次，落一份带时间戳的模块级快照。
 * 组件首帧拿它占位，随后照旧读真值覆盖；快照太旧就不给，避免把几分钟前的数字当现况。
 */

import {
  fanChannels,
  fanProfiles,
  fanServiceStatus,
  queryThermal,
  type FanChannelSnapshot,
  type FanProfileState,
  type FanServiceStatus,
  type ThermalSnapshot,
} from "@/bridge/tauri";

export type MonitorWarm = {
  /** 采集时刻（本机毫秒） */
  at: number;
  thermal?: ThermalSnapshot;
  channels?: FanChannelSnapshot;
  profiles?: FanProfileState;
  status?: FanServiceStatus;
};

/** 超过这个年龄的预热值不再用于首帧：宁可空一帧，也不拿过期的温度当现况。 */
export const WARM_MAX_AGE_MS = 15_000;

let warm: MonitorWarm | null = null;
let inflight: Promise<MonitorWarm> | null = null;

/**
 * 启动即读。重复调用复用在跑的那一次，不会把管道问两遍。
 * 单条失败不影响其它：热路径最怕一个跟不上把三份全拖黄。
 */
export function primeMonitor(): Promise<MonitorWarm> {
  if (inflight) return inflight;

  inflight = (async () => {
    const at = Date.now();
    const [status, thermal, channels, profiles] = await Promise.all([
      fanServiceStatus().catch(() => undefined),
      queryThermal(false).catch(() => undefined),
      fanChannels(false).catch(() => undefined),
      fanProfiles().catch(() => undefined),
    ]);
    const next: MonitorWarm = { at, status, thermal, channels, profiles };
    if (thermal || channels || profiles) warm = next;
    inflight = null;
    return next;
  })();

  return inflight;
}

/** 拿预热值：只认还没过期的；过期返回 null，让页面自己去读。 */
export function takeWarm(maxAgeMs = WARM_MAX_AGE_MS): MonitorWarm | null {
  if (!warm) return null;
  if (Date.now() - warm.at > maxAgeMs) return null;
  return warm;
}

/** 页面自己读完真值后回填一份，离开再回来就不用等下一次预热。 */
export function seedWarm(patch: Partial<Omit<MonitorWarm, "at">>) {
  const base: MonitorWarm = warm ?? { at: Date.now() };
  const next: MonitorWarm = { ...base, ...patch, at: Date.now() };
  if (next.thermal || next.channels || next.profiles || next.status) warm = next;
}
