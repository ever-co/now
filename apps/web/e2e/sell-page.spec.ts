// SPDX-License-Identifier: Apache-2.0
import { expect, type Locator, type Page, test } from "@playwright/test";

/**
 * How the two pages that open with a prompt are laid out: the home page's row of examples, and
 * `/sell`, which opens with the prompt, then the two forms, then everything that explains them.
 */

const top = async (locator: Locator): Promise<number> => {
  const box = await locator.boundingBox();
  expect(box, "the element is drawn").not.toBeNull();
  return box?.y ?? 0;
};

/** The computed fill of an element, as the browser spells it. */
const fill = (locator: Locator): Promise<string> =>
  locator.evaluate((element) => getComputedStyle(element).backgroundColor);

async function open(page: Page, path: string): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(path);
}

test("the home page's examples share one line, and selling is the one that stands out", async ({
  page,
}) => {
  await open(page, "/");
  const chips = page.locator(".ask-chips .ask-chip");
  await expect(chips).toHaveCount(4);
  await expect(chips.last()).toHaveText("Sell my own time");

  const rows = new Set<number>();
  for (const chip of await chips.all()) rows.add(Math.round(await top(chip)));
  expect([...rows], "every example is on the same line").toHaveLength(1);

  // Filled like the page's primary button, and the only one that is.
  const primary = await fill(page.locator(".ask-send"));
  expect(await fill(chips.last())).toBe(primary);
  expect(await fill(chips.first())).not.toBe(primary);

  // It is still an example: a press puts its words in the box.
  await chips.last().click();
  await expect(page.locator("#ask-text")).toHaveValue("Sell my own time");
});

test("/sell opens with the prompt, then the two forms, then what explains them", async ({
  page,
}) => {
  await open(page, "/sell");
  const main = page.locator("main");
  const claim = main.locator("#claim");
  const mint = main.locator("#new-tag");

  const order = [
    await top(main.locator(".ask")),
    await top(main.locator(".sell-ctas")),
    await top(claim),
    await top(main.locator("#how")),
  ];
  expect(order, "prompt, actions, forms, explanation").toEqual([...order].sort((a, b) => a - b));
  expect(await top(mint), "the two forms stand side by side").toBe(await top(claim));

  // The form comes before the text about rank, so it says itself what the money does not do.
  await expect(claim).toContainText("it is not refunded");
  for (const [name, href] of [
    ["Claim your rank", "#claim"],
    ["Start a new tag", "#new-tag"],
    ["Get started", "/start?as=seller"],
  ] as const) {
    await expect(
      main.locator(".sell-ctas").getByRole("link", { name, exact: true }),
    ).toHaveAttribute("href", href);
  }
});

test("/sell folds what a reader looks up, and never a disclosure", async ({ page }) => {
  await open(page, "/sell");
  const main = page.locator("main");

  for (const [summary, inside] of [
    ["Block lengths, your floor, bids and your price", "A beaten bid goes back in full"],
    ["Climbing on a board you already hold today", "A climb is at least $5"],
  ] as const) {
    const text = main.getByText(new RegExp(inside.replace("$", "\\$"), "i"));
    await expect(text, `${inside} waits for a press`).toBeHidden();
    await main.getByText(summary, { exact: true }).click();
    await expect(text).toBeVisible();
  }

  await page.reload();
  for (const said of [
    /Ever Now warrants nothing about the work/,
    /Withdrawing on demand is not built yet/,
    /ID verification is coming, not offered yet/,
    /is ranked by what sellers paid to appear on it today/,
  ]) {
    await expect(main.getByText(said)).toBeVisible();
  }
});
