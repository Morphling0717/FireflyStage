import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { resolve } from "path";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  resolve: {
    alias: {
      "react-i18next": resolve(__dirname, "src/folia-effect/shims/i18nShim.ts"),
      "@/mods/folium/registries/tunings": resolve(
        __dirname,
        "src/folia-effect/vendor/mods/folium/registries/tunings.tsx",
      ),
    },
  },
  server: {
    port: 1420,
    strictPort: true,
    proxy: {
      "/api": "http://127.0.0.1:29580",
      "/proxy": "http://127.0.0.1:29580",
      "/effects": "http://127.0.0.1:29580",
      "/ws": {
        target: "ws://127.0.0.1:29580",
        ws: true,
      },
    },
  },
  build: {
    rollupOptions: {
      input: {
        main: resolve(__dirname, "index.html"),
        overlay: resolve(__dirname, "overlay.html"),
        desktopLyrics: resolve(__dirname, "desktop-lyrics.html"),
        effect: resolve(__dirname, "effect.html"),
      },
      output: {
        manualChunks(id) {
          if (
            id.includes("node_modules/react/") ||
            id.includes("node_modules/react-dom/") ||
            id.includes("node_modules/scheduler/")
          ) {
            return "vendor-react";
          }
          if (id.includes("node_modules/pixi.js")) return "vendor-pixi";
          if (
            id.includes("node_modules/three") ||
            id.includes("node_modules/@react-three/") ||
            id.includes("react-reconciler")
          ) {
            return "vendor-three";
          }
          if (id.includes("node_modules/@paper-design/")) return "vendor-shaders";
          if (id.includes("node_modules/framer-motion") || id.includes("node_modules/motion-")) {
            return "vendor-motion";
          }
          return undefined;
        },
      },
    },
  },
});
