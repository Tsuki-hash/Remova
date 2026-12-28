import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";

const root = new URL("../../", import.meta.url);
const read = path => readFileSync(new URL(path, root), "utf8");
const pages = [
  ["index.html", "en.html", "README.md", "卸载有依据，清理有分寸。", "正式版"],
  ["en.html", "index.html", "README.en.md", "Know what goes. Keep what matters.", "Stable release"],
];

for (const [page, alternate, guide, motto, stable] of pages) {
  test(page + " and its README introduce the same product and link to each other", () => {
    const html = read("website/" + page);
    const md = read(guide);
    assert.ok(md.includes(motto));
    assert.ok(md.includes("https://tsuki-hash.github.io/Remova/" + (page === "index.html" ? "" : page)));
    const headline = html.match(/<h1[^>]*>(.*?)<\/h1>/s)?.[1].replace(/<[^>]+>/g, "");
    assert.equal(headline, motto);
    assert.ok(html.includes('href="' + alternate + '"'));
    assert.ok(html.includes(stable));
    assert.doesNotMatch(html, /开发预览|尚在开发中|开发中的界面|development preview|features in development/i);
    for (const [, path] of html.matchAll(/(?:src|href|poster)="(assets\/[^"#]+)(?:#[^"]*)?"/g)) {
      assert.ok(existsSync(new URL("website/" + path, root)), path);
    }
    const ids = [...html.matchAll(/\bid="([^"]+)"/g)].map(match => match[1]);
    assert.equal(new Set(ids).size, ids.length);
    for (const [, id] of html.matchAll(/href="#([^"]+)"/g)) assert.ok(ids.includes(id), id);
  });
}

test("both product pages link to the same stable Windows packages and verification files", () => {
  // A development branch can be ahead of the published release.
  const version = read("RELEASE-STATUS.md").match(/^## (\d+\.\d+\.\d+) \(published /m)?.[1];
  assert.ok(version);
  const release = "https://github.com/Tsuki-hash/Remova/releases/";
  const files = ["-setup.exe", "_zh-CN.msi", "-portable.zip"]
    .map(end => "Remova_" + version + "_x64" + end)
    .concat("SHA256SUMS.txt", "SBOM.cdx.json");
  for (const [page] of pages) {
    const html = read("website/" + page);
    assert.ok(html.includes('href="' + release + "tag/v" + version + '"'));
    assert.match(html, /未签名|unsigned/i);
    const downloads = [...html.matchAll(/href="([^"]+\/releases\/download\/[^"]+)"/g)].map(m => m[1]);
    assert.deepEqual([...new Set(downloads)].sort(), files.map(f => release + "download/v" + version + "/" + f).sort());
  }
});
