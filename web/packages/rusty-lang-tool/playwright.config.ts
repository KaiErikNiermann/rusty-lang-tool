// Browser tests: the built package, bundled by Vite and by webpack 5, in headless Chromium, Firefox
// and WebKit. `pnpm test:browser` builds the package and both fixtures first.
import { defineConfig, devices } from "@playwright/test";

const BUNDLERS = { vite: 4610, webpack: 4611 } as const;
const BROWSERS = {
  chromium: devices["Desktop Chrome"],
  firefox: devices["Desktop Firefox"],
  webkit: devices["Desktop Safari"],
} as const;

// RLT_BROWSERS=chromium,firefox limits the matrix (WebKit's Linux build needs Ubuntu libraries; run
// the full matrix in the Playwright container, see `just web-test-browser-docker`).
const only = process.env.RLT_BROWSERS ? process.env.RLT_BROWSERS.split(",") : undefined;

export default defineConfig({
  testDir: "test/browser",
  outputDir: "test/browser/.results",
  timeout: 60_000,
  fullyParallel: true,
  workers: 4,
  reporter: [["list"]],
  projects: Object.entries(BUNDLERS).flatMap(([bundler, port]) =>
    Object.entries(BROWSERS)
      .filter(([browser]) => !only || only.includes(browser))
      .map(([browser, device]) => ({
        name: `${bundler}-${browser}`,
        use: { ...device, baseURL: `http://127.0.0.1:${port}` },
        metadata: { bundler },
      })),
  ),
  webServer: Object.entries(BUNDLERS).map(([bundler, port]) => ({
    command: `node test/browser/serve.mjs ${bundler} ${port}`,
    url: `http://127.0.0.1:${port}/web-artifacts.json`,
    reuseExistingServer: false,
  })),
});
