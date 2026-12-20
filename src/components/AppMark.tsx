/**
 * 应用标记：标题栏 / 侧栏品牌位用的内联 SVG。
 *
 * 几何与 assets/icons-src/candidate-a-toolbox.svg 同源，改图标时两处一起改。
 * 内联而不是引 PNG，是因为它要跟着界面的亮暗一起落进同一张截图。
 */
export function AppMark({ size = 20 }: { size?: number }) {
  return (
    <svg
      viewBox="0 0 100 100"
      width={size}
      height={size}
      className="shrink-0"
      aria-hidden="true"
      data-app-mark="toolbox"
    >
      <rect width="100" height="100" rx="23" fill="#1F2124" />
      <path
        d="M42 30v-4a8 8 0 0 1 16 0v4"
        fill="none"
        stroke="#E8B44A"
        strokeWidth="6.5"
        strokeLinecap="round"
      />
      <rect x="22" y="26" width="56" height="12" rx="3.5" fill="#E8B44A" />
      <rect x="22" y="40" width="56" height="38" rx="4.5" fill="#E8B44A" />
      <rect x="35" y="36" width="5.5" height="7" rx="1.5" fill="#1F2124" />
      <rect x="59.5" y="36" width="5.5" height="7" rx="1.5" fill="#1F2124" />
    </svg>
  );
}
