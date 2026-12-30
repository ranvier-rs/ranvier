// Logging in where people log in to everything: the browser goes there, and comes back with a code
// in the address.

import { ask, type Elsewhere, type Operator, Problem, session } from "./api.svelte.ts";
import { place, read } from "./place.svelte.ts";

/** Where in Studio somebody was. */
const KEPT = "ranvier-studio-place";

export async function leave(): Promise<void> {
  const { url } = await ask<Elsewhere>("logins", { method: "POST" });
  sessionStorage.setItem(KEPT, location.hash);
  location.assign(url);
}

/** What the address says, and it says it no more. */
function said(): URLSearchParams | undefined {
  const said = new URLSearchParams(location.search);
  if (!said.has("state") && !said.has("error")) return undefined;
  const kept = sessionStorage.getItem(KEPT) ?? "";
  sessionStorage.removeItem(KEPT);
  history.replaceState(null, "", location.pathname + kept);
  place.now = read();
  return said;
}

/** If somebody has just come back, they are logged in after this. */
export async function come_back(): Promise<void> {
  const back = said();
  if (!back) return;
  const error = back.get("error");
  if (error !== null) {
    // Anybody can write an address. What it says is shown only if it can be one of the words
    // that a provider has for this.
    const why = /^[a-z_]{1,40}$/.test(error) ? `: ${error.replaceAll("_", " ")}` : "";
    throw new Problem(0, `You have not been logged in${why}`);
  }
  const body = { code: back.get("code") ?? "", state: back.get("state") };
  session.operator = await ask<Operator>("logins/answer", { method: "POST", body });
}
