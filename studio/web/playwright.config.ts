import { defineConfig } from "@playwright/test";

const cargo = (what: string) => `cargo run --quiet --locked -p ranvier-studio ${what}`;

export default defineConfig({
  testDir: "tests",
  // They use the same two services, one after another.
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  reporter: "line",
  use: { baseURL: "http://127.0.0.1:8190", trace: "retain-on-failure" },
  webServer: [
    {
      command: cargo("--example service -- studio/web/made"),
      cwd: "../..",
      url: "http://127.0.0.1:9191/healthz",
      timeout: 600_000,
    },
    {
      command: cargo("-- --config studio/web/made/studio.json"),
      cwd: "../..",
      url: "http://127.0.0.1:8190/healthz",
      timeout: 600_000,
    },
  ],
});
