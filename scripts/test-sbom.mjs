import assert from "node:assert/strict";
import test from "node:test";
import { generate, inventory, verify } from "./generate-sbom.mjs";

const js = `lockfileVersion: '9.0'
packages:
  '@scope/name@1.0.0': {}
  abc@2.0.0: {}
snapshots:
  '@scope/name@1.0.0(abc@2.0.0)': {}
`;
const rust = '[[package]]\nversion = "1.0.0+build"\nname = "crate-name"\n';

test("quoted scopes, peer snapshots, unquoted keys and Cargo build metadata", () => {
  assert.deepEqual(
    inventory(js, rust).map((x) => x.externalRefs[0].referenceLocator),
    ["pkg:npm/%40scope/name@1.0.0", "pkg:npm/abc@2.0.0", "pkg:cargo/crate-name@1.0.0%2Bbuild"]
  );
  assert.throws(() => inventory(js.replace("abc@2.0.0", "no-version"), rust));
  assert.throws(() => inventory(js, rust + rust));
  assert.throws(() => inventory(js.replace("9.0", "10.0"), rust));
});
test("missing, duplicate, stale or malformed packages and broken relations fail verification", () => {
  const original = generate();
  verify(original);
  for (const change of [
    (s) => s.packages.pop(),
    (s) => s.packages.push(s.packages[0]),
    (s) => {
      s.packages[0].versionInfo = "0.0.0";
    },
    (s) => {
      s.packages[0].externalRefs[0].referenceLocator = "pkg:npm/name@0.0.0";
    },
    (s) => s.relationships.pop()
  ]) {
    const document = structuredClone(original);
    change(document);
    assert.throws(() => verify(document));
  }
});
