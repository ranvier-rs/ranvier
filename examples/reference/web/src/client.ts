// The API of the shop, as its document says.

import createClient from "openapi-fetch";
import type { components, paths } from "./made/api.ts";

export type Schemas = components["schemas"];

export const api = createClient<paths>({ baseUrl: location.origin });

/** What went wrong, for whoever looks at the page. */
export function why(error: unknown): string {
  const said = error as { title?: string; detail?: string; errors?: { detail?: string }[] } | undefined;
  const wrong = (said?.errors ?? []).map((it) => it.detail ?? "");
  return [said?.detail ?? said?.title ?? "The shop does not answer", ...wrong].join(": ");
}

/** Calls it now and every second, until the page is gone. One that fails is tried again. */
export function again(ask: () => Promise<void>): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let isOver = false;
  const run = async () => {
    await ask().catch(() => {});
    if (!isOver) timer = setTimeout(run, 1000);
  };
  void run();
  return () => {
    isOver = true;
    clearTimeout(timer);
  };
}
