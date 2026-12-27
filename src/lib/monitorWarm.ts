/**
 * 监控页的启动预热。
 *
 * 为什么要有它：温度与风扇卡片原来都是「Mount 才去问」——用户在仪表盘停留两秒再点开监控，
 * 见面先是一张空卡，然后等管道往返（服务 280 ms 起，读不出一律走兜底还要更久）。
 * 这些读数跟「用户点没点开这一页」无关，硬件一直在那儿，所以应用一启动就该读。
 *
 * 5.4.0 之前是「启动后 200 ms 打一发，失败就算了」：应用刚起时 Rust 侧的管道客户端
 * 还在建连，这一发经常空手而归，于是预热永久为空；再加快照 15 s 就判过期，
 * 用户开机三五分钟再点开监控，首帧照样是空的——「点开页面还要等」的毛病没好。
 * 现在两件事一起补：**读不到就重试**（0.2 s → 1 s → 3 s），**读到了就保温**
 * （窗口可见且不在监控页时每 15 s 静默刷一次，快照保鲜期放到 30 s）。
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
export const WARM_MAX_AGE_MS = 30_000;

/** 首次读空的退避：应用刚起时管道还没通，隔一拍再问往往就有了。 */
const RETRY_DELAYS_MS = [0, 1000, 3000];

/** 保温间隔：比监控页自己的 10 s 轮询稀一档，且只在「没人在看监控页」时跑。 */
const KEEP_INTERVAL_MS = 15_000;

let warm: MonitorWarm | null = null;
let inflight: Promise<MonitorWarm> | null = null;

/** 一次完整的四路读取。单条失败不影响其它：一个跟不上不该把四份全拖黄。 */
async function pullOnce(): Promise<MonitorWarm> {
  const at = Date.now();
  const [status, thermal, channels, profiles] = await Promise.all([
    fanServiceStatus().catch(() => undefined),
    queryThermal(false).catch(() => undefined),
    fanChannels(false).catch(() => undefined),
    fanProfiles().catch(() => undefined),
  ]);
  return { at, status, thermal, channels, profiles };
}

/** 这一发算不算「读成了」：服务在跑，且通道与方案都拿到了。 */
function usable(got: MonitorWarm): boolean {
  return (
    got.status?.installed === true &&
    got.status.state === "Running" &&
    got.channels?.ok === true &&
    got.profiles?.ok === true
  );
}

/**
 * 启动即读。重复调用复用在跑的那一次，不会把管道问两遍。
 * 读不到就按退避再来，最多三发；中间那次哪怕只拿到一部分，也先落一份占位。
 */
export function primeMonitor(): Promise<MonitorWarm> {
  if (inflight) return inflight;

  inflight = (async () => {
    let last: MonitorWarm = { at: Date.now() };
    for (const delay of RETRY_DELAYS_MS) {
      if (delay > 0) await new Promise((resolve) => window.setTimeout(resolve, delay));
      const got = await pullOnce();
      last = got;
      if (usable(got)) {
        warm = got;
        break;
      }
      // 半份也要：管道通了一路就先让首帧有点东西，下一发会覆盖。
      if (got.thermal || got.channels || got.profiles) warm = got;
    }
    inflight = null;
    return last;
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

/**
 * 保温：窗口可见、且用户不在监控页时，定期把预热刷新一遍。
 *
 * 监控页自己每 10 s 轮一次、读完还会 seedWarm，所以那一刻不需要保温——
 * 两处同时打管道只是白烧 CPU。窗口在后台时也不打：读数没人看。
 */
export function keepWarm(intervalMs = KEEP_INTERVAL_MS): () => void {
  const tick = () => {
    if (document.visibilityState !== "visible") return;
    if (window.location.hash.startsWith("#/monitor")) return;
    void primeMonitor().catch(() => {});
  };
  const timer = window.setInterval(tick, intervalMs);
  return () => window.clearInterval(timer);
}
