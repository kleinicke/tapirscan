// Read-only publication gate. These checks accept the deliberately simple package TOML layout.
import { readFileSync, existsSync } from "node:fs";
const root = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const npm = JSON.parse(read("bindings/javascript/package.json"));
const toml = read("bindings/python/pyproject.toml");
const section = (name) => toml.split(`[${name}]`)[1]?.split(/^\[/m)[0] ?? "";
const field = (text, name) => text.match(new RegExp(`^${name}\\s*=\\s*"([^"]+)"`, "m"))?.[1];
const project = section("project");
const mcp = JSON.parse(read("server.json"));
const lock = JSON.parse(read("bindings/javascript/package-lock.json"));
const versions = [
  ["Python", field(project, "version")],
  ["Python __version__", field(read("bindings/python/src/tapirscan/__init__.py"), "__version__")],
  ["Rust", field(read("bindings/rust/Cargo.toml"), "version")],
  ["C facade", field(read("bindings/c/Cargo.toml"), "version")],
  ["WASM adapter", field(read("bindings/wasm/Cargo.toml"), "version")],
  ["Dart", read("bindings/flutter/pubspec.yaml").match(/^version:\s*(\S+)/m)?.[1]],
  ["C++", read("bindings/cpp/CMakeLists.txt").match(/project\(Tapirscan VERSION (\S+)/)?.[1]],
  [
    "Java",
    read("bindings/java/pom.xml").match(/<artifactId>tapirscan<\/artifactId><version>([^<]+)/)?.[1],
  ],
  ["Java README jar", read("bindings/java/README.md").match(/tapirscan-([\d.]+)\.jar/)?.[1]],
  ["npm lockfile", lock.version],
  ["npm lockfile root", lock.packages?.[""].version],
];
// Registry pages render these READMEs outside the repository, so relative links that
// leave the package directory break there.
const outsideLinks = ["javascript", "python", "rust", "flutter"].flatMap((name) =>
  [...read(`bindings/${name}/README.md`).matchAll(/\]\((\.\.\/[^)\s]*)\)/g)].map(
    ([, target]) =>
      `bindings/${name}/README.md links outside its package with ${target}; use an absolute URL`,
  ),
);
const issues = [
  [
    npm.name === "tapirscan" && field(project, "name") === "tapirscan",
    "Package names must both be tapirscan",
  ],
  ...versions.map(([name, version]) => [
    version === npm.version,
    `${name} version ${version} differs from npm ${npm.version}`,
  ]),
  ...[
    ["server.json version", mcp.version],
    ["server.json package version", mcp.packages[0].version],
    ["server.json uvx pin", mcp.packages[0].runtimeArguments[0].value.split("==")[1]],
  ].map(([name, version]) => [
    version === npm.version,
    `${name} ${version} differs from npm ${npm.version}; update server.json`,
  ]),
  [
    mcp.description.length <= 100,
    "server.json description is over the MCP registry limit of 100 characters",
  ],
  [
    read("bindings/python/README.md").includes(`mcp-name: ${mcp.name}`),
    "bindings/python/README.md needs the mcp-name line of server.json for the MCP registry",
  ],
  [existsSync(new URL("LICENSE", root)), "Choose the project license and add LICENSE"],
  [
    npm.license && field(project, "license"),
    "Record the selected license in both package manifests",
  ],
  [
    npm.repository && field(section("project.urls"), "Repository"),
    "Set the public repository in both manifests",
  ],
  [npm.author && /^authors\s*=\s*\[/m.test(project), "Record the author/copyright identity"],
  [!npm.private, "Remove npm private:true once publication metadata is approved"],
  [
    new RegExp(`^## ${npm.version.replaceAll(".", "\\.")}$`, "m").test(
      read("bindings/flutter/CHANGELOG.md"),
    ),
    `Add ## ${npm.version} to bindings/flutter/CHANGELOG.md, which pub.dev shows`,
  ],
  ...["flutter", "javascript", "python", "rust"]
    .map((name) => `bindings/${name}/LICENSE`)
    .map((path) => [existsSync(new URL(path, root)), `Include the project license in ${path}`]),
]
  .filter(([ok]) => !ok)
  .map(([, message]) => message)
  .concat(outsideLinks);
for (const issue of issues) console.error(`BLOCKED: ${issue}`);
if (issues.length) process.exitCode = 1;
else console.log(`Publication metadata ready for tapirscan ${npm.version}`);
