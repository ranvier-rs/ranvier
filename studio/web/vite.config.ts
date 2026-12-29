import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [svelte()],
  build: {
    // Everything is a file of its own: the browser is told to take nothing from inside of
    // the page.
    assetsInlineLimit: 0,
  },
  // `npm run dev` next to a Studio.
  server: { proxy: { "/api": "http://127.0.0.1:8080" } },
});
