// Two people look after two services: `npm run build && npm test`. The rules are in
// `docs/spec/studio.md`.

import { type Browser, expect, type Page, test } from "@playwright/test";

const PASSWORD = "look at the shop";

/** Somebody at a browser of their own. */
async function person(browser: Browser, name: string): Promise<Page> {
  const page = await (await browser.newContext()).newPage();
  // Nothing on the pages may be against what the server has told the browser.
  page.on("console", (said) => {
    if (said.type() === "error" && /Content.Security.Policy/i.test(said.text())) {
      throw new Error(said.text());
    }
  });
  page.on("pageerror", (error) => {
    throw error;
  });
  await page.goto("/");
  await page.getByLabel("Name").fill(name);
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Log in", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Services" })).toBeVisible();
  return page;
}

const row = (page: Page, text: string) => page.getByRole("row").filter({ hasText: text });

async function propose(page: Page, reason: string) {
  const offer = page.getByRole("listitem").filter({ hasText: "It happened" });
  await expect(offer).toContainText("Then it goes on with pack/0/wrap. Another person has to approve it.");
  await offer.getByRole("button", { name: "It happened…" }).click();
  const question = page.getByRole("dialog", { name: "It happened: charge" });
  await question.getByLabel("What the step answered").fill('["map"');
  await question.getByLabel("Why").fill(reason);
  await question.getByRole("button", { name: "Propose it" }).click();
  await expect(question.getByRole("alert")).toContainText("no JSON");
  await question.getByLabel("What the step answered").fill('["map"]');
  await question.getByRole("button", { name: "Propose it" }).click();
  await expect(page.getByText("It is proposed.")).toBeVisible();
}

