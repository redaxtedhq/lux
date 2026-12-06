import type { Locator, Page } from "@playwright/test";

import { expect, test } from "./lux.ts";

test.beforeEach(async ({ lux }) => {
  await lux.addLibrary("Movies", {
    "Arrival (2016).mkv": "h264_aac_mp4",
    "Blade Runner 2049 (2017).mkv": "h265_dv_hdr10_eac3_7_1_eng",
    "Dune (2021).mkv": "h265_dv_hdr10_plus_truehd_7_1_eng",
    "Broken.mkv": "broken",
  });
  await lux.addLibrary("Shows", { "Severance S01E01.mkv": "h264_dtshdma_7_1_eng" });
  await lux.scan();
});

function names(page: Page): Locator {
  return page.getByRole("table").getByRole("link");
}

test("the list's search and filters live in the URL, and Back undoes them", async ({ page }) => {
  await page.goto("/media");
  await expect(names(page)).toHaveCount(5);

  await page.getByRole("combobox", { name: "Library" }).selectOption({ label: "Movies" });
  await expect(page).toHaveURL(/[?&]library=/);
  await expect(names(page)).toHaveCount(4);

  await page.getByRole("combobox", { name: "Probe" }).selectOption({ label: "Probe failed" });
  await expect(page).toHaveURL(/[?&]probeFailed=true/);
  await expect(names(page)).toHaveText(["Broken"]);

  await page.goBack();
  await expect(page).not.toHaveURL(/probeFailed/);
  await expect(page.getByRole("combobox", { name: "Probe" })).toHaveValue("");
  await expect(names(page)).toHaveCount(4);

  await page.goBack();
  await expect(page).toHaveURL(/\/media$/);
  await expect(page.getByRole("combobox", { name: "Library" })).toHaveValue("");
  await expect(names(page)).toHaveCount(5);

  // A search adds an entry; refining it replaces that entry rather than adding
  // one per pause in the typing.
  const search = page.getByRole("searchbox", { name: "Search" });
  await search.fill("blade");
  await expect(page).toHaveURL(/[?&]q=blade$/);
  await expect(names(page)).toHaveText(["Blade Runner 2049 (2017)"]);
  await search.fill("blade runner");
  await expect(page).toHaveURL(/[?&]q=blade(\+|%20)runner/);
  await expect(names(page)).toHaveText(["Blade Runner 2049 (2017)"]);

  await page.goBack();
  await expect(page).toHaveURL(/\/media$/);
  await expect(page.getByRole("searchbox", { name: "Search" })).toHaveValue("");
  await expect(names(page)).toHaveCount(5);

  await page.goForward();
  await expect(page.getByRole("searchbox", { name: "Search" })).toHaveValue("blade runner");
  await expect(names(page)).toHaveText(["Blade Runner 2049 (2017)"]);
});

test("a typed URL opens the list filtered", async ({ page }) => {
  await page.goto("/media?q=dune");
  await expect(page.getByRole("searchbox", { name: "Search" })).toHaveValue("dune");
  await expect(names(page)).toHaveText(["Dune (2021)"]);
});

test("a file's page shows its summary, tracks and audits, and links back", async ({
  page,
  lux,
}) => {
  await lux.runAudits();
  await page.goto("/media");
  await names(page).filter({ hasText: "Dune (2021)" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "Dune (2021)" })).toBeVisible();
  await expect(
    page.getByRole("definition").filter({ hasText: "2160p · Dolby Vision · HEVC" }),
  ).toBeVisible();
  await expect(page.getByRole("heading", { name: "Audio (2)" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Low-bitrate 2160p video" })).toBeVisible();

  await page.getByRole("link", { name: "Movies" }).last().click();
  await expect(page).toHaveURL(/\/media\?library=/);
  await expect(names(page)).toHaveCount(4);
});

test("a finding links to its file", async ({ page, lux }) => {
  await lux.runAudits();
  await page.goto("/audits");
  await page.getByRole("link", { name: "Low-bitrate 2160p video" }).click();
  await page.getByRole("link", { name: "Dune (2021)" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "Dune (2021)" })).toBeVisible();
});

test.describe("the ffprobe report", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/media?q=arrival");
    await names(page).first().click();
    await page.getByRole("button", { name: "Show the report" }).click();
    await expect(page.locator("#ffprobe-report")).toContainText('"codec_name"');
  });

  test("can be copied", async ({ page, browserName, context }) => {
    await page.getByRole("button", { name: "Copy" }).click();
    await expect(page.getByRole("status").filter({ hasText: "Copied" })).toBeVisible();

    // Only Chromium lets a test read the clipboard back.
    if (browserName === "chromium") {
      await context.grantPermissions(["clipboard-read"]);
      const copied = await page.evaluate(() => navigator.clipboard.readText());
      expect(JSON.parse(copied).format.format_name).toBe("mov,mp4,m4a,3gp,3g2,mj2");
    }

    // The label goes back after a moment.
    await expect(page.getByRole("status").filter({ hasText: "Copied" })).toBeHidden();
  });

  test("can be copied without the clipboard API, as on plain HTTP", async ({ page }) => {
    await page.evaluate(() => Object.defineProperty(navigator, "clipboard", { value: undefined }));

    // From the keyboard: Safari doesn't focus a button that's clicked.
    const button = page.locator("lux-copy button");
    await button.focus();
    await page.keyboard.press("Enter");

    await expect(page.getByRole("status").filter({ hasText: "Copied" })).toBeVisible();
    // Focus goes back to the button, not the off-screen text area.
    await expect(button).toBeFocused();
  });

  test("can be hidden again", async ({ page }) => {
    await page.getByRole("button", { name: "Hide the report" }).click();

    await expect(page.locator("#ffprobe-report")).toBeHidden();
  });
});
