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
 * 曲线预览：带温度轴（30–100 °C）与占比轴（0–100 %），按容器宽度等比铺满。
 *
 * 以前只画一根没有任何刻度的折线：看不出「多少度转多少」，也看不出这张图本该占满整张卡片——
 * viewBox 比例和固定高度打架，实际只画在中间一小块。现在比例固定、宽度铺满、点值直接标在点上。
 */
export function CurvePreview({
  points,
  compact,
  flush,
  live,
}: {
  points: [number, number][];
  compact?: boolean;
  /** 弹窗里由外框管间距，图自己不要再顶一层 margin。 */
  flush?: boolean;
  /** 服务这一轮 tick 算出来的工作点（温度 + 占空比）。停用的方案不给，图上就没有光点。 */
  live?: { temp: number; percent: number } | null;
}) {
  const sorted = [...points].sort((a, b) => a[0] - b[0]);
  const W = 320;
  const H = compact ? 142 : 196;
  const padL = 30;
  const padR = 10;
  const padT = 16;
  const padB = 20;
  const plotW = W - padL - padR;
  const plotH = H - padT - padB;
  const clampTemp = (v: number) => Math.min(100, Math.max(30, v));
  const clampPct = (v: number) => Math.min(100, Math.max(0, v));
  const x = (temp: number) => padL + ((clampTemp(temp) - 30) / 70) * plotW;
  const y = (percent: number) => padT + (1 - clampPct(percent) / 100) * plotH;
  const line = sorted
    .map(([temp, percent]) => `${x(temp).toFixed(1)},${y(percent).toFixed(1)}`)
    .join(" ");
  const xTicks = [30, 50, 70, 90, 100];
  const yTicks = [0, 50, 100];

  return (
    <svg
      viewBox={`0 0 ${W} ${H}`}
      className={`w-full ${flush ? "" : "mt-2"}`}
      role="img"
      data-fan-curve-preview="1"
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
            {v === 100 ? `${v}°C` : `${v}°`}
          </text>
        </g>
      ))}

      <polyline
        points={line}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
        className="text-accent"
      />
      {sorted.map(([temp, percent], index) => (
        <g key={index}>
          <circle cx={x(temp)} cy={y(percent)} r="2.4" className="fill-accent" />
          <text
            x={x(temp)}
            y={y(percent) - 6}
            textAnchor="middle"
            fontSize="8"
            fill="currentColor"
            className="text-secondary"
          >
            {Math.round(clampPct(percent))}%
          </text>
        </g>
      ))}

      {/*
        当前工作点：温度在横轴、占空比在纵轴，光点就是「这条曲线此刻落在哪」。
        位置由服务 2s 一次的 tick 推过来，走 CSS transition 滑过去，别让它一格一格跳。
        读数胶囊绕到点所在象限的对角，尽量不压住折线本身。
      */}
      {live
        ? (() => {
            const lt = clampTemp(live.temp);
            const lp = clampPct(live.percent);
            const px = x(lt);
            const py = y(lp);
            const boxW = 60;
            const boxH = 13;
            const onRight = px > padL + plotW * 0.55;
            const onLow = py > padT + plotH * 0.5;
            const boxX = onRight ? padL + 3 : padL + plotW - 3 - boxW;
            const boxY = onLow ? padT + 3 : padT + plotH - 3 - boxH;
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
                    {`${Math.round(lt)}°C · ${Math.round(lp)}%`}
                  </text>
                </g>
              </g>
            );
          })()
        : null}
    </svg>
  );
}
