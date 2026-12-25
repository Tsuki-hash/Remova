import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

test("a test-only push keeps all tests and cannot approve a release", () => {
  const ci = readFileSync(new URL("../../.github/workflows/ci.yml", import.meta.url), "utf8");
  const [before, bundle] = ci.split(/^  package:\s*$/m);
  assert.match(before, /^  test:\s*\n\s*runs-on:/m);
  assert.doesNotMatch(before, /test-only|npm run package:portable/);
  assert.match(bundle, /needs: test/);
  const condition = bundle.match(/^    if: (.+)$/m)?.[1].trim();
  assert.equal(condition, "github.event_name == 'workflow_dispatch' || (github.event_name == 'push' && !contains(github.event.head_commit.message, '[test-only]'))");
  const gate = readFileSync(new URL("../require-release-ci.ps1", import.meta.url), "utf8");
  assert.match(gate, /foreach \(\$required in @\('test', 'package'\)\)/);
  assert.match(gate, /\$matched\[0\]\.conclusion -cne 'success'/);
});
