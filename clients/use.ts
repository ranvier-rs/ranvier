// What a frontend does with the clients. `tsc` finds what does not fit the document,
// and the server what the document has wrong.

import assert from "node:assert/strict";
import * as checks from "./made/checks.ts";
import { addPerson, getPeopleByIdEvents, getUnits, listPeople, putPicture, changeNote, removePerson, showNote, showPerson } from "./made/client.ts";
import type { components, operations } from "./made/types.ts";

declare global {
  var server: string;
}
globalThis.server = process.argv[2] ?? "";

const page = await listPeople({ id: [1, 3], role: "member", limit: 5 });
assert.equal(page.status, 200);
if (page.status !== 200) throw new Error();
assert.deepEqual(page.data.items.map((person) => person.id), [1, 3]);
checks.ListPeopleResponse.parse(page.data);
const first = page.data.items[0]!;
const role: string | undefined = first.roles[0];
assert.equal(role, "member");

const address = { city: "Seoul" };
const added = await addPerson({ id: 9, displayName: "Ann", address });
if (added.status !== 201) throw new Error();
assert.equal(added.data.displayName, "Ann");
assert.deepEqual(added.data.roles, []);
assert.equal(added.headers.get("location"), "/people/9");

const refused = await addPerson({ id: 9, displayName: "A", mail: "no", address });
if (refused.status !== 422) throw new Error();
assert.deepEqual(refused.data.errors.map((error) => error.pointer), ["/displayName", "/mail"]);
assert(!checks.AddPersonBody.safeParse({ id: 9, displayName: "A", address }).success);

const nobody = await showPerson(7);
if (nobody.status !== 404) throw new Error();
assert.equal(nobody.data.detail, "there is nobody with this number");

// A form, which the client writes: an object in it is JSON.
const file = new File(["a face"], "바다 \"1\".png", { type: "image/png" });
const seen = await putPicture(1, { file, face: { left: 2, top: 3 }, names: ["Ann", "Bob"] });
if (seen.status !== 200) throw new Error();
assert.deepEqual(seen.data, { file: "바다 %221%22.png", bytes: 6, face: 5, names: ["Ann", "Bob"], more: false });

const events = await getPeopleByIdEvents(1);
if (events.status !== 200) throw new Error();
checks.GetPeopleByIdEventsResponse.parse(events.data);
const said = events.data.map((event) => (event.kind === "created" ? event.by : event.to));
assert.deepEqual(said, ["setup", "admin"]);

const units = await getUnits();
if (units.status !== 200) throw new Error();
assert.equal(units.data.below[0]?.name, "Sales");
assert.equal((await removePerson(1)).status, 204);

// Two change a note, and the second has not seen what the first one wrote.
const note = await showNote();
if (note.status !== 200) throw new Error();
const etag = note.headers.get("etag")!;
assert.equal((await showNote({ "if-none-match": etag })).status, 304);
const written = await changeNote({ text: "milk" }, { "if-match": etag });
assert.equal(written.status, 204);
assert.equal((await changeNote({ text: "tea" }, { "if-match": etag })).status, 412);
const later = await changeNote({ text: "milk, tea" }, { "if-match": written.headers.get("etag")! });
assert.equal(later.status, 204);

// A WebSocket is not for `fetch`, so its function is refused and a frontend opens it itself.
const socket = new WebSocket(`${globalThis.server.replace("http:", "ws:")}/talk`);
socket.onopen = () => socket.send("바다");
const heard = await new Promise((resolve) => (socket.onmessage = (event) => resolve(event.data)));
assert.equal(heard, "바다");
socket.close();

// @ts-expect-error a file is missing
void (() => putPicture(1, { names: [] }));
// @ts-expect-error nobody says what they have seen
void (() => changeNote({ text: "tea" }));
// @ts-expect-error a role that there is not
void (() => listPeople({ role: "owner" }));
// @ts-expect-error a number
void (() => showPerson("7"));
// @ts-expect-error an address is missing
void (() => addPerson({ id: 9, displayName: "Ann" }));

type Person = components["schemas"]["Person"];
type PersonInput = components["schemas"]["PersonInput"];
const input: PersonInput = { id: 1, displayName: "Ann", address };
// @ts-expect-error an answer always has the roles
const person: Person = input;
void person;
type Found = operations["listPeople"]["responses"][200]["content"]["application/json"];
const found: Found = page.data;
assert.equal(found.next, null);
console.log("the clients fit");
