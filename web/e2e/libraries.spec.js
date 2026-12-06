import { expect, test } from "./lux.js";

test("adding a library shows the server's errors beside the fields", async ({ page, lux }) => {
  const directory = lux.directory("Movies");
  await page.goto("/libraries");

  await page.getByRole("button", { name: "Add your first library" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill("Movies");
  await dialog.getByLabel("Directory").fill(`${directory}/missing`);
  await dialog.getByRole("button", { name: "Save" }).click();

  const field = dialog.getByLabel("Directory");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await expect(field).toHaveAccessibleDescription(/\S/);

  await field.fill(directory);
  await dialog.getByRole("button", { name: "Save" }).click();

  await expect(dialog).toBeHidden();
  const library = page.getByRole("listitem").filter({ hasText: "Movies" });
  await expect(library.getByText(directory)).toBeVisible();
  await expect(library.getByText("Never scanned")).toBeVisible();
});

test("a scan's progress shows while it runs, without reloading", async ({ page, lux }) => {
  await lux.addLibrary("Movies", {
    "Arrival (2016).mkv": "h264_aac_mp4",
    "Blade Runner 2049 (2017).mkv": "h265_dv_hdr10_eac3_7_1_eng gated",
    "Broken.mkv": "broken",
  });
  await page.goto("/libraries");

  await page.getByRole("button", { name: "Scan Movies" }).click();

  const status = page.getByRole("status").filter({ hasText: "Scanning Movies…" });
  await expect(status).toBeVisible();
  // Two of three are done; the gated one waits.
  await expect(page.getByText(/Probing 2 of 3 · 3 found/)).toBeVisible();
  await expect(page.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "2");
  await expect(page.getByRole("button", { name: "Scan all" })).toBeDisabled();

  lux.openGate();

  await expect(page.getByRole("status").filter({ hasText: "Scan finished" })).toBeVisible();
  await expect(page.getByText("3 found · 2 probed · 1 failed to probe").first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Scan all" })).toBeEnabled();
});

test("a running scan can be cancelled", async ({ page, lux }) => {
  await lux.addLibrary("Movies", { "Arrival (2016).mkv": "h264_aac_mp4 gated" });
  await page.goto("/libraries");

  await page.getByRole("button", { name: "Scan all" }).click();
  await expect(page.getByText(/Probing 0 of 1/)).toBeVisible();
  await page.getByRole("button", { name: "Cancel scan" }).click();

  await expect(page.getByRole("status").filter({ hasText: "Scan cancelled" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Dismiss" })).toBeVisible();
});
