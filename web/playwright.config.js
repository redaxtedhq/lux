import { defineConfig, devices } from "@playwright/test";

// The end-to-end tests run against the release binary (`just test-e2e` builds
// it), one server per test: see e2e/lux.js.
export default defineConfig({
  testDir: "e2e",
  outputDir: "../test-results",
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  // CI agents are small, and a container's CPU quota doesn't change the CPU
  // count Playwright sizes its workers by: left to it, it starts more browsers
  // than there are CPUs, and pages wait seconds for the CPU.
  workers: process.env.CI ? 2 : undefined,
  expect: { timeout: process.env.CI ? 10_000 : 5_000 },
  reporter: process.env.CI
    ? [["list"], ["html", { open: "never", outputFolder: "../playwright-report" }]]
    : "list",
  use: {
    trace: "retain-on-failure",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"] } },
    { name: "firefox", use: { ...devices["Desktop Firefox"] } },
    { name: "webkit", use: { ...devices["Desktop Safari"] } },
  ],
});
