import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import http from "node:http";
import { once } from "node:events";
import { runInNewContext } from "node:vm";

const fixture = readFileSync(new URL("../test-nsis-maintenance.ps1", import.meta.url), "utf8");
const source = fixture.split("$web = @'")[1].split("\n'@")[0];

test("the updater fixture refuses older releases and distinguishes a failed check from a short body", async t => {
  const payload = Buffer.alloc(8192, 1);
  let server;
  const files = new Map([["asset.exe",payload],["modified.exe", Buffer.from("changed")],["release-older.json",Buffer.from("older")]]);
  const fakeFs = {
    existsSync: name => files.has(name),
    statSync: name => ({size:files.get(name).length}),
    createReadStream: name => ({pipe: response => response.end(files.get(name))}),
    readFileSync: name => files.get(name),
    writeFileSync: () => {},
  };
  runInNewContext(source, {require(name) {
    if(name==="node:fs") return fakeFs;
    assert.equal(name,"node:http");
    return {createServer: handler => (server=http.createServer(handler))};
  }});
  t.after(()=>server.close());
  await once(server,"listening");
  const url = "http://127.0.0.1:" + server.address().port;
  await assert.rejects(fetch(url+"/release-offline.json"));
  const setup = mode => url + "/" + mode + "/download/v1.9.0/Remova_1.9.0_x64-setup.exe";
  const partial=await fetch(setup("truncated"));
  assert.equal(partial.status,200);
  assert.equal(Number(partial.headers.get("content-length")),payload.length);
  const reader=partial.body.getReader();
  const first=await reader.read();
  assert.ok(first.value.length>0 && first.value.length<payload.length);
  await assert.rejects(reader.read());
  assert.equal(await (await fetch(url+"/release-older.json")).text(),"older");
  for (const mode of ["install", "mismatch"]) {
    const response = await fetch(setup(mode));
    assert.equal(response.status, 200);
    assert.deepEqual(Buffer.from(await response.arrayBuffer()), payload);
  }
  assert.equal(await (await fetch(setup("reject"))).text(), "changed");
  assert.equal((await fetch(setup("install").replace("v1.9.0", "v1.8.0"))).status, 404);
  assert.equal((await fetch(setup("install").replace("x64", "x86_64"))).status, 404);
  for(const mode of ["older","offline","truncated","equal","reject","mismatch","install"]) {
    assert.ok(fixture.includes("Outcome = '"+mode+"'"));
  }
});
