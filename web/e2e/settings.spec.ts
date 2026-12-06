import type { Locator, Page } from "@playwright/test";

import { expect, test } from "./lux.ts";

// The browser's own zone, for times without a chosen one.
test.use({ timezoneId: "Europe/Berlin" });

test.beforeEach(async ({ lux }) => {
  await lux.addLibrary("Movies", { "Arrival (2016).mkv": "h264_aac_mp4" });
  await lux.scan();
});

const twelveHour = /\d{1,2}:\d{2} (AM|PM)/;
const twentyFourHour = /\d{2}:\d{2}(?! [AP]M)/;

function historyTime(page: Page): Locator {
  return page
    .getByRole("listitem")
    .filter({ hasText: "Scan of all libraries" })
    .locator("lux-time");
}

test("<lux-time> formats times as the preferences say, with each zone's rules", async ({
  page,
}) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();

  // Rendered by the element itself, as Format.elm would write it.
  const shown = await page.evaluate(() => {
    const render = (attributes: Record<string, string>) => {
      const element = document.createElement("lux-time");
      for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);

      document.body.append(element);
      const result = { text: element.textContent, title: element.title };
      element.remove();

      return result;
    };

    const time = (datetime: string, attributes: Record<string, string>) =>
      render({
        datetime,
        format: "date-time",
        "date-format": "month_day_year",
        "time-format": "twenty_four_hour",
        ...attributes,
      });
    const summer = "2026-07-01T12:00:00.000Z";
    const winter = "2026-01-15T12:00:00.000Z";
    const newYork = { "time-zone": "America/New_York" };

    return {
      summer: time(summer, newYork),
      winter: time(winter, newYork),
      twelveHour: time(summer, { ...newYork, "time-format": "twelve_hour" }),
      dayMonthYear: time(summer, { ...newYork, "date-format": "day_month_year" }),
      yearMonthDay: time(summer, { ...newYork, "date-format": "year_month_day" }),
      dateOnly: time(summer, { ...newYork, format: "date" }),
      midnight: time("2026-07-01T04:00:00.000Z", newYork),
      midnightTwelveHour: time("2026-07-01T04:00:00.000Z", {
        ...newYork,
        "time-format": "twelve_hour",
      }),
      browserZone: time(summer, {}),
      unknownZone: time(summer, { "time-zone": "Mars/Olympus_Mons" }),
      invalid: time("not a time", newYork),
      missing: render({ format: "date-time", ...newYork }),
    };
  });

  expect(shown.summer.text).toBe("Jul 1, 2026, 08:00");
  expect(shown.summer.title).toContain("EDT");
  expect(shown.winter.text).toBe("Jan 15, 2026, 07:00");
  expect(shown.winter.title).toContain("EST");
  expect(shown.twelveHour.text).toBe("Jul 1, 2026, 8:00 AM");
  expect(shown.dayMonthYear.text).toBe("1 Jul 2026, 08:00");
  expect(shown.yearMonthDay.text).toBe("2026-07-01 08:00");
  expect(shown.dateOnly.text).toBe("Jul 1, 2026");
  expect(shown.midnight.text).toBe("Jul 1, 2026, 00:00");
  expect(shown.midnightTwelveHour.text).toBe("Jul 1, 2026, 12:00 AM");
  expect(shown.browserZone.text).toBe("Jul 1, 2026, 14:00");
  expect(shown.unknownZone.text).toBe("Jul 1, 2026, 14:00");
  expect(shown.invalid.text).toBe("");
  // Not 1970, which is what `new Date(null)` would give.
  expect(shown.missing.text).toBe("");
});

test("saved preferences change the times shown everywhere, and last", async ({ page }) => {
  await page.goto("/history");
  await expect(historyTime(page)).toHaveText(twentyFourHour);

  await page.getByRole("link", { name: "Settings" }).click();
  await page.getByRole("combobox", { name: "Times" }).selectOption({ label: "2:05 PM" });
  await page.getByRole("combobox", { name: "Dates" }).selectOption({ label: "2026-12-06" });
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Saved." })).toBeVisible();

  await page.getByRole("link", { name: "History" }).click();
  await expect(historyTime(page)).toHaveText(/^\d{4}-\d{2}-\d{2} \d{1,2}:\d{2} (AM|PM)$/);

  await page.reload();
  await expect(historyTime(page)).toHaveText(/^\d{4}-\d{2}-\d{2} \d{1,2}:\d{2} (AM|PM)$/);
  await page.getByRole("link", { name: "Settings" }).click();
  await expect(page.getByRole("combobox", { name: "Times" })).toHaveValue("twelve_hour");
});

test("an answer to a save made on the Settings page still counts once the page is left", async ({
  page,
}) => {
  const { promise: answered, resolve: answer } = Promise.withResolvers<void>();

  await page.route("**/api/preferences", async (route) => {
    if (route.request().method() === "PUT") await answered;

    await route.continue();
  });

  await page.goto("/settings");
  await page.getByRole("combobox", { name: "Times" }).selectOption({ label: "2:05 PM" });
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByRole("link", { name: "History" }).click();
  await expect(historyTime(page)).toHaveText(twentyFourHour);

  answer();
  await expect(historyTime(page)).toHaveText(twelveHour);
});

test("the preferences read at startup don't undo a save that's made before they arrive", async ({
  page,
}) => {
  // Holds back the first read, Main's at startup, with what the server had
  // then; lets the Settings page's own read through.
  const { promise: released, resolve: release } = Promise.withResolvers<void>();
  let reads = 0;

  await page.route("**/api/preferences", async (route) => {
    if (route.request().method() !== "GET" || reads++ > 0) return route.continue();

    const stale = await route.fetch();
    await released;
    await route.fulfill({ response: stale });
  });

  await page.goto("/history");
  await page.getByRole("link", { name: "Settings" }).click();
  await page.getByRole("combobox", { name: "Times" }).selectOption({ label: "2:05 PM" });
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Saved." })).toBeVisible();
  await page.getByRole("link", { name: "History" }).click();
  await expect(historyTime(page)).toHaveText(twelveHour);

  const finished = page.waitForEvent("requestfinished", (request) =>
    request.url().endsWith("/api/preferences"),
  );
  release();
  await finished;

  // Two frames, for Elm to take the answer and draw.
  await page.evaluate(
    () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
  );
  await expect(historyTime(page)).toHaveText(twelveHour);
});
