#!/usr/bin/env node
// The Windows application uses the single-instance plugin's Win32 implementation.
// RUSTSEC-2026-0724 affects only its Linux D-Bus dependency. Re-evaluate on
// any change to the locked pair, the dependency edges or the Windows graph.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { auditWindows, target } from "./audit-rust-policy.mjs";

const cwd = fileURLToPath(new URL("../src-tauri/", import.meta.url));
const options = {cwd, encoding:"utf8", maxBuffer:64*1024*1024};
const lockPath = new URL("../src-tauri/Cargo.lock", import.meta.url);
const lock = readFileSync(lockPath,"utf8");
assert.equal(process.platform, "win32");
assert.equal(process.arch, "x64");
assert.equal(process.env.CARGO_BUILD_TARGET ?? target, target);
auditWindows(lock, args => {
  if (args[0] === "metadata") return execFileSync("cargo",args,options);
  assert.ok(lock === readFileSync(lockPath,"utf8"), "Lockfile changed during verification");
  console.log("Verified the Linux-only zbus 5.19.0 edge and its absence from " + target);
  execFileSync("cargo",args,{...options,stdio:"inherit"});
});
