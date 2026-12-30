// Where in Studio somebody is: `#/shop/executions/r-1`. It stays in the browser.

export type Place = { parts: string[]; query: URLSearchParams };

export function read(): Place {
  const [path = "", search = ""] = location.hash.replace(/^#\/?/, "").split("?", 2);
  const decoded = (part: string) => {
    try {
      return decodeURIComponent(part);
    } catch {
      return part;
    }
  };
  return {
    parts: path.split("/").filter(Boolean).map(decoded),
    query: new URLSearchParams(search),
  };
}

export const place = $state<{ now: Place }>({ now: read() });
addEventListener("hashchange", () => (place.now = read()));

/** The address of a page. */
export function to(parts: string[], query: Record<string, string | undefined> = {}): string {
  const said = Object.entries(query).filter((it): it is [string, string] => Boolean(it[1]));
  const search = said.length > 0 ? `?${new URLSearchParams(said)}` : "";
  return `#/${parts.map(encodeURIComponent).join("/")}${search}`;
}

export function go(parts: string[], query: Record<string, string | undefined> = {}): void {
  location.hash = to(parts, query);
}
