import { useEffect, useRef, useState } from "react";

/**
 * 曲线拖点的两只手形光标（批 CG6）。
 *
 * 系统自带的 grab 手在浅色绘图区上只有一层细边，指针落在折点附近时几乎看不出
 * 「现在能抓住这个点」。这两只 32×32 的手形显式用白底 + 深色 1.4px 描边画出来，
 * 按下时换成淡蓝底并把描边加粗，拖动全程都能一眼看到手在哪、抓着谁。
 */
const HAND_BODY =
  "M23 5.5V20c0 2.2-1.8 4-4 4h-7.3c-1.1 0-2.1-.4-2.9-1.2L3 15.3l1.5-1.5c.3-.3.7-.5 1.2-.5.3 0 .6.1.8.3L9 15V5.5C9 4.7 9.7 4 10.5 4S12 4.7 12 5.5V12h1V3.5C13 2.7 13.7 2 14.5 2S16 2.7 16 3.5V12h1V4.5C17 3.7 17.7 3 18.5 3S20 3.7 20 4.5V12h1V5.5c0-.8.7-1.5 1.5-1.5S23 4.7 23 5.5z";
const handCursor = (fill: string, stroke: string, strokeWidth: number) =>
  `url("data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">` +
      `<g transform="translate(2.5 2.5) scale(1.12)">` +
      `<path d="${HAND_BODY}" fill="${fill}" stroke="${stroke}" stroke-width="${strokeWidth}" stroke-linejoin="round"/>` +
      `</g></svg>`,
  )}") 16 16, grab`;
const GRAB_CURSOR = handCursor("#ffffff", "#0f172a", 1.4);
const GRABBING_CURSOR = `${handCursor("#dbeafe", "#0b1220", 1.75).replace(", grab", "")}, grabbing`;

/** 定速预览：一条水平轨道 + 刻度 + 当前值，只读。磁贴上不摆可拖的滑块，改值一律走编辑。 */

/**
 * 风扇卡与方案弹窗共用的两张图。
 *
 * 这两张图是「看得懂在干什么」的唯一载体：定速一条轨道，曲线一根带刻度的折线。
 * 磁贴里用 compact，弹窗里用大尺寸，同一份几何，不各画一套。
 */

/** 定速预览：一条水平轨道 + 刻度 + 当前值，只读。磁贴上不摆可拖的滑块，改值一律走编辑。 */
export function TrackPreview({ percent, flush }: { percent: number; flush?: boolean }) {
  const raw = Number.isFinite(percent) ? percent : 0;
  const clamped = Math.max(0, Math.min(100, Math.round(raw)));

  return (
    <div
      className={flush ? "" : "mt-2"}
      data-fan-track-preview="1"
      aria-label={`fan track ${clamped}%`}
    >
      <div className="relative h-1.5 w-full rounded-full bg-inset">
        <div
          className="absolute inset-y-0 left-0 rounded-full bg-accent"
          style={{ width: `${clamped}%` }}
        />
        <div
          className="absolute top-1/2 h-3 w-3 -translate-y-1/2 rounded-full border-2 border-accent bg-inset"
          style={{ left: `calc(${clamped}% - 0.375rem)` }}
        />
      </div>
      {/* 有刻度的轨道才看得出「45%」在全程里偏哪边。 */}
      <div className="mt-1 flex items-center justify-between text-footnote text-secondary">
        <span>0%</span>
        <span className="text-primary">{clamped}%</span>
        <span>100%</span>
      </div>
    </div>
  );
}

/**
 * 曲线预览：带温度轴与占比轴，按容器宽度等比铺满。
 *
 * 轴域**由方案自己定**，不钉死在 100 °C：
 * - 常规方案（末点 ≤ 100 °C）横轴仍是 30–100，外观与 5.1.0 一致；
 * - 末点超过 100 °C 时（显卡热点的 110/120 那种），轴自动延到 10 的整数倍，
 *   不再把三个点压到同一条竖线上；
 * - 末点之后按末点值画一段水平延线——方案说 110 °C 满转，那图上就是到 110 才满，
 *   再往上是一条 100% 的横线。**不给「超过多少度强制满转」这类提示**：那会把
 *   「方案怎么写的」和「软件怎么兜的」混成一句话，反而制造歧义。
 */
