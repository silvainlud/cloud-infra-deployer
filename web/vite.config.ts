import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// Service local ciblé par le proxy : VITE_API_TARGET=http://localhost:8765 (par défaut le port 8080 de `make rust-run`).
const api = process.env.VITE_API_TARGET ?? "http://localhost:8080";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: { proxy: { "/api": api, "/auth": api } },
  build: { outDir: "dist", sourcemap: false },
});
