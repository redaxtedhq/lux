import type { Locator, Page } from "@playwright/test";

import { expect, test } from "./lux.ts";

test.beforeEach(async ({ page, lux }) => {
  await lux.addLibrary("Movies", {
    "Arrival (2016).mkv": "h264_aac_mp4",
    "Blade Runner (1982).mkv": "h264_ac3_5_1_eng",
    "Blade Runner 2049 (2017).mkv": "h265_dv_hdr10_eac3_7_1_eng",
    "Dune (2021).mkv": "h265_dv_hdr10_plus_truehd_7_1_eng",
  });
  await lux.scan();
  await page.goto("/");
  await expect(page.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
});

function palette(page: Page): Locator {
  return page.getByRole("dialog", { name: "Search media files" });
}

function searchBox(page: Page): Locator {
  return palette(page).getByRole("combobox", { name: "Search media files" });
}

test("the Search button opens the palette, with the search box focused; Escape closes it", async ({
  page,
}) => {
  const button = page.getByRole("button", { name: /^Search/ });
  await expect(button).toHaveAccessibleName(
    process.platform === "darwin" ? "Search ⌘K" : "Search Ctrl K",
  );

  await button.focus();
  await page.keyboard.press("Enter");

  await expect(searchBox(page)).toBeFocused();

  await page.keyboard.press("Escape");
  await expect(palette(page)).toBeHidden();
  // Focus goes back to what had it.
  await expect(button).toBeFocused();
});

test("⌘K (Ctrl K off Apple devices) opens the palette from anywhere, even a text field", async ({
  page,
}) => {
  await page.keyboard.press("ControlOrMeta+k");
  await expect(searchBox(page)).toBeFocused();
  await page.keyboard.press("Escape");

  await page.goto("/media");
  await page.getByRole("searchbox", { name: "Search" }).focus();
  await page.keyboard.press("ControlOrMeta+k");
  await expect(searchBox(page)).toBeFocused();
});

test("/ opens the palette, but types a slash in a text field", async ({ page }) => {
  await page.keyboard.press("/");
  await expect(searchBox(page)).toBeFocused();
  // Not a second time over the palette: it's a character there.
  await page.keyboard.press("/");
  await expect(searchBox(page)).toHaveValue("/");
  await page.keyboard.press("Escape");

  await page.goto("/media");
  const field = page.getByRole("searchbox", { name: "Search" });
  await field.focus();
  await page.keyboard.press("/");
  await expect(field).toHaveValue("/");
  await expect(palette(page)).toBeHidden();
});

test("the shortcuts don't open the palette over another dialog", async ({ page }) => {
  await page.goto("/libraries");
  await page.getByRole("button", { name: "Add library" }).click();
  const form = page.getByRole("dialog");
  await expect(form).toBeVisible();

  await page.keyboard.press("ControlOrMeta+k");
  await form.getByLabel("Name").focus();
  await page.keyboard.press("/");

  await expect(palette(page)).toBeHidden();
  await expect(form.getByLabel("Name")).toHaveValue("/");
});

test("results can be chosen with the keyboard, and opening one closes the palette", async ({
  page,
}) => {
  await page.keyboard.press("ControlOrMeta+k");
  await expect(searchBox(page)).toBeFocused();
  await page.keyboard.type("blade runner");

  const options = palette(page).getByRole("option");
  await expect(options).toHaveCount(2);
  await expect(options.first()).toHaveAttribute("aria-selected", "true");

  await page.keyboard.press("ArrowDown");
  await expect(options.nth(1)).toHaveAttribute("aria-selected", "true");
  const chosen = (await options.nth(1).getByRole("link").textContent()) ?? "";
  const name = chosen.includes("2049") ? "Blade Runner 2049 (2017)" : "Blade Runner (1982)";
  await page.keyboard.press("Enter");

  await expect(palette(page)).toBeHidden();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
});

test("a search with no match says so", async ({ page }) => {
  await page.keyboard.press("ControlOrMeta+k");
  await expect(searchBox(page)).toBeFocused();
  await page.keyboard.type("zzz");

  await expect(palette(page).getByText("No files match “zzz”.")).toBeVisible();
});

test("going Back while the palette is open closes it", async ({ page }) => {
  await page.getByRole("link", { name: "History" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "History" })).toBeVisible();

  await page.keyboard.press("ControlOrMeta+k");
  await expect(searchBox(page)).toBeFocused();
  await page.goBack();

  await expect(page.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
  await expect(palette(page)).toBeHidden();
});