export function CurvePreview({
  points,
  compact,
  flush,
  live,
  activeIndex = null,
  onHoverPoint,
  draggable = false,
  onPointDrag,
  tempFloor,
  height,
  fill = false,
}: {
  points: [number, number][];
  compact?: boolean;
  /** 弹窗里由外框管间距，图自己不要再顶一层 margin。 */
  flush?: boolean;
  /** 服务这一轮 tick 算出来的工作点（温度 + 占空比）。停用的方案不给，图上就没有光点。 */
  live?: { temp: number; percent: number } | null;
  /**
   * 与左栏折点表联动用：原始数组下标（不是排序后下标）。
   * 只影响这一点的描边与半径，几何（折线、轴域、刻度）一律不动——
   * 表里挪一行不该让图换一副样子。
   */
  activeIndex?: number | null;
  /** 鼠标在图上某一点上时回报原始下标，离开报 null。 */
  onHoverPoint?: (index: number | null) => void;
  /**
   * 允许直接拖点。只给弹窗：磁贴是只读预览，图上不该出现能拖的东西。
   * 拖动与方向键微调都走 `onPointDrag` 回传，图自己不存数据——数据的真身是 draft.points。
   */
  draggable?: boolean;
  /** 拖点 / 方向键微调后的新值：原始下标（不是排序后下标）+ 新温度 + 新占比。 */
  onPointDrag?: (index: number, temp: number, percent: number) => void;
  /**
   * 拖点的温度下限（表单自己的 `TEMP_MIN`）。轴域左沿可能比它更低（方案里有 20 °C 的点时
   * `t0` 会到 20），不传就会出现「标签显示 25、写进档案变 30」的错位。
   */
  tempFloor?: number;
  /**
   * 覆盖默认高度（紧凑 142 / 弹窗 196）。弹窗右栏够宽够高时用更大的画布，
   * 图内字号不跟着放大——`W` 走实测、`H` 走传入值，刻度密度也随高度自适应。
   */
  height?: number;
  /** 随外层 flex 高度铺满（弹窗右栏用）：高度由容器给，`height` 变成下限。 */
  fill?: boolean;
}) {
  // 曲线按容器实测宽度重画：把 viewBox 宽钉死在 320 再靠 w-full 拉升，刻度数字与折点标签
  // 会跟着等比放大（726px 宽的磁贴上，图内字号比正文大两倍多），而且卡片越宽图越高。
  // 量到多少画多宽、高度恒定，图内文字永远是设计字号，磁贴高度也不再随宽度变。
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [boxW, setBoxW] = useState(0);
  const [boxH, setBoxH] = useState(0);
  // 拖动中的那个点：只用来画「跟着手走的点」和实时读数胶囊，数据本身已经写回 draft。
  const [drag, setDrag] = useState<{ index: number; temp: number; percent: number } | null>(null);
  useEffect(() => {
    const el = svgRef.current;
    if (!el) return;
    const apply = () => {
      const rect = el.getBoundingClientRect();
      const w = Math.round(rect.width);
      if (w > 0) setBoxW((prev) => (Math.abs(prev - w) >= 1 ? w : prev));
      if (fill) {
        const h = Math.round(rect.height);
        if (h > 0) setBoxH((prev) => (Math.abs(prev - h) >= 1 ? h : prev));
      }
    };
    apply();
    const ro = new ResizeObserver(apply);
    ro.observe(el);
    return () => ro.disconnect();
  }, [fill]);

  // 排序只为连线与轴域，origin 记着它原来在表里的第几行，联动才不会串行。
  const ordered = points
    .map(([temp, percent], origin) => ({ temp, percent, origin }))
    .sort((a, b) => a.temp - b.temp);
  const W = Math.max(240, boxW || 320);
  const minH = height ?? (compact ? 142 : 196);
  // fill 时 viewBox 必须与实测盒高一致（外层 min-h 已兜住下限），否则 SVG 会等比留边。
  const H = fill ? boxH || minH : minH;
  // 弹窗里字号按桌面阅读档放大：轴刻度 11.5 / 折点标签 12.5，胶囊 11.5；磁贴紧凑图保持 9px。
  // 弹窗的点更少时图会随右栏余高长高（fill），不是留一块空底板。
  const axisFont = compact ? 9 : 11.5;
  const pointFont = compact ? 9 : 12.5;
  const capsuleFont = compact ? 9 : 11.5;
  const capsuleH = compact ? 14 : 20;
  const padL = compact ? 30 : 38;
  const padR = compact ? 12 : 24;
  // 弹窗顶部留 28px：100% 顶点的百分比标签可以放到点的正上方，不再被挤到斜线上。
  const padT = compact ? 16 : 28;
  const padB = compact ? 20 : 30;
  const plotW = W - padL - padR;
  const plotH = H - padT - padB;

  const tempLo = ordered[0]?.temp ?? 30;
  const tempHi = ordered[ordered.length - 1]?.temp ?? 100;
  const t0 = Math.min(30, Math.floor(tempLo / 10) * 10);
  const t1 = Math.max(100, Math.ceil(tempHi / 10) * 10);
  const span = Math.max(10, t1 - t0);

  const clampPct = (v: number) => Math.min(100, Math.max(0, v));
  const x = (temp: number) =>
    padL + (Math.min(t1, Math.max(t0, temp)) - t0) / span * plotW;
  const y = (percent: number) => padT + (1 - clampPct(percent) / 100) * plotH;

  // 屏幕坐标 → 数据：viewBox 与 css 尺寸可能不等（窄卡里 W 有 240 的下限），两个方向各算一次比例。
  // 温度夹在**当前轴域**里而不是 30–120：轴是方案自己定的，拖不出绘图区，也就不会因为拖动去扩轴。
  const dragTempLo = Math.max(t0, tempFloor ?? t0);
  const toData = (clientX: number, clientY: number) => {
    const el = svgRef.current;
    if (!el) return null;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const vx = (clientX - rect.left) * (W / rect.width);
    const vy = (clientY - rect.top) * (H / rect.height);
    return {
      temp: Math.round(Math.min(t1, Math.max(dragTempLo, t0 + ((vx - padL) / plotW) * span))),
      percent: Math.round(Math.min(100, Math.max(0, 100 * (1 - (vy - padT) / plotH)))),
    };
  };

  const beginDrag = (origin: number, temp: number, percent: number, pointerId: number) => {
    if (!draggable || !onPointDrag) return;
    setDrag({ index: origin, temp, percent });
    // 指针捕获挂到 svg 上：手滑出图外也还收得到 move，松手一定收得到 up。
    svgRef.current?.setPointerCapture?.(pointerId);
  };

  const moveDrag = (clientX: number, clientY: number) => {
    if (!drag || !onPointDrag) return;
    const next = toData(clientX, clientY);
    if (!next) return;
    if (next.temp === drag.temp && next.percent === drag.percent) return;
    setDrag({ index: drag.index, ...next });
    onPointDrag(drag.index, next.temp, next.percent);
  };

  const endDrag = (pointerId: number) => {
    if (!drag) return;
    setDrag(null);
    svgRef.current?.releasePointerCapture?.(pointerId);
  };

  /** 方向键微调：←/→ 改温度、↑/↓ 改占比，各 1 个单位（°C / %）。 */
  const nudge = (origin: number, temp: number, percent: number, key: string) => {
    if (!draggable || !onPointDrag) return false;
    let dt = 0;
    let dp = 0;
    if (key === "ArrowLeft") dt = -1;
    else if (key === "ArrowRight") dt = 1;
    else if (key === "ArrowUp") dp = 1;
    else if (key === "ArrowDown") dp = -1;
    else return false;
    const nextTemp = Math.min(t1, Math.max(dragTempLo, Math.round(temp) + dt));
    const nextPercent = Math.min(100, Math.max(0, Math.round(percent) + dp));
    if (nextTemp === Math.round(temp) && nextPercent === Math.round(percent)) return true;
    onPointDrag(origin, nextTemp, nextPercent);
    return true;
  };

  const line = ordered
    .map((point) => `${x(point.temp).toFixed(1)},${y(point.percent).toFixed(1)}`)
    .join(" ");

  // 几何指纹：表与图联动只改描边和半径，这串数字在 hover 前后必须一字不差。
  const pointFingerprint = ordered
    .map((point) => `${point.temp}/${point.percent}`)
    .join(",");

  // 刻度：每 20 °C 一档、轴右沿再补一档（30–100 时正好是 30/50/70/90/100，与旧图一致）。
  const step = span > 110 ? 30 : 20;
  const xTicks: number[] = [];
  for (let v = t0; v < t1 - 0.001; v += step) xTicks.push(v);
  xTicks.push(t1);
  const yTicks = [0, 50, 100];

  const tailFrom = ordered[ordered.length - 1];
  const hasTail = !!tailFrom && tempHi < t1 - 0.001;

  /**
   * 折点百分比标签的落位（批 AM）。
   *
   * 以前一律画在 `y - 6`：40%→65%→100% 这段上升线的标签正好骑在自己那段斜线上，
   * 图上最该看清的数字被自己的线压住。现在先试点上方，压到折线就翻到点下方，
   * 两边都压才退回上方——只挪文字，折线与轴域一律不动。
   */
  const labelSegs = ordered.map((point, i) => {
    const ax = x(point.temp);
    const ay = y(point.percent);
    // 末点没有下一段，就用它到绘图区右沿的水平延线当障碍。
    const next = ordered[i + 1];
    return {
      ax,
      ay,
      bx: next ? x(next.temp) : padL + plotW,
      by: next ? y(next.percent) : ay,
    };
  });
  const segAtX = (s: { ax: number; ay: number; bx: number; by: number }, px: number) =>
    s.bx === s.ax ? Math.min(s.ay, s.by) : s.ay + ((px - s.ax) / (s.bx - s.ax)) * (s.by - s.ay);
  const boxHitsLine = (bx0: number, by0: number, bw: number, bh: number) =>
    labelSegs.some((s) => {
      const lo = Math.min(s.ax, s.bx);
      const hi = Math.max(s.ax, s.bx);
      if (hi < bx0 - 1 || lo > bx0 + bw + 1) return false;
      const xa = Math.max(bx0, lo);
      const xb = Math.min(bx0 + bw, hi);
      const ya = segAtX(s, xa);
      const yb = segAtX(s, xb);
      return !(Math.max(ya, yb) < by0 - 1 || Math.min(ya, yb) > by0 + bh + 1);
    });
  const pointLabels = ordered.map((point) => {
    const cx = x(point.temp);
    const cy = y(point.percent);
    const text = `${Math.round(clampPct(point.percent))}%`;
    const tw = pointFont * 0.58 * text.length;
    // 贴到右沿的点标签右对齐并内缩，否则「100%」会顶出绘图区（AG4）。
    const nearRight = cx > padL + plotW - pointFont * 2.4;
    const left = nearRight ? padL + plotW - 2 - tw : cx - tw / 2;
    const upBaseline = cy - pointFont * 0.75;
    const downBaseline = cy + pointFont * 1.62;
    // 把标签所在行按字号折成障碍带，压到折线就翻面。
    const bandH = pointFont * 1.05;
    // 弹窗的顶部轴边距属于 SVG 画布，标签可以放在绘图区上沿之外，只要不出 SVG。
    const topLimit = compact ? padT : 1;
    let baseline = upBaseline;
    if (upBaseline - bandH < topLimit || boxHitsLine(left, upBaseline - bandH, tw, bandH)) {
      baseline = downBaseline;
    }
    if (
      baseline === downBaseline &&
      upBaseline - bandH >= topLimit &&
      boxHitsLine(left, downBaseline - bandH, tw, bandH)
    ) {
      baseline = upBaseline;
    }
    return { text, tw, left, baseline, nearRight, hidden: false };
  });
  // 高密度折点（尤其连续多个 100%）的百分比标签会互相压字：首尾两端优先保留，
  // 中间标签按实际文字框与已落位标签做碰撞检查，压到的直接不画（点与折线仍在）。
  const labelRects = pointLabels.map((box) => ({
    x0: box.left,
    x1: box.left + box.tw,
    y0: box.baseline - pointFont * 0.98,
    y1: box.baseline + pointFont * 0.2,
  }));
  const overlapsLabel = (a: (typeof labelRects)[number], b: (typeof labelRects)[number]) =>
    a.x0 < b.x1 + 4 && a.x1 > b.x0 - 4 && a.y0 < b.y1 + 2 && a.y1 > b.y0 - 2;
  const shownRects: typeof labelRects = [];
  const labelOrder = Array.from({ length: ordered.length }, (_, i) => i).sort((a, b) => {
    const rank = (i: number) => (i === ordered.length - 1 ? 0 : i === 0 ? 1 : 2);
    return rank(a) - rank(b);
  });
  labelOrder.forEach((index) => {
    if (shownRects.some((rect) => overlapsLabel(rect, labelRects[index]))) {
      pointLabels[index].hidden = true;
      return;
    }
    shownRects.push(labelRects[index]);
  });

  return (
    <svg
      ref={svgRef}
      viewBox={`0 0 ${W} ${H}`}
      height={fill ? "100%" : H}
      className={`w-full ${fill ? "h-full" : ""} ${flush ? "" : "mt-2"}`}
      role="img"
      data-fan-curve-preview="1"
      data-fan-curve-span={`${t0}-${t1}`}
      data-fan-curve-points={pointFingerprint}
      data-fan-curve-draggable={draggable ? "1" : "0"}
      aria-label="curve preview"
      // 拖动中手滑出图外也要跟手：捕获在 svg 上，move/up 都从这儿收。
      style={{ touchAction: "none" }}
      onPointerMove={(event) => moveDrag(event.clientX, event.clientY)}
      onPointerUp={(event) => endDrag(event.pointerId)}
      onPointerCancel={(event) => endDrag(event.pointerId)}
    >
      <rect
        x={padL}
        y={padT}
        width={plotW}
        height={plotH}
        rx="4"
        className={compact ? "fill-inset" : "fill-inset stroke-border-strong"}
        strokeWidth={compact ? undefined : "1"}
      />

      {yTicks.map((v) => (
        <g key={`y${v}`}>
          <line
            x1={padL}
            x2={padL + plotW}
            y1={y(v)}
            y2={y(v)}
            stroke="currentColor"
            strokeWidth="0.6"
            strokeDasharray="2 3"
            className="text-accent-line"
            opacity="0.5"
          />
          <text
            x={padL - 4}
            y={y(v) + axisFont * 0.34}
            textAnchor="end"
            fontSize={axisFont}
            fill="currentColor"
            className="text-secondary"
          >
            {v}%
          </text>
        </g>
      ))}

      {xTicks.map((v) => (
        <g key={`x${v}`}>
          <line
            x1={x(v)}
            x2={x(v)}
            y1={padT}
            y2={padT + plotH}
            stroke="currentColor"
            strokeWidth="0.6"
            strokeDasharray="2 3"
            className="text-accent-line"
            opacity="0.3"
          />
          <text
            x={x(v)}
            y={padT + plotH + (compact ? 12 : 15)}
            textAnchor="middle"
            fontSize={axisFont}
            fill="currentColor"
            className="text-secondary"
          >
            {/* 单位只写在最右一档，省掉与末档重叠的独立 °C 标注。 */}
            {v === t1 ? `${v}°C` : `${v}°`}
          </text>
        </g>
      ))}

      {/* 末点之后：按末点值延到轴右沿，表示「再热就是这个值」。 */}
      {hasTail ? (
        <line
          x1={x(tempHi)}
          y1={y(tailFrom.percent)}
          x2={padL + plotW}
          y2={y(tailFrom.percent)}
          stroke="currentColor"
          strokeWidth="1.6"
          strokeDasharray="3 2.5"
          className="text-accent"
          opacity="0.75"
          data-fan-curve-tail="1"
        />
      ) : null}

      <polyline
        points={line}
        fill="none"
        stroke="currentColor"
        strokeWidth={compact ? 1.6 : 2}
        strokeLinejoin="round"
        className="text-accent"
      />
      {ordered.map((point, index) => {
        const cx = x(point.temp);
        const cy = y(point.percent);
        const label = pointLabels[index];
        const dragging = drag?.index === point.origin;
        const active = dragging || (activeIndex != null && point.origin === activeIndex);
        const interactive = !!(onHoverPoint || draggable);
        const cursorStyle = draggable
          ? { cursor: dragging ? GRABBING_CURSOR : GRAB_CURSOR }
          : { cursor: "pointer" };
        return (
          <g key={point.origin}>
            {/*
              执行态：表里那一行被指着、或手正抓着这个点时，点要看得见地「站起来」——
              外圈光晕 + 细描边环 + 白边实心圆点。拖动手形自带深色描边，这圈光晕
              让「抓着的是哪一个折点」在图上也一眼可辨，几何位置一律不动。
            */}
            {active ? (
              <g pointerEvents="none" data-fan-point-active={point.origin}>
                <circle
                  cx={cx}
                  cy={cy}
                  r={dragging ? 10 : 8.5}
                  className="fill-accent"
                  opacity={dragging ? 0.16 : 0.1}
                />
                <circle
                  cx={cx}
                  cy={cy}
                  r={dragging ? 10 : 8.5}
                  fill="none"
                  className="stroke-accent"
                  strokeWidth={dragging ? 1.5 : 1.1}
                  opacity={dragging ? 0.85 : 0.6}
                />
                <circle
                  cx={cx}
                  cy={cy}
                  r="5"
                  className="fill-accent stroke-surface"
                  strokeWidth="2"
                />
              </g>
            ) : (
              <circle
                cx={cx}
                cy={cy}
                r={draggable ? (compact ? 3.2 : 3.8) : 2.4}
                className={draggable ? "fill-accent stroke-surface" : "fill-accent"}
                strokeWidth={draggable ? 1.4 : undefined}
              />
            )}
            {/* 拖动中的点由跟手胶囊报数；静态标签先让位，高密度重叠标签也不画。 */}
            {dragging || label.hidden ? null : (
              <text
                x={label.nearRight ? padL + plotW - 2 : cx}
                y={label.baseline}
                textAnchor={label.nearRight ? "end" : "middle"}
                fontSize={pointFont}
                fontWeight={compact ? 400 : 500}
                fill="currentColor"
                className={compact ? "text-secondary" : "text-primary"}
                pointerEvents="none"
              >
                {label.text}
              </text>
            )}
            {/*
              命中区比点大得多：R=11 的透明圆负责指针（原来 R=9 偏紧，小点要瞄很久）；
              有 hover 回调时它与表联动高亮，可拖时它还是按住就走的把手（Tab 也能落到它上面）。
              手形光标用带深色描边的自定义手，浅底上也看得清。
            */}
            {interactive ? (
              <circle
                cx={cx}
                cy={cy}
                r={draggable ? 11 : 9}
                fill="transparent"
                style={cursorStyle}
                data-fan-curve-point={point.origin}
                data-fan-curve-cursor={draggable ? (dragging ? "grabbing" : "grab") : "pointer"}
                tabIndex={draggable ? 0 : undefined}
                role={draggable ? "slider" : undefined}
                aria-label={draggable ? `${Math.round(point.temp)}°C ${Math.round(point.percent)}%` : undefined}
                onMouseEnter={onHoverPoint ? () => onHoverPoint(point.origin) : undefined}
                onMouseLeave={onHoverPoint ? () => onHoverPoint(null) : undefined}
                onFocus={onHoverPoint ? () => onHoverPoint(point.origin) : undefined}
                onBlur={onHoverPoint ? () => onHoverPoint(null) : undefined}
                onPointerDown={(event) => {
                  if (!draggable) return;
                  // 按下就接管指针，避免浏览器顺手开始拖选文字。
                  event.preventDefault();
                  beginDrag(point.origin, Math.round(point.temp), Math.round(point.percent), event.pointerId);
                }}
                onKeyDown={(event) => {
                  if (!nudge(point.origin, point.temp, point.percent, event.key)) return;
                  event.preventDefault();
                }}
              />
            ) : null}
          </g>
        );
      })}

      {/*
        拖动中的实时读数：一块跟手的小胶囊，松手就消失——数值这时候已经写进折点表了，
        图不该再多留一份「刚才拖到哪」的残影。位置夹在绘图区内，拖到角上也不越界。
      */}
      {drag
        ? (() => {
            const dx = x(drag.temp);
            const dy = y(drag.percent);
            const label = `${drag.temp}°C · ${drag.percent}%`;
            const bw = Math.max(compact ? 44 : 56, 8 + label.length * capsuleFont * 0.58);
            const bh = capsuleH;
            const bx = Math.min(padL + plotW - 1 - bw, Math.max(padL + 1, dx - bw / 2));
            const by = Math.min(padT + plotH - 1 - bh, Math.max(padT + 1, dy - bh - 11));
            return (
              <g data-fan-drag-label="1" pointerEvents="none">
                <rect
                  x={bx}
                  y={by}
                  width={bw}
                  height={bh}
                  rx="4"
                  className="fill-surface stroke-accent"
                  strokeWidth="1.2"
                />
                <text
                  x={bx + bw / 2}
                  y={by + bh / 2 + capsuleFont * 0.34}
                  textAnchor="middle"
                  fontSize={capsuleFont}
                  fill="currentColor"
                  className="text-primary"
                >
                  {label}
                </text>
              </g>
            );
          })()
        : null}

      {/*
        当前工作点：温度在横轴、占空比在纵轴，光点就是「这条曲线此刻落在哪」。
        位置由服务 2s 一次的 tick 推过来，走 CSS transition 滑过去，别让它一格一格跳。
        读数胶囊绕到点所在象限的对角，尽量不压住折线本身。
      */}
      {live
        ? (() => {
            const lt = Math.min(t1, Math.max(t0, live.temp));
            const lp = clampPct(live.percent);
            const px = x(lt);
            const py = y(lp);
            const label = `${Math.round(lt)}°C · ${Math.round(lp)}%`;
            const boxW = Math.max(compact ? 46 : 58, 8 + label.length * capsuleFont * 0.58);
            const boxH = capsuleH;
            // 折点标签先占位，读数胶囊再从「上 / 下 / 左 / 右」四向里挑一个既不压标签、也不出绘图区的落点。
            // 标签本身的位置跟着 pointLabels 走（可能已经翻到点下方），这里必须用同一份坐标。
            const labelBoxes = pointLabels
              .filter((box) => !box.hidden)
              .map((box) => ({
                x0: box.left,
                x1: box.left + box.tw,
                y0: box.baseline - pointFont * 0.9,
                y1: box.baseline + 1.5,
              }));
            const insidePlot = (bx: number, by: number) =>
              bx >= padL + 1 &&
              bx + boxW <= padL + plotW - 1 &&
              by >= padT + 1 &&
              by + boxH <= padT + plotH - 1;
            const clearOfLabels = (bx: number, by: number) =>
              !labelBoxes.some(
                (r) => bx < r.x1 + 2 && bx + boxW > r.x0 - 2 && by < r.y1 + 2 && by + boxH > r.y0 - 2,
              );
            // 折线本身也算障碍：胶囊压在线上，一样看不清这一段曲线。
            // 把每段按 4px 采样成点，判断是否落进胶囊矩形——点少，代价可以忽略。
            const lineSamples: Array<{ x: number; y: number }> = [];
            for (let i = 0; i < ordered.length - 1; i += 1) {
              const ax = x(ordered[i].temp);
              const ay = y(ordered[i].percent);
              const bx = x(ordered[i + 1].temp);
              const by = y(ordered[i + 1].percent);
              const n = Math.max(2, Math.ceil(Math.hypot(bx - ax, by - ay) / 4));
              for (let k = 0; k <= n; k += 1) {
                lineSamples.push({ x: ax + ((bx - ax) * k) / n, y: ay + ((by - ay) * k) / n });
              }
            }
            const hitsLine = (bx: number, by: number) =>
              lineSamples.some(
                (p) => p.x > bx && p.x < bx + boxW && p.y > by && p.y < by + boxH,
              );
            // 四向 × 两档距离：贴点一档放不下就退到更远一档。
            // 5.4.0 之前只有贴点四向，曲线在左下角密起来时四个位置全压标签，
            // 代码退回 spots[0]，于是 `40 °C · 17%` 正好盖掉 20% 与 15% 两个折点标签。
            const spots: Array<[number, number]> = [];
            [6, 6 + boxH + 4].forEach((gap) => {
              spots.push([px - boxW / 2, py - gap - boxH]);
              spots.push([px - boxW / 2, py + gap]);
              spots.push([px - gap - boxW, py - boxH / 2]);
              spots.push([px + gap, py - boxH / 2]);
            });
            const inside = spots.filter(([bx, by]) => insidePlot(bx, by));
            const spot =
              inside.find(([bx, by]) => clearOfLabels(bx, by) && !hitsLine(bx, by)) ??
              inside.find(([bx, by]) => clearOfLabels(bx, by)) ??
              inside[0] ??
              spots[0];
            const boxX = Math.min(padL + plotW - 1 - boxW, Math.max(padL + 1, spot[0]));
            const boxY = Math.min(padT + plotH - 1 - boxH, Math.max(padT + 1, spot[1]));
            return (
              <g data-fan-curve-live="1">
                <line
                  x1={px}
                  x2={px}
                  y1={py}
                  y2={padT + plotH}
                  stroke="currentColor"
                  strokeWidth="0.8"
                  strokeDasharray="2 3"
                  className="text-accent"
                  opacity="0.45"
                />
                <g
                  className="fan-live-move"
                  style={{ transform: `translate(${px.toFixed(1)}px, ${py.toFixed(1)}px)` }}
                >
                  <circle r="7" className="fill-accent fan-live-ping" opacity="0.3" />
                  <circle r="4" className="fill-accent stroke-surface" strokeWidth="1.4" />
                </g>
                <g data-fan-curve-live-label="1">
                  {/* 底板要真能盖住网格：跟图底同色等于没画，白底 + 一道淡边才看得出这是一块读数。 */}
                  <rect
                    x={boxX}
                    y={boxY}
                    width={boxW}
                    height={boxH}
                    rx="4"
                    className="fill-surface stroke-accent-line"
                    strokeWidth="1"
                  />
                  <text
                    x={boxX + boxW / 2}
                    y={boxY + boxH / 2 + capsuleFont * 0.34}
                    textAnchor="middle"
                    fontSize={capsuleFont}
                    fill="currentColor"
                    className="text-primary"
                  >
                    {label}
                  </text>
                </g>
              </g>
            );
          })()
        : null}
    </svg>
  );
}
