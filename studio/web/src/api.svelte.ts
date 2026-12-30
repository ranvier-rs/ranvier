// What the server is asked.

import type { components as Inspector } from "./made/inspector.ts";
import type { components as Studio } from "./made/studio.ts";

export type Schemas = Inspector["schemas"];
export type Operator = Studio["schemas"]["Operator"];
export type Service = Studio["schemas"]["Service"];
export type Ways = Studio["schemas"]["Ways"];
export type Elsewhere = Studio["schemas"]["Elsewhere"];
export type Page<T> = { items: T[]; next?: string | null };

/** Why there is no answer, or a no. */
export class Problem extends Error {
  readonly status: number;
  readonly revision: number | undefined;

  constructor(status: number, why: string, revision?: number) {
    super(why);
    this.status = status;
    this.revision = revision;
  }

  static of(error: unknown): Problem {
    return error instanceof Problem ? error : new Problem(0, String(error));
  }
}

/** Whoever is logged in. */
export const session = $state<{ operator: Operator | undefined }>({ operator: undefined });

type Asked = {
  method?: string;
  query?: Record<string, string | number | boolean | undefined>;
  body?: unknown;
  /** Nobody has asked: this does not keep the session alive. */
  byItself?: boolean;
  signal?: AbortSignal;
};

async function answer(path: string, asked: Asked): Promise<Response> {
  const { method = "GET", query = {}, body, byItself = false, signal } = asked;
  const said = Object.entries(query).flatMap(([name, value]) =>
    value === undefined || value === "" || value === false ? [] : [[name, String(value)]],
  );
  const search = said.length > 0 ? `?${new URLSearchParams(said)}` : "";
  const headers = new Headers();
  if (body !== undefined) headers.set("content-type", "application/json");
  if (byItself) headers.set("studio-by-itself", "1");
  const init: RequestInit = { method, headers };
  if (body !== undefined) init.body = JSON.stringify(body);
  if (signal) init.signal = signal;
  try {
    return await fetch(`/api/${path}${search}`, init);
  } catch (error) {
    if (signal?.aborted) throw error;
    const more = method === "GET" ? "" : ". It may have been done all the same: look first";
    throw new Problem(0, `Studio does not answer${more}`);
  }
}

async function problem(response: Response): Promise<Problem> {
  const said = (await response.json().catch(() => ({}))) as {
    title?: string;
    detail?: string;
    revision?: number;
    errors?: { pointer?: string; parameter?: string; detail?: string }[];
  };
  const wrong = (said.errors ?? []).map(
    (it) => `${it.pointer ?? it.parameter ?? ""} ${it.detail ?? ""}`.trim(),
  );
  const what = said.detail ?? said.title ?? `the answer is ${response.status}`;
  return new Problem(response.status, [what, ...wrong].join("\n"), said.revision);
}

/** Asks Studio itself, or a service through it. */
export async function ask<T>(path: string, asked: Asked = {}): Promise<T> {
  const response = await answer(path, asked);
  if (response.status === 401 && path !== "session") session.operator = undefined;
  if (!response.ok) throw await problem(response);
  return (response.status === 204 ? undefined : await response.json()) as T;
}

/** A path below the operations API of a service. */
export function of(service: string, ...parts: string[]): string {
  // These would be the way up, also if they are encoded.
  if (parts.some((part) => part === "." || part === "..")) {
    throw new Problem(0, "this name cannot be asked for over HTTP");
  }
  return ["services", service, "v1", ...parts].map(encodeURIComponent).join("/");
}

export type Load<T> = (asked: { byItself: boolean; signal: AbortSignal }) => Promise<T>;

/** Something that is asked for again and again, as long as somebody can see it. */
export class Live<T> {
  value = $state.raw<T>();
  problem = $state.raw<Problem>();
  #again: (() => Promise<void>) | undefined;

  /** For an `$effect`: what `load` reads before it waits decides when to begin anew. */
  follow(load: Load<T>, seconds: number): () => void {
    const stop = new AbortController();
    const { signal } = stop;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let number = 0;
    this.value = undefined;
    this.problem = undefined;
    const run = async (byItself: boolean) => {
      clearTimeout(timer);
      const mine = ++number;
      const is_last = () => !signal.aborted && mine === number;
      try {
        const value = await load({ byItself, signal });
        if (is_last()) [this.value, this.problem] = [value, undefined];
      } catch (error) {
        // What was there before is still worth something.
        if (is_last()) this.problem = Problem.of(error);
      }
      if (is_last() && !document.hidden) timer = setTimeout(run, seconds * 1000, true);
    };
    const look = () => {
      if (document.hidden) clearTimeout(timer);
      else void run(true);
    };
    document.addEventListener("visibilitychange", look, { signal });
    this.#again = () => run(false);
    void run(false);
    return () => {
      clearTimeout(timer);
      stop.abort();
    };
  }

  /** Now, because somebody has done something. */
  async again(): Promise<void> {
    await this.#again?.();
  }
}
