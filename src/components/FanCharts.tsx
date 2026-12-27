import { useEffect, useRef, useState } from "react";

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
      <div className="mt-1 flex items-center justify-between text-caption text-tertiary">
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
}) {
  // 曲线按容器实测宽度重画：把 viewBox 宽钉死在 320 再靠 w-full 拉升，刻度数字与折点标签
  // 会跟着等比放大（726px 宽的磁贴上，图内字号比正文大两倍多），而且卡片越宽图越高。
  // 量到多少画多宽、高度恒定，图内文字永远是设计字号，磁贴高度也不再随宽度变。
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [boxW, setBoxW] = useState(0);
  useEffect(() => {
    const el = svgRef.current;
    if (!el) return;
    const apply = () => {
      const w = Math.round(el.getBoundingClientRect().width);
      if (w > 0) setBoxW((prev) => (Math.abs(prev - w) >= 1 ? w : prev));
    };
    apply();
    const ro = new ResizeObserver(apply);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 排序只为连线与轴域，origin 记着它原来在表里的第几行，联动才不会串行。
  const ordered = points
    .map(([temp, percent], origin) => ({ temp, percent, origin }))
    .sort((a, b) => a.temp - b.temp);
  const W = Math.max(240, boxW || 320);
  const H = compact ? 142 : 196;
  const padL = 30;
  const padR = 12;
  const padT = 16;
  const padB = 20;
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

  return (
    <svg
      ref={svgRef}
      viewBox={`0 0 ${W} ${H}`}
      height={H}
      className={`w-full ${flush ? "" : "mt-2"}`}
      role="img"
      data-fan-curve-preview="1"
      data-fan-curve-span={`${t0}-${t1}`}
      data-fan-curve-points={pointFingerprint}
      aria-label="curve preview"
    >
      <rect x={padL} y={padT} width={plotW} height={plotH} rx="4" className="fill-inset" />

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
            x={padL - 3}
            y={y(v) + 3}
            textAnchor="end"
            fontSize="8"
            fill="currentColor"
            className="text-tertiary"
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
            y={padT + plotH + 11}
            textAnchor="middle"
            fontSize="8"
            fill="currentColor"
            className="text-tertiary"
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
        strokeWidth="1.6"
        strokeLinejoin="round"
        className="text-accent"
      />
      {ordered.map((point) => {
        // 贴到右沿的点，标签改成右对齐并内缩，否则「100%」会顶出绘图区（AG4）。
        const cx = x(point.temp);
        const nearRight = cx > padL + plotW - 18;
        const active = activeIndex != null && point.origin === activeIndex;
        return (
          <g key={point.origin}>
            <circle cx={cx} cy={y(point.percent)} r="2.4" className="fill-accent" />
            <text
              x={nearRight ? padL + plotW - 2 : cx}
              y={y(point.percent) - 6}
              textAnchor={nearRight ? "end" : "middle"}
              fontSize="8"
              fill="currentColor"
              className="text-secondary"
            >
              {Math.round(clampPct(point.percent))}%
            </text>
            {/*
              执行态：表里那一行被指着时，图上的点要看得见地「站起来」——
              半径放大 + 一圈白底描边，别把折线挪位置。
            */}
            {active ? (
              <circle
                cx={cx}
                cy={y(point.percent)}
                r="4.6"
                className="fill-accent stroke-surface"
                strokeWidth="1.6"
                data-fan-point-active={point.origin}
              />
            ) : null}
            {/*
              命中区比点大得多：R=2.4 的点用鼠标根本点不住。透明圆只负责指针，
              触发的是「图上点 ↔ 表里行」的高亮，不做拖拽（拖点仍挂在 AH4）。
            */}
            {onHoverPoint ? (
              <circle
                cx={cx}
                cy={y(point.percent)}
                r="9"
                fill="transparent"
                style={{ cursor: "pointer" }}
                data-fan-curve-point={point.origin}
                onMouseEnter={() => onHoverPoint(point.origin)}
                onMouseLeave={() => onHoverPoint(null)}
              />
            ) : null}
          </g>
        );
      })}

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
            const boxW = Math.max(46, 6 + label.length * 4.5);
            const boxH = 13;
            // 折点标签先占位，读数胶囊再从「上 / 下 / 左 / 右」四向里挑一个既不压标签、也不出绘图区的落点。
            // 以前固定在一点的某一侧，点密的时候正好盖住旁边的百分比。
            const labelBoxes = ordered.map((point) => {
              const cx = x(point.temp);
              const nearRight = cx > padL + plotW - 18;
              const w = 4.5 * `${Math.round(clampPct(point.percent))}%`.length;
              const left = nearRight ? padL + plotW - 2 - w : cx - w / 2;
              return { x0: left, x1: left + w, y0: y(point.percent) - 13, y1: y(point.percent) - 2 };
            });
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
                    rx="3"
                    className="fill-surface stroke-accent-line"
                    strokeWidth="0.8"
                  />
                  <text
                    x={boxX + boxW / 2}
                    y={boxY + boxH / 2 + 2.6}
                    textAnchor="middle"
                    fontSize="7.5"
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
