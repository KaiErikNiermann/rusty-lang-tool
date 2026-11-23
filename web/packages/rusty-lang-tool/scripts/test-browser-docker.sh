#!/usr/bin/env bash
# Run the browser tests in Playwright's Ubuntu image, where WebKit's Linux build finds the libraries it
# was built against (Arch, for one, lacks them). Runs the whole matrix unless RLT_BROWSERS is set.
# Build first: `pnpm run build && pnpm run fixtures` (the test:browser script does both).
set -euo pipefail

pkg=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$pkg/../../.." && pwd)
version=$(node -p 'require(process.argv[1]).version' "$pkg/node_modules/@playwright/test/package.json")

exec docker run --rm --init --ipc=host \
  --user "$(id -u):$(id -g)" -e HOME=/tmp -e CI="${CI:-}" -e RLT_BROWSERS="${RLT_BROWSERS:-}" \
  -v "$repo:$repo" -w "$pkg" \
  "mcr.microsoft.com/playwright:v${version}-noble" \
  node node_modules/@playwright/test/cli.js test "$@"
