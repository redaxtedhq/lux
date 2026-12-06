import { expect, test } from "./lux.js";

// WebKit merges a request with an identical one still on its way, so a page
// fetching again because something has just changed could get the answer from
// before. main.js numbers each request to keep them apart.
test("identical requests made at once each reach the server", async ({ page }) => {
  await page.goto("/settings");
  await expect(page.getByRole("heading", { level: 1, name: "Settings" })).toBeVisible();

  let sent = 0;
  page.on("request", (request) => {
    if (new URL(request.url()).pathname === "/api/history") sent += 1;
  });
  await page.evaluate(() =>
    Promise.all(
      [1, 2, 3].map(
        () =>
          new Promise((resolve, reject) => {
            const request = new XMLHttpRequest();
            request.open("GET", "/api/history?page=1");
            request.onload = resolve;
            request.onerror = reject;
            request.send();
          }),
      ),
    ),
  );

  expect(sent).toBe(3);
});
