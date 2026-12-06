import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";
import elm from "vite-plugin-elm";

// The Rust server, which `just dev` runs alongside Vite.
const serverPort = process.env.LUX_PORT || "8040";

export default defineConfig({
  plugins: [elm(), tailwindcss()],
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      "/api": `http://127.0.0.1:${serverPort}`,
    },
  },
});
