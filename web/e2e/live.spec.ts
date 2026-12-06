// Pages follow jobs over the event stream: a scan started elsewhere (another
// tab, here the API) shows up and finishes without a reload.

import type { Request } from "@playwright/test";

import { expect, type Scan, test } from "./lux.ts";

const files = {
  "Arrival (2016).mkv": "h264_aac_mp4",
  "Dune (2021).mkv": "h265_dv_hdr10_plus_truehd_7_1_eng gated",
};

test("History follows a running scan", async ({ page, lux }) => {
  await lux.addLibrary("Movies", files);
  await page.goto("/history");
  await expect(page.getByText("Nothing has run yet.", { exact: false })).toBeVisible();

  await lux.api("POST", "/api/scans", { libraryId: null });

  const entry = page.getByRole("listitem").filter({ hasText: "Scan of all libraries" });
  await expect(entry.getByText("Running", { exact: true })).toBeVisible();
  await expect(entry.getByText(/Probing 1 of 2/)).toBeVisible();

  lux.openGate();

  await expect(entry.getByText("Completed", { exact: true })).toBeVisible();
  await expect(entry.getByText("2 found · 2 probed")).toBeVisible();
});

test("the Dashboard counts files as a scan finishes", async ({ page, lux }) => {
  await lux.addLibrary("Movies", files);
  // The page fetches at the start and again once its event stream opens. Both
  // are over before the scan can finish, so new counts can only come from the
  // scan's news.
  const isDashboard = (request: Request): boolean =>
    new URL(request.url()).pathname === "/api/dashboard";

  let fetching = 0;
  page.on("request", (request) => isDashboard(request) && (fetching += 1));
  page.on("requestfinished", (request) => isDashboard(request) && (fetching -= 1));
  page.on("requestfailed", (request) => isDashboard(request) && (fetching -= 1));

  const streaming = page.waitForResponse(
    (response) => new URL(response.url()).pathname === "/api/events",
  );
  await page.goto("/");
  await streaming;

  const total = page
    .getByRole("definition")
    .filter({ has: page.getByRole("link") })
    .first();
  await expect(total).toHaveText("0");

  const scan = await lux.api<Scan>("POST", "/api/scans", { libraryId: null });
  await lux.until<Scan>(
    `/api/scans/${scan.id}`,
    (current) => current.libraries[0]?.files.probed === 1,
  );
  await expect.poll(() => fetching).toBe(0);

  lux.openGate();

  await expect(total).toHaveText("2");
  await expect(page.getByRole("link", { name: "Dune (2021)" })).toBeVisible();
});

test("running the audits shows their findings", async ({ page, lux }) => {
  await lux.addLibrary("Movies", { "Dune (2021).mkv": "h265_dv_hdr10_plus_truehd_7_1_eng" });
  await lux.scan();
  await page.goto("/audits");

  await page.getByRole("button", { name: "Run audits" }).click();

  await expect(page.getByRole("status").filter({ hasText: /^Last run / })).toBeVisible();
  const audit = page
    .getByRole("listitem")
    .filter({ has: page.getByRole("heading", { name: "Low-bitrate 2160p video" }) });
  await expect(audit.getByText("1 file", { exact: true })).toBeVisible();
});
