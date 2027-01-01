import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { checkScope, auditWindows } from "../audit-rust-policy.mjs";

const source = "registry+https://github.com/rust-lang/crates.io-index";
const root = { name:"remova", id:"root" };
const plugin = { name:"tauri-plugin-single-instance", version:"2.4.4", id:"plugin", source };
const bus = { name:"zbus", version:"5.19.3", id:"bus", source };
const edge = (pkg, target=null) => ({pkg,dep_kinds:[{kind:null,target}]});
const linux = 'cfg(target_os = "linux")';
const lock = readFileSync(new URL("../../src-tauri/Cargo.lock", import.meta.url), "utf8");
function graph(windows) {
  const packages = structuredClone([root,plugin,...(windows ? [] : [bus])]);
  const nodes = [{id:root.id,deps:[edge(plugin.id)]},
    {id:plugin.id,deps:windows ? [] : [edge(bus.id, linux)]}];
  if (!windows) nodes.push({id:bus.id,deps:[]});
  return {packages,resolve:{root:root.id,nodes}};
}

test("the single-instance plugin retains the reviewed Linux-only dependency path", () => {
  checkScope(lock,graph(false),graph(true));
  for (const mutate of [
    g=>g.packages[1].version="2.4.5",
    g=>g.packages[1].source=null,
    g=>g.packages[2].version="5.20.0",
    g=>g.packages[2].source="git+https://example.invalid/other",
    g=>g.packages.push({...bus,id:"second"}),
    g=>g.resolve.nodes[0].deps.push(edge(bus.id)),
    g=>g.resolve.nodes[1].deps[0].dep_kinds.push({kind:"build",target:null}),
    g=>g.resolve.nodes[1].deps[0].dep_kinds[0].target=null,
    g=>g.resolve.nodes[1].deps[0].dep_kinds[0].target='cfg(unix)',
    g=>g.resolve.nodes[1].deps=[],
    g=>g.resolve.nodes=[],
  ]) {
    const all=graph(false);
    mutate(all);
    assert.throws(()=>checkScope(lock,all,graph(true)));
  }
  for (const bad of [lock.replace("02fe1794","00000000"),lock.replace("5cd0cb5c","00000000"),lock + '\n[[package]]\nname = "zbus"\nversion = "5.20.0"\n']) {
    assert.throws(()=>checkScope(bad,graph(false),graph(true)));
  }
});

test("a missing Windows graph or a Windows D-Bus dependency fails the check", () => {
  for (const mutate of [
    g=>g.resolve=null,
    g=>g.resolve.root="other",
    g=>g.resolve.nodes[0].deps=[],
    g=>g.packages.push(bus),
    ...[bus, {name:"zvariant",id:"variant",version:"5.15.2",source}].map(pkg => g => {
      g.packages.push(pkg);
      g.resolve.nodes.push({id:pkg.id,deps:[]});
      g.resolve.nodes[1].deps.push(edge(pkg.id));
    }),
    g=>g.resolve.nodes.push({id:bus.id,deps:[]}),
    g=>g.resolve.nodes[1].deps.push(edge(bus.id)),
  ]) {
    const win=graph(true);
    mutate(win);
    assert.throws(()=>checkScope(lock,graph(false),win));
  }
});

test("the full lockfile audit forwards every advisory and metadata errors fail closed", () => {
  let calls=0;
  assert.throws(()=>auditWindows(lock,args=>{
    if(args[0]==="metadata"){
      assert.ok(args.includes("--locked") && args.includes("--offline"));
      const filtered=args.includes("--filter-platform");
      if(filtered) assert.ok(args.includes("x86_64-pc-windows-msvc"));
      return JSON.stringify(graph(filtered));
    }
    calls++;
    assert.deepEqual(args,["audit"]);
    throw Error("another advisory");
  }),/another advisory/);
  assert.equal(calls,1);
  assert.throws(()=>auditWindows(lock,()=>{throw Error("metadata failure")}),/metadata failure/);
});

test("CI uses the scoped check without adding a standing Cargo exemption", () => {
  const workflow=readFileSync(new URL("../../.github/workflows/ci.yml",import.meta.url),"utf8");
  assert.match(workflow,/node \.\.\/scripts\/audit-rust\.mjs\s+if \(\$LASTEXITCODE\) \{ exit \$LASTEXITCODE \}/);
  const config=readFileSync(new URL("../../src-tauri/.cargo/audit.toml",import.meta.url),"utf8");
  assert.match(config,/^ignore\s*=\s*\[\s*\]\s*$/m);
  assert.doesNotMatch(config,/RUSTSEC-2026-0724/);
});

test("the lockfile contains the patched D-Bus packages from crates.io", () => {
  for (const [name, version, checksum] of [
    ["zbus", "5.19.3", "02fe17943936ef422f1e867126531aff27e0380c0d7e4485deb083601536085b"],
    ["zbus_macros", "5.19.3", "3d49a8f2c32a21402df58d0ac294716baf057c957baddef07664074211a2c7cf"],
    ["zvariant", "5.15.2", "e00fd8728c81d48b67a05acc60dae50faeefd3e22affd54593d1012f6d766346"],
  ]) {
    const entries = lock.replaceAll("\r", "").split("[[package]]\n").filter(block => block.startsWith(`name = "${name}"\n`));
    assert.equal(entries.length, 1);
    assert.deepEqual(entries[0].split("\n").slice(1, 4), [
      `version = "${version}"`, `source = "${source}"`, `checksum = "${checksum}"`,
    ]);
  }
});

test("the audit also runs without exclusions for a clean graph", () => {
  const commands = [];
  auditWindows(lock, args => {
    if (args[0] === "metadata") return JSON.stringify(graph(args.includes("--filter-platform")));
    commands.push(args);
  });
  assert.deepEqual(commands, [["audit"]]);
});
