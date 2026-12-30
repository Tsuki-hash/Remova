import assert from "node:assert/strict";

const registry = "registry+https://github.com/rust-lang/crates.io-index";
const plugin = "tauri-plugin-single-instance";
export const target = "x86_64-pc-windows-msvc";

function lockedPackage(lock, graph, name, version, checksum) {
  const packages = graph.packages.filter(p => p.name === name);
  assert.equal(packages.length, 1, "Unexpected resolution for " + name);
  assert.equal(packages[0].source, registry, "Unexpected source for " + name);
  assert.equal(packages[0].version, version, "Review the advisory for the new " + name);
  const blocks = lock.replaceAll("\r", "").split(/^\[\[package\]\]\n/m)
    .filter(block => block.startsWith('name = "' + name + '"\n'));
  assert.equal(blocks.length, 1, "Expected a single lockfile entry for " + name);
  assert.deepEqual(blocks[0].split("\n").slice(1,4), [
    'version = "' + version + '"', 'source = "' + registry + '"', 'checksum = "' + checksum + '"',
  ]);
  assert.ok(packages[0].id);
  return packages[0].id;
}

function requireEdge(graph, parent, child, platform) {
  const edges = graph.resolve.nodes.flatMap(node => node.deps
    .filter(dep => dep.pkg === child)
    .map(dep => ({parent:node.id, kinds:dep.dep_kinds})));
  assert.deepEqual(edges, [{parent, kinds:[{kind:null,target:platform}]}],
    "The approved dependency path has changed");
}

export function checkScope(lock, all, windows) {
  const root = all.resolve.root;
  assert.ok(root && all.packages.some(p => p.id === root && p.name === "remova"));
  assert.equal(windows.resolve.root, root);
  for (const graph of [all, windows]) {
    const ids = new Set(graph.packages.map(p=>p.id));
    assert.ok(ids.has(root));
    assert.deepEqual(new Set(graph.resolve.nodes.map(n=>n.id)), ids);
    for (const node of graph.resolve.nodes) {
      for (const dep of node.deps) assert.ok(ids.has(dep.pkg), "Incomplete dependency graph");
    }
    const instance = lockedPackage(lock, graph, plugin, "2.4.4",
      "5cd0cb5c412a5071b69bab6a6df1583cbb89460d4a83b6a24769b08d15b6b1e1");
    requireEdge(graph, root, instance, null);
    if (graph === all) {
      const bus = lockedPackage(lock, graph, "zbus", "5.19.2",
        "ab2f4ff70bd33dde7eeb4f4cc8d227d919fdbb45227c26ea72e4e343fb9ffd7b");
      requireEdge(graph, instance, bus, 'cfg(target_os = "linux")');
    }
  }
  for (const name of ["zbus", "zvariant"]) {
    assert.ok(!windows.packages.some(p => p.name === name), "Windows must not depend on " + name);
  }
}

export function auditWindows(lock, cargo) {
  const args = ["metadata","--locked","--offline","--format-version","1","--features","tauri/custom-protocol"];
  const all = JSON.parse(cargo(args));
  const windows = JSON.parse(cargo([...args,"--filter-platform",target]));
  checkScope(lock, all, windows);
  cargo(["audit"]);
}
