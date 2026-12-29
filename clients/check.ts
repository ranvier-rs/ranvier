// Makes clients of the document of `ranvier-openapi/examples/people.rs`, and asks that
// server with them: `npm run check`. The gate runs it.

import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const people = ["run", "--quiet", "--locked", "--all-features", "-p", "ranvier-openapi", "--example", "people"];

function run(program: string, ...parameters: string[]) {
  execFileSync(program, parameters, { cwd: here, stdio: "inherit" });
}

rmSync(`${here}made`, { recursive: true, force: true });
mkdirSync(`${here}made`);
run("cargo", ...people, "--", "made/openapi.json");
// Without the last one it takes a field with a default for one that has to be sent.
run("node_modules/.bin/openapi-typescript", "made/openapi.json", "--output", "made/types.ts", "--default-non-nullable=false");
run("node_modules/.bin/orval");
run("node_modules/.bin/tsc");

const server = spawn("cargo", people, { cwd: here, stdio: ["ignore", "pipe", "inherit"], detached: true });
try {
  const [address] = await new Promise<string[]>((resolve, reject) => {
    createInterface(server.stdout).once("line", (line) => resolve([line]));
    server.once("exit", (code) => reject(new Error(`the server has ended: ${code}`)));
  });
  run(process.execPath, "use.ts", address);
} finally {
  // `cargo run` has the server as a process of its own.
  if (server.pid) process.kill(-server.pid);
}
