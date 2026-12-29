import { defineConfig } from "orval";

const input = "./made/openapi.json";

export default defineConfig({
  client: { input, output: { client: "fetch", target: "./made/client.ts", baseUrl: { runtime: "globalThis.server" } } },
  checks: { input, output: { client: "zod", target: "./made/checks.ts" } },
});
