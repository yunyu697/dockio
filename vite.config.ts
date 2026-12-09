import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath, URL } from "node:url";

// Tauri expects a fixed dev port and a stable build target.
export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: false,
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    target: "es2021",
    minify: "esbuild",
    sourcemap: false,
    rollupOptions: {
      output: {
        // Split third-party dependencies into stable vendor chunks so the app
        // code stays small and unchanged deps are cached separately. React and
        // the remaining runtime deps share one vendor chunk to avoid circular
        // chunk references; the larger self-contained libs get their own.
        manualChunks(id: string) {
          if (!id.includes("node_modules")) return undefined;

          if (/[\\/]node_modules[\\/](recharts|d3-|victory-)[\\/]/.test(id)) {
            return "charts";
          }
          if (/[\\/]node_modules[\\/]lucide-react[\\/]/.test(id)) {
            return "icons";
          }
          if (/[\\/]node_modules[\\/](i18next|react-i18next|@formatjs)[\\/]/.test(id)) {
            return "i18n";
          }
          if (/[\\/]node_modules[\\/]@tauri-apps[\\/]/.test(id)) {
            return "tauri";
          }
          return "vendor";
        },
      },
    },
  },
});
