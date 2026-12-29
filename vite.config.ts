import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 5183, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/tools/**", "**/out/**"] } },
  build: { rollupOptions: { input: ["index.html", "overlay.html", "steam.html"] }, outDir: "src-tauri/target/ui", emptyOutDir: true, target: "chrome123" } /* the first with light-dark(): rewritten for older ones, what is always dark gets the light text */,
});
