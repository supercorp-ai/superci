#!/usr/bin/env node
// `npx @superci/host …`: superci-host, SuperCI's program for your own computer. The first time, this computer's
// program is fetched from SuperCI's release of this package's version, taken only when signed with SuperCI's release
// key (as the program itself takes its updates), and kept in SuperCI's folder (~/.superci/bin); then it is run with
// what was given. From there it moves to its control plane's version by itself.

import { spawn } from "node:child_process";
import { createPublicKey, verify } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

// The public half of SuperCI's release key (P-256, SEC1), as superci-host carries it.
const SIGNED_BY = "04905a809256d497a477fa82a4bf3e3364a5dacded3e7e04518d6948d9858ebe9d51ef5eb06b058b4a0b0e830ca434c8861129de73c2458e0ce3ca371bf1f15ad1";
const RELEASES = "https://github.com/supercorp-ai/superci/releases/download";

const { version } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));
const system = { "darwin arm64": "darwin-arm64", "linux x64": "linux-x64", "linux arm64": "linux-arm64" }[`${process.platform} ${process.arch}`];
const home = process.env.SUPERCI_HOME || join(homedir(), ".superci");
const program = join(home, "bin", "superci-host");

function fail(why) {
  console.error(`superci-host: ${why}`);
  process.exit(1);
}

// Whether `body` is signed with the release key: `sig`, a DER signature in base64.
function signed(body, sig) {
  const hex = process.env.SUPERCI_HOST_SIGNED_BY || SIGNED_BY;
  const half = (from) => Buffer.from(hex.slice(from, from + 64), "hex").toString("base64url");
  try {
    const key = createPublicKey({ key: { kty: "EC", crv: "P-256", x: half(2), y: half(66) }, format: "jwk" });
    return verify("sha256", body, { key, dsaEncoding: "der" }, Buffer.from(sig.toString().trim(), "base64"));
  } catch {
    return false;
  }
}

async function get(url) {
  const r = await fetch(url).catch((e) => fail(`${url}: ${e.cause?.message ?? e.message}`));
  if (!r.ok) fail(`${url}: ${r.status}`);
  return Buffer.from(await r.arrayBuffer());
}

if (!system) fail(`it runs on Linux (x64, arm64) and on Macs with Apple silicon, not ${process.platform} on ${process.arch}`);
if (!existsSync(program)) {
  const url = `${process.env.SUPERCI_HOST_RELEASES || RELEASES}/v${version}/superci-host-${system}`;
  console.error(`Getting superci-host ${version} for this computer.`);
  const sig = await get(`${url}.sig`);
  const body = await get(url);
  if (!signed(body, sig)) fail(`${url} is not signed with SuperCI's release key; nothing was kept`);
  mkdirSync(join(home, "bin"), { recursive: true });
  // (Put in place in one step: a program running is never written over halfway.)
  writeFileSync(`${program}.part`, body, { mode: 0o755 });
  chmodSync(`${program}.part`, 0o755);
  renameSync(`${program}.part`, program);
  console.error(`superci-host is in ${program}.`);
}

const child = spawn(program, process.argv.slice(2), { stdio: "inherit" });
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
  process.on(signal, () => {
    try {
      child.kill(signal);
    } catch {
      // It may already have ended.
    }
  });
}
child.on("error", (e) => fail(`could not start ${program} (${e.message})`));
child.on("exit", (code, signal) => {
  if (signal) {
    process.removeAllListeners(signal);
    process.kill(process.pid, signal);
  } else {
    process.exitCode = code ?? 1;
  }
});
