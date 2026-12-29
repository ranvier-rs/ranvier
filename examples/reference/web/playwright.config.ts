// Everything runs as it does in reality, each in a process of its own: the bank, the shop
// and Studio. It needs a database: `RANVIER_TEST_PG=postgres://…`.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { defineConfig } from "@playwright/test";

const cwd = "../../..";
const cargo = (what: string) => `cargo run --quiet --locked -p ${what}`;
const env = {
  DATABASE_URL: process.env["RANVIER_TEST_PG"] ?? "",
  DATABASE_SCHEMA: `reference_pages_${Date.now()}`,
  SECRETS: "examples/reference/web/made",
};

const settings = JSON.parse(readFileSync("../studio.json", "utf8"));
settings.listen = "127.0.0.1:8290";
settings.services[0].url = "http://127.0.0.1:9290";
settings.services[0].token_file = "studio.token";
mkdirSync("made", { recursive: true });
writeFileSync("made/studio.json", JSON.stringify(settings));

export default defineConfig({
  testDir: "tests",
  workers: 1,
  timeout: 90_000,
  expect: { timeout: 30_000 },
  forbidOnly: Boolean(process.env["CI"]),
  reporter: "line",
  use: { baseURL: "http://127.0.0.1:3100", trace: "retain-on-failure" },
  webServer: [
    {
      command: `${cargo("example-reference -- secrets")} && ${cargo("example-reference -- test-bank")}`,
      cwd,
      env: { ...env, LISTEN: "127.0.0.1:3101" },
      // Who does not say who they are gets a 401, which is an answer.
      url: "http://127.0.0.1:3101/payments",
      timeout: 600_000,
    },
    {
      command: cargo("example-reference"),
      cwd,
      env: {
        ...env,
        LISTEN: "127.0.0.1:3100",
        LISTEN_OPERATORS: "127.0.0.1:9290",
        BANK_URL: "http://127.0.0.1:3101",
        BANK_ATTEMPTS: "3",
      },
      url: "http://127.0.0.1:3100/readyz",
      timeout: 600_000,
    },
    {
      command: cargo("ranvier-studio -- --config examples/reference/web/made/studio.json"),
      cwd,
      url: "http://127.0.0.1:8290/healthz",
      timeout: 600_000,
    },
  ],
});
