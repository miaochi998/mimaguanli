import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    // 开发期把 /api 代理到本地服务端，保持与生产一致的「同源」语义
    proxy: { "/api": "http://127.0.0.1:18080" },
  },
  build: {
    target: "es2022",
    // WASM 由 wasm-pack 生成，避免 Vite 再处理
    assetsInlineLimit: 0,
  },
  // 允许加载 .wasm
  assetsInclude: ["**/*.wasm"],
});
