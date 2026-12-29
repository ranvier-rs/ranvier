// A customer, the warehouse and two operators: `npm run build && npm test`.

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { type Browser, expect, type Page, test } from "@playwright/test";

const secret = (name: string) => readFileSync(`made/${name}`, "utf8");

/** Somebody at a browser of their own. Nothing on the pages may go wrong. */
async function person(browser: Browser, page: string): Promise<Page> {
  const it = await (await browser.newContext()).newPage();
  it.on("pageerror", (error) => {
    throw error;
  });
  await it.goto(page);
  return it;
}

async function order(customer: Page, item: string, count: number, card: string) {
  await customer.getByRole("radio", { name: item }).check();
  await customer.getByLabel("How many").fill(String(count));
  await customer.getByLabel("Card").fill(card);
  await customer.getByLabel("Address").fill("1 Harbour Street");
  await customer.getByRole("button", { name: "Order it" }).click();
  return customer.getByRole("listitem").filter({ hasText: `${count} × ${item}` });
}

/** What an operator types into a terminal. */
function terminal(name: string, command: string): string {
  const [program, ...said] = command.split(" ");
  expect(program).toBe("ranvier");
  const cargo = ["run", "--quiet", "--locked", "-p", "ranvier-cli", "--", ...said];
  const env = { ...process.env, RANVIER_INSPECTOR_TOKEN: secret(`${name}.token`) };
  return execFileSync("cargo", cargo, { cwd: "../../..", env, encoding: "utf8" });
}

test("an order is packed and sent, or it is undone", async ({ browser }) => {
  const customer = await person(browser, "/");
  const globe = await order(customer, "globe", 2, "1234");
  await expect(globe).toContainText("Paid. The warehouse packs it");
  await expect(customer.getByText("1 left")).toBeVisible();

  const warehouse = await person(browser, "/#warehouse");
  await warehouse.getByLabel("Key").fill("not this one");
  await warehouse.getByRole("button", { name: "Show" }).click();
  await expect(warehouse.getByRole("alert")).toContainText("this is not the key");
  await warehouse.getByLabel("Key").fill(secret("warehouse.token"));
  await warehouse.getByRole("button", { name: "Show" }).click();
  const parcel = warehouse.getByRole("listitem").filter({ hasText: "2 × globe" });
  await expect(parcel).toContainText("1 Harbour Street");
  await parcel.getByLabel("Tracking number").fill("t-1");
  await parcel.getByRole("button").click();
  await expect(parcel).toHaveCount(0);
  await expect(globe).toContainText("On its way: t-1");

  const declined = await order(customer, "map", 5, "declined");
  await expect(declined).toContainText("the card was declined");
  await expect(customer.getByText("1000 left")).toBeVisible();
  const changed = await order(customer, "map", 7, "1234");
  await expect(changed).toContainText("Paid");
  await changed.getByRole("button", { name: "Cancel it" }).click();
  await expect(changed).toContainText("Cancelled");
  await customer.reload();
  await expect(changed).toContainText("Cancelled");
});

test("nobody knows whether it was paid, and two people find out", async ({ browser }) => {
  const customer = await person(browser, "/");
  const atlas = await order(customer, "atlas", 1, "silent");
  await expect(atlas).toContainText("We are looking into it");
  const id = (await atlas.locator("small").innerText()).trim();

  // Kim sees it in Studio, asks the bank about the key, and says what has happened.
  const kim = await person(browser, "http://127.0.0.1:8290/");
  await kim.getByLabel("Name").fill("kim");
  await kim.getByLabel("Password").fill("look at the shop");
  await kim.getByRole("button", { name: "Log in" }).click();
  await kim.getByRole("link", { name: id }).click();
  await expect(kim.getByRole("button", { name: "It happened…" })).toBeVisible();
  const page = await kim.getByRole("main").innerText();
  const bank = await fetch("http://127.0.0.1:3101/payments", {
    headers: { authorization: `Bearer ${secret("bank.token")}` },
  });
  const booked = Object.entries((await bank.json()) as Record<string, { key: string }>);
  const payment = booked.find(([, it]) => page.includes(it.key))?.[0];
  expect(payment).toBeDefined();
  await kim.getByRole("button", { name: "It happened…" }).click();
  const question = kim.getByRole("dialog", { name: "It happened: charge" });
  await question.getByLabel("What the step answered").fill(JSON.stringify({ payment }));
  await question.getByLabel("Why").fill("the bank has it");
  await question.getByRole("button", { name: "Propose it" }).click();

  // Kim sends Lee what Studio says. Lee has a token of their own.
  const command = await kim.getByText(`ranvier ops approve ${id} `).innerText();
  expect(terminal("lee", command)).toContain("It is done");
  await expect(atlas).toContainText("Paid. The warehouse packs it");

  await kim.getByRole("link", { name: "Audit" }).click();
  const entry = kim.getByRole("row").filter({ hasText: id });
  await expect(entry.filter({ hasText: "kim via studio" }).first()).toBeVisible();
  await expect(entry.filter({ hasText: "lee" }).first()).toBeVisible();
  await kim.getByRole("link", { name: "Schedules" }).click();
  await expect(kim.getByRole("row").filter({ hasText: "tidy" })).toBeVisible();
  await kim.getByRole("link", { name: "Runners" }).click();
  await kim.getByRole("button", { name: "Check all executions" }).click();
  await expect(kim.getByText("0 cannot")).toBeVisible();
});
