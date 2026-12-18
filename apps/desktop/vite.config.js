import { defineConfig } from "vite";
import { sveltekit } from "@sveltejs/kit/vite";
import { searchForWorkspaceRoot } from "vite";
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [sveltekit()],

  // Tests mount components, which needs Svelte's browser build; Vitest would take the server one.
  resolve: process.env.VITEST ? { conditions: ["browser"] } : undefined,

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    // CHANGELOG.md and CHANGELOG.es.md live at the root of the repository, two folders up; the app imports it as text. Naming a list
    // replaces Vite's own, so the workspace root it would find is kept in it.
    fs: { allow: [searchForWorkspaceRoot(process.cwd()), "../../CHANGELOG.md", "../../CHANGELOG.es.md"] },
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
