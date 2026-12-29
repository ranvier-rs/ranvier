// How things that others have written are shown.

const DECEIVES = /[\p{Cc}\u00ad\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/gu;

/** A text of somebody else. What cannot be seen, or turns the direction of the line around,
 * is written out. A reason can have several lines. */
export function shown(text: string, lines = false): string {
  return text.replace(DECEIVES, (letter) =>
    lines && letter === "\n" ? letter : `\\u{${letter.codePointAt(0)?.toString(16)}}`,
  );
}

const two = (number: number) => String(number).padStart(2, "0");

/** Where the browser is, to the second. */
export function local(time: string): string {
  const at = new Date(time);
  const day = `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
  return `${day} ${two(at.getHours())}:${two(at.getMinutes())}:${two(at.getSeconds())}`;
}

const UNITS = [
  ["d", 86_400],
  ["h", 3_600],
  ["min", 60],
  ["s", 1],
] as const;

/** How long ago, or in how long. */
export function away(time: string, now: number): string {
  const seconds = Math.round((new Date(time).getTime() - now) / 1000);
  const [unit, size] = UNITS.find(([, size]) => Math.abs(seconds) >= size) ?? ["s", 1];
  const count = Math.floor(Math.abs(seconds) / size);
  if (count === 0) return "now";
  return seconds > 0 ? `in ${count} ${unit}` : `${count} ${unit} ago`;
}

/** `did_not_happen` in words. */
export const words = (name: string) => shown(name).replaceAll("_", " ");

/** For a shell. Whoever has started an execution may have chosen its id. */
export function quoted(text: string): string {
  return /^[A-Za-z0-9\-_./:,@%+]+$/.test(text) ? text : `'${text.replaceAll("'", "'\\''")}'`;
}

/** What somebody does with a credential of their own instead of here. */
export function command(what: string, url: string, id: string, revision: number): string {
  const options = `--url ${quoted(url)} --revision ${revision}`;
  // One that begins with `-` would be an option.
  return id.startsWith("-")
    ? `ranvier ops ${what} ${options} -- ${quoted(id)}`
    : `ranvier ops ${what} ${quoted(id)} ${options}`;
}
