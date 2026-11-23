// Static server for the browser tests: one bundler's fixture build, plus the demo's staged artifacts
// served verbatim (no Content-Encoding, or the browser would inflate them and the hashes would not
// match). Artifacts are served under /t/<test-id>/artifacts/, and the requests each test made are
// listed at /__requests?id=<test-id>, so tests running in parallel can see what reached the network.
//
//   node serve.mjs <vite|webpack> <port>
import { createReadStream, existsSync } from "node:fs";
import { createServer } from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

import sirv from "sirv";

const [bundler = "vite", port = "4610"] = process.argv.slice(2);
const here = path.dirname(fileURLToPath(import.meta.url));
const staticDir = path.resolve(here, "../../../../static");
const site = sirv(path.join(here, ".out", bundler), { dev: true, etag: false });
const requests = [];

function sendFile(res, file, type) {
  if (!existsSync(file)) {
    res.writeHead(404).end("missing");
    return;
  }
  res.writeHead(200, { "Content-Type": type, "Cache-Control": "no-store", "Access-Control-Allow-Origin": "*" });
  createReadStream(file).pipe(res);
}

createServer((req, res) => {
  const url = new URL(req.url ?? "/", "http://localhost");
  if (url.pathname === "/__requests") {
    const id = url.searchParams.get("id");
    const mine = requests.filter((r) => r.id === id).map((r) => r.asset);
    res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify(mine));
    return;
  }
  if (url.pathname === "/web-artifacts.json") {
    sendFile(res, path.join(staticDir, "web-artifacts.json"), "application/json");
    return;
  }
  const m = /^\/t\/([\w-]+)\/artifacts\/([\w.-]+)$/.exec(url.pathname);
  if (m) {
    requests.push({ id: m[1], asset: m[2] });
    sendFile(res, path.join(staticDir, "artifacts", m[2]), "application/octet-stream");
    return;
  }
  site(req, res, () => res.writeHead(404).end("not found"));
}).listen(Number(port), "127.0.0.1", () => console.log(`[serve] ${bundler} on http://127.0.0.1:${port}`));