test("STU-001 a wrong password, and logging out", async ({ page }) => {
  await page.goto("/");
  await page.getByLabel("Name").fill("kim");
  await page.getByLabel("Password").fill("not this one");
  await page.getByRole("button", { name: "Log in", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveText("the name or the password is wrong");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Log in", exact: true }).click();
  await expect(row(page, "books")).toContainText("3");
  await expect(row(page, "gone")).toContainText("Cannot be used");
  await page.reload();
  await expect(page.getByRole("heading", { name: "Services" })).toBeVisible();
  await page.getByRole("button", { name: "Log out" }).click();
  await expect(page.getByLabel("Password")).toBeVisible();
  await page.reload();
  await expect(page.getByLabel("Password")).toBeVisible();
});

test("STU-011 with the account of the organisation", async ({ page }) => {
  const enter = async (who: string) => {
    await page.getByRole("button", { name: "Log in with Example Corp" }).click();
    await expect(page.getByRole("heading", { name: "Who are you?" })).toBeVisible();
    await page.getByRole("link", { name: who }).click();
  };
  await page.goto("/#/books/executions/order-3");
  await enter("pat@example.com");
  await expect(page.getByRole("alert")).toHaveText("Studio does not let you in; its log says why");
  await enter("sam@example.com");
  // Where they wanted to go, and the code is nowhere any more.
  await expect(page.getByRole("heading", { name: "order-3" })).toBeVisible();
  await expect(page.getByText("sam@example.com")).toBeVisible();
  expect(new URL(page.url()).search).toBe("");
  await page.reload();
  await expect(page.getByRole("heading", { name: "order-3" })).toBeVisible();

  // A link that somebody else has made does nothing to them.
  await page.goto("/?code=x&state=y");
  await expect(page.getByRole("heading", { name: "Services" })).toBeVisible();
  await page.getByRole("button", { name: "Log out" }).click();
  await page.goto("/?error=access_denied&state=y");
  await expect(page.getByRole("alert")).toHaveText("You have not been logged in: access denied");
  await page.goto("/?error=call+this+number:+5&state=y");
  await expect(page.getByRole("alert")).toHaveText("You have not been logged in");

  // The provider would send them to another address than this one.
  await page.goto("http://localhost:8190/");
  const link = page.getByRole("link", { name: "http://127.0.0.1:8190/" });
  await expect(link).toBeVisible();
});

test("STU-010 what one has proposed another one approves", async ({ browser }) => {
  const kim = await person(browser, "kim");
  await kim.getByRole("link", { name: "books" }).click();
  await expect(row(kim, "order-3")).toContainText("the card was declined");
  await kim.getByRole("link", { name: "order-1" }).click();
  const steps = kim.getByRole("region", { name: "Steps" });
  await expect(steps.locator('[aria-current="step"]')).toContainText("charge");
  await expect(steps).toContainText("this for every item");

  const lee = await person(browser, "lee");
  await lee.goto("/#/books/executions/order-1");
  await propose(kim, "the bank has it: t-9");
  await expect(kim.getByText("Another person has to approve it. You can take it back.")).toBeVisible();
  await expect(kim.getByRole("button", { name: "Approve…" })).toHaveCount(0);

  // Lee sees it without doing anything.
  await expect(lee.getByText("the bank has it: t-9").first()).toBeVisible({ timeout: 15_000 });
  await lee.getByRole("button", { name: "Approve…" }).click();
  const question = lee.getByRole("dialog", { name: "Approve what kim has proposed" });
  await expect(question).toContainText("It happened: charge");
  await question.getByRole("button", { name: "Approve it" }).click();
  await expect(lee.getByRole("heading", { name: "order-1" }).locator("..")).toContainText("completed");
  await expect(row(lee, "approved by lee via studio")).toContainText("kim via studio");

  await lee.getByRole("link", { name: "Audit" }).click();
  await expect(row(lee, "executions/order-1").filter({ hasText: "kim via studio" }).first()).toBeVisible();
  await lee.getByRole("button", { name: "Check the log" }).click();
  await expect(lee.getByRole("status")).toContainText("not sealed yet");
});

test("STU-010 where Studio cannot approve it says how to", async ({ browser }) => {
  const kim = await person(browser, "kim");
  await kim.goto("/#/shop/executions/order-1");
  await propose(kim, "the bank has it: t-9");
  // For whomever Kim asks.
  await expect(kim.getByText("ranvier ops approve order-1 ")).toBeVisible();
  const lee = await person(browser, "lee");
  await lee.goto("/#/shop/executions/order-1");
  const revision = await lee.locator("dd").last().innerText();
  await expect(
    lee.getByText(`ranvier ops approve order-1 --url http://127.0.0.1:9191/ --revision ${revision}`),
  ).toBeVisible();
  await expect(lee.getByRole("button", { name: "Approve…" })).toHaveCount(0);

  // Without a browser in between: whoever has looked at something else is told so.
  await lee.getByRole("button", { name: "Turn it down…" }).click();
  const late = lee.getByRole("dialog", { name: "Turn the proposal down" });
  await expect(late).toBeVisible();
  await kim.getByRole("button", { name: "Take it back…" }).click();
  await kim.getByRole("button", { name: "Turn it down" }).last().click();
  await expect(kim.getByRole("heading", { name: "Waiting for approval" })).toHaveCount(0);
  await late.getByRole("button", { name: "Turn it down" }).click();
  await expect(late.getByRole("alert")).toContainText("its revision is now");
});

test("STU-010 the other pages", async ({ browser }) => {
  const kim = await person(browser, "kim");
  await kim.goto("/#/books/executions/order-2");
  const steps = kim.getByRole("region", { name: "Steps" });
  await expect(steps).toContainText("2 completed");
  await expect(steps).toContainText("every item");
  await kim.goto("/#/books/executions?show=all&tenant=blue");
  await expect(row(kim, "order-5")).toBeVisible();
  await expect(row(kim, "order-3")).toHaveCount(0);

  await kim.getByRole("link", { name: "Schedules" }).click();
  await row(kim, "nightly").getByRole("button", { name: "Hold…" }).click();
  const hold = kim.getByRole("dialog", { name: "Hold nightly" });
  await hold.getByLabel("Why").fill("the shop is closed");
  await hold.getByRole("button", { name: "Hold it" }).click();
  await expect(row(kim, "nightly")).toContainText("the shop is closed");
  await row(kim, "nightly").getByRole("button", { name: "Release" }).click();
  await expect(row(kim, "nightly").getByRole("button", { name: "Hold…" })).toBeVisible();

  await kim.getByRole("link", { name: "Runners" }).click();
  await kim.getByRole("button", { name: "Check all executions" }).click();
  await expect(kim.getByText("0 cannot")).toBeVisible();
  await kim.getByRole("button", { name: "Take nothing new…" }).click();
  const mode = kim.getByRole("dialog", { name: "Take nothing new" });
  await mode.getByLabel("Why").fill("moving house");
  await mode.getByRole("button", { name: "Take nothing new" }).click();
  await expect(kim.getByText("moving house")).toBeVisible();
  await kim.getByRole("button", { name: "Take everything…" }).click();
  await kim.getByRole("dialog").getByLabel("Why").fill("we are there");
  await kim.getByRole("dialog").getByRole("button", { name: "Take everything" }).click();
  // The dialog says the same without the name of the mode.
  await expect(kim.getByText("open It takes everything.")).toBeVisible();
});

test("STU-010 who only looks has nothing to click on", async ({ browser }) => {
  const ann = await person(browser, "ann");
  await ann.goto("/#/books/executions?show=all");
  await expect(row(ann, "order-3")).toBeVisible();
  await expect(row(ann, "order-2")).toHaveCount(0);
  await ann.goto("/#/books/executions/order-3");
  await expect(ann.getByText("Only operators decide.")).toBeVisible();
  await expect(ann.getByRole("button", { name: /…/ })).toHaveCount(0);
  await ann.goto("/#/books/executions/order-2");
  await expect(ann.getByRole("alert").first()).toContainText("there is none, or not for you");
});
