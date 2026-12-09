/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  // Gradient tile flavours are picked by data, so their class names never
  // appear literally in source; keep them out of the purge.
  safelist: [
    {
      pattern:
        /^tile-(blue|teal|green|orange|red|violet|amber|cyan)$/,
    },
  ],
  darkMode: ["class", '[data-theme="dark"]'],
  theme: {
    extend: {
      colors: {
        bg: "var(--color-bg)",
        sidebar: "var(--color-sidebar)",
        surface: "var(--color-surface)",
        "surface-hover": "var(--color-surface-hover)",
        "surface-raised": "var(--color-surface-raised)",
        inset: "var(--color-inset)",
        border: "var(--color-border)",
        "border-strong": "var(--color-border-strong)",
        primary: "var(--color-text-primary)",
        secondary: "var(--color-text-secondary)",
        tertiary: "var(--color-text-tertiary)",
        accent: "var(--color-accent)",
        "accent-soft": "var(--color-accent-soft)",
        "accent-line": "var(--color-accent-line)",
        "on-accent": "var(--color-on-accent)",
        success: "var(--color-success)",
        warning: "var(--color-warning)",
        danger: "var(--color-danger)",
        violet: "var(--color-violet)",
      },
      borderRadius: {
        sm: "var(--radius-sm)",
        md: "var(--radius-md)",
        lg: "var(--radius-lg)",
        xl: "var(--radius-xl)",
        pill: "var(--radius-pill)",
      },
      boxShadow: {
        card: "var(--shadow-card)",
        raised: "var(--shadow-raised)",
        pop: "var(--shadow-pop)",
        focus: "var(--shadow-focus)",
      },
      fontFamily: {
        sans: ['"Segoe UI"', '"Microsoft YaHei UI"', "Inter", "system-ui", "sans-serif"],
        mono: ['"Cascadia Code"', "Consolas", "monospace"],
      },
      // Typography scale — design-spec §6. Pairs size with line-height and
      // weight so a role carries its full hierarchy; do not re-bold ad hoc.
      fontSize: {
        "title-1": ["22px", { lineHeight: "28px", fontWeight: "700" }],
        "title-2": ["18px", { lineHeight: "24px", fontWeight: "600" }],
        headline: ["15px", { lineHeight: "20px", fontWeight: "600" }],
        body: ["14px", { lineHeight: "20px", fontWeight: "400" }],
        callout: ["13px", { lineHeight: "18px", fontWeight: "400" }],
        subhead: ["13px", { lineHeight: "18px", fontWeight: "600" }],
        footnote: ["12px", { lineHeight: "16px", fontWeight: "400" }],
        caption: ["11px", { lineHeight: "14px", fontWeight: "400" }],
      },
      spacing: {
        18: "4.5rem",
      },
    },
  },
  plugins: [],
};
