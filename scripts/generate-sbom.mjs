import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { parse as toml } from "smol-toml";
import { parse as yaml } from "yaml";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const root = JSON.parse(read("../package.json"));
const pnpm = read("../pnpm-lock.yaml");
const cargo = read("../src-tauri/Cargo.lock");
const output = new URL("../artifacts/sbom.spdx.json", import.meta.url);
const digest = (text) => createHash("sha256").update(text).digest("hex");

export function inventory(js, rust) {
  const lock = yaml(js, { maxAliasCount: 0 });
  const crates = toml(rust).package;
  assert.equal(lock.lockfileVersion, "9.0", "Unsupported pnpm lock format");
  assert.ok(Array.isArray(crates) && crates.length, "Missing Cargo packages");
  // Only packages are identities. Snapshots include peer variants of the same package.
  const ids = Object.keys(lock.packages);
  assert.ok(ids.length, "Missing pnpm packages");
  const rows = ids.map((key) => {
    const at = key.lastIndexOf("@");
    assert.ok(at > 0, "Missing npm version");
    return ["npm", key.slice(0, at), key.slice(at + 1)];
  });
  for (const { name, version } of crates) rows.push(["cargo", name, version]);
  const seen = new Set();
  return rows.map(([ecosystem, name, version]) => {
    assert.ok(
      typeof name === "string" && /^(?:@[\w.-]+\/)?[\w.-]+$/.test(name),
      "Invalid package name"
    );
    assert.ok(
      typeof version === "string" && /^\d+\.\d+\.\d+(?:[-+][\w.+-]+)?$/.test(version),
      "Invalid version"
    );
    const locator = `pkg:${ecosystem}/${name.split("/").map(encodeURIComponent).join("/")}@${encodeURIComponent(version)}`;
    assert.ok(!seen.has(locator), "Duplicate package identity");
    seen.add(locator);
    const app = ecosystem === "cargo" && name === root.name && version === root.version;
    return {
      SPDXID: app ? "SPDXRef-RootPackage" : `SPDXRef-${digest(locator).slice(0, 24)}`,
      name,
      versionInfo: version,
      downloadLocation: "NOASSERTION",
      filesAnalyzed: false,
      licenseConcluded: "NOASSERTION",
      licenseDeclared: "NOASSERTION",
      externalRefs: [
        { referenceCategory: "PACKAGE-MANAGER", referenceType: "purl", referenceLocator: locator }
      ]
    };
  });
}

export function generate(created = new Date().toISOString().replace(/\.\d+Z$/, "Z")) {
  const packages = inventory(pnpm, cargo);
  const ids = new Set(packages.map((item) => item.SPDXID));
  assert.equal(ids.size, packages.length);
  assert.ok(ids.has("SPDXRef-RootPackage"), "App name or version differs from Cargo");
  return {
    spdxVersion: "SPDX-2.3",
    dataLicense: "CC0-1.0",
    SPDXID: "SPDXRef-DOCUMENT",
    name: `${root.name}-${root.version}`,
    documentNamespace: `https://prospectingworkbench.org/spdx/${root.version}/${digest(pnpm + cargo + created).slice(0, 24)}`,
    creationInfo: { created, creators: ["Tool: scripts/generate-sbom.mjs"] },
    packages,
    relationships: [
      {
        spdxElementId: "SPDXRef-DOCUMENT",
        relationshipType: "DESCRIBES",
        relatedSpdxElement: "SPDXRef-RootPackage"
      },
      ...packages
        .filter((item) => item.SPDXID !== "SPDXRef-RootPackage")
        .map((item) => ({
          spdxElementId: "SPDXRef-RootPackage",
          relationshipType: "DEPENDS_ON",
          relatedSpdxElement: item.SPDXID
        }))
    ]
  };
}

export function verify(document) {
  // Independently compare every identity to the source tables, including the Rust app.
  const npm = new Set(Object.keys(yaml(pnpm, { maxAliasCount: 0 }).packages));
  const crates = new Set(toml(cargo).package.map((p) => `${p.name}@${p.version}`));
  for (const item of document.packages) {
    const purl = item.externalRefs[0].referenceLocator;
    const expected = purl.startsWith("pkg:npm/") ? npm : crates;
    assert.ok(
      expected.delete(`${item.name}@${item.versionInfo}`),
      "Unexpected or duplicate package"
    );
  }
  assert.equal(npm.size + crates.size, 0, "Missing package");
  const created = document.creationInfo.created;
  assert.match(created, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
  assert.deepEqual(document, generate(created));
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  if (!process.argv.includes("--check")) {
    mkdirSync(new URL("../artifacts/", import.meta.url), { recursive: true });
    writeFileSync(output, `${JSON.stringify(generate(), null, 2)}\n`);
  }
  const document = JSON.parse(readFileSync(output, "utf8"));
  verify(document);
  console.log(`Verified ${document.packages.length} SPDX packages against both lockfiles.`);
}
