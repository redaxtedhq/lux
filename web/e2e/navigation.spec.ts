import { expect, test } from "./lux.ts";

const pages: [name: string, path: string][] = [
  ["Dashboard", "/"],
  ["Libraries", "/libraries"],
  ["Media files", "/media"],
  ["Audits", "/audits"],
  ["History", "/history"],
  ["Settings", "/settings"],
];

test("the sidebar reaches every page, marks the current one, and Back works", async ({ page }) => {
  await page.goto("/");
  const sidebar = page.getByRole("navigation").first();

  for (const [name, path] of pages) {
    await sidebar.getByRole("link", { name, exact: true }).click();
    await expect(page).toHaveURL(path);
    await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
    await expect(sidebar.getByRole("link", { name, exact: true })).toHaveAttribute(
      "aria-current",
      "page",
    );
    await expect(page).toHaveTitle(new RegExp(name));
  }

  await page.goBack();
  await expect(page.getByRole("heading", { level: 1, name: "History" })).toBeVisible();
});

test("every page loads from its address, as after a reload", async ({ page }) => {
  for (const [name, path] of pages) {
    await page.goto(path);
    await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  }
});

test("an unknown address says there's nothing there", async ({ page }) => {
  await page.goto("/no-such-page");
  await expect(page.getByRole("heading", { level: 1, name: "Page not found" })).toBeVisible();
});

test("a file that's gone says so", async ({ page }) => {
  await page.goto("/media/01938f2d-0000-7000-8000-000000000002");
  await expect(page.getByRole("heading", { level: 1, name: "File not found" })).toBeVisible();
});
