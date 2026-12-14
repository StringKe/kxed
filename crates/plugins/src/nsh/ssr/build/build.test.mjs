import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import { brotliDecompressSync, gunzipSync } from "node:zlib";
import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { cli, prepare, withAppPage } from "./bundle.mjs";

const here = import.meta.dirname;
const app = join(here, "fixture");
const read = (path) => readFileSync(path, "utf8");

function scratch(t) {
  const path = mkdtempSync(join(tmpdir(), "nsh-test-"));
  t.after(() => rmSync(path, { recursive: true, force: true }));
  return path;
}

test("nsh 类型检查和两端的实际布局、Head 与 host 事件", (t) => {
  const { bin } = cli();
  execFileSync(bin, ["check", app, "--tsc", join(here, "node_modules/.bin/tsc")], { stdio: "inherit" });
  const root = scratch(t);
  for (const server of [true, false]) {
    const cwd = prepare(app, root, join(root, "out"), server);
    const path = join(cwd, "nsh.json");
    const host = server ? ["kx:draw", "kx:head"] : ["kx:draw"];
    writeFileSync(path, JSON.stringify({ ...JSON.parse(read(path)), capabilities: { host } }));
    execFileSync(bin, ["test", "--release", "--filter", server ? "server" : "browser"],
      { cwd, stdio: "inherit" });
  }
});

test("应用的 head 与 noscript 片段不能带模板切分标记", t => {
  const root = scratch(t);
  const page = '<html lang="en"><head><title>x</title></head><body><div id="app"></div><noscript>JS</noscript></body></html>';
  assert.equal(withAppPage(page, root), page, "没有片段时模板不变");
  for (const [name, bad] of [["kxed-head.html", "<title>x</title>"], ["kxed-noscript.html", "</noscript><script>"], ["kxed-head.html", '<div id="app">']]) {
    writeFileSync(join(root, name), bad);
    assert.throws(() => withAppPage(page, root), /不能包含/, name);
    rmSync(join(root, name));
  }
});

test("拒绝依赖包转导出的原生 Canvas 和不确定的动态命名空间访问", t => {
  const root = scratch(t);
  const copy = join(root, "app");
  const out = join(root, "out");
  mkdirSync(join(copy, "node_modules"), { recursive: true });
  cpSync(join(here, "invalid/App.tsx"), join(copy, "App.tsx"));
  const config = JSON.parse(read(join(app, "nsh.json")));
  config.resolve = { alias: { external: "./node_modules/extension.js" } };
  writeFileSync(join(copy, "nsh.json"), JSON.stringify(config));
  for (const name of ["reexport", "dynamic"]) {
    cpSync(join(here, "invalid", name + ".js"), join(copy, "node_modules/extension.js"));
    assert.throws(() => execFileSync(process.execPath, [join(here, "build.mjs"), copy, out], { stdio: "pipe" }),
      /bundle\.js:\d+:\d+ 无法排除原生 Canvas/);
    assert.ok(!existsSync(out));
  }
});

test("实际发布包、模块隔离、深链资源、稳定构建 ID 和失败回退", async (t) => {
  const { web } = cli();
  const original = read(join(web, "nsh.js"));
  const root = scratch(t);
  const copy = join(root, "app");
  cpSync(app, copy, { recursive: true });
  const out = join(copy, "dist");
  const compile = () => execFileSync(process.execPath, [join(here, "build.mjs"), copy, out], { stdio: "pipe" });
  compile();
  const id = read(join(out, "server/build-id"));
  const index = join(out, "web/index.html");
  const html = read(index);
  assert.match(id, /^[a-f0-9]{64}$/);
  assert.ok(html.includes('<meta name="kx-nsh-build" content="' + id + '">'));
  assert.equal(gunzipSync(readFileSync(index + ".gz")).toString(), html);
  assert.equal(brotliDecompressSync(readFileSync(index + ".br")).toString(), html);
  const manifest = JSON.parse(html.match(/id="nsh-app">([^<]+)<\/script>/)[1]);
  assert.equal(manifest.base, "/");
  const mark = manifest.assets["mark.svg"];
  assert.ok(mark?.startsWith("/assets/"), "服务端专用图片也要生成可公开访问的绝对路径");
  assert.equal(read(join(out, "web", mark)), read(join(copy, "mark.svg")));
  for (const path of [manifest.code, manifest.wasm, manifest.runtime]) {
    assert.ok(path.startsWith("/") && existsSync(join(out, "web", path)), path);
  }
  const server = read(join(out, "server/bundle.js"));
  const browser = read(join(out, "web", manifest.code));
  assert.match(server, /RunReportOnlyOnServer/);
  assert.doesNotMatch(server, /RunButtonOnlyInBrowser|RenderedByBrowser|fillRect|strokeRect/);
  assert.doesNotMatch(server, /kx:draw|UnpackedCanvasChild|IndexedCanvasChild/);
  assert.match(browser, /RunButtonOnlyInBrowser/);
  assert.doesNotMatch(browser, /RunReportOnlyOnServer|RenderedByServer|LoadingButton/);
  if (manifest.linked) assert.ok(manifest.nativeExports.nsh.includes("Canvas"));
  else assert.match(browser, /\bCanvas\b/);
  assert.match(browser, /strokeRect/);
  assert.match(browser, /fillRect/);
  assert.match(browser, /kx:draw/);
  assert.match(browser, /UnpackedCanvasChild/);
  assert.match(browser, /IndexedCanvasChild/);
  assert.ok(manifest.nativeExports["nsh/web"].includes("Head"));
  assert.equal(read(join(web, "nsh.js")), original);
  await t.test("发布后的 Head 保留首屏默认值，切换路径时恢复原生行为", async t => {
    writeFileSync(join(root, "package.json"), JSON.stringify({ type: "module" }));
    const dir = readdirSync(join(out, "web")).find(name => name.startsWith("browser."));
    const { createWebPage } = await import(pathToFileURL(join(out, "web", dir, "page.js")));
    GlobalRegistrator.register({ url: "https://example.org/notes/a?src=feed" });
    t.after(() => GlobalRegistrator.unregister());
    const release = [];
    const reactive = { effect: fn => fn(), untracked: fn => fn(), cleanup: fn => release.push(fn) };
    const player = {};
    const defaults = document.createElement("script");
    defaults.type = "application/json";
    defaults.id = "kx-nsh-defaults";
    defaults.textContent = JSON.stringify({
      title: "Article", description: "Summary", canonical: "https://example.org/notes/a", lang: "zh-CN",
    });
    document.head.append(defaults);
    const { Head } = createWebPage(reactive, player).exports;
    const descriptions = () => Array.from(document.querySelectorAll('meta[name="description"]'), m => m.content);
    const canonical = () => document.querySelector('link[rel="canonical"]')?.href;
    Head({ title: "A" });
    await Promise.resolve();
    assert.equal(document.title, "A");
    assert.deepEqual(descriptions(), ["Summary"]);
    assert.equal(canonical(), "https://example.org/notes/a");
    Head({ meta: [{ name: "description", content: "Custom" }] });
    await Promise.resolve();
    assert.deepEqual(descriptions(), ["Custom"]);
    player.pageUrl = "https://example.org/notes/b";
    release.pop()();
    await Promise.resolve();
    assert.deepEqual(descriptions(), []);
    assert.equal(canonical(), undefined);
    history.pushState(null, "", "/notes/b");
    player.pageUrl = null;
    Head({ title: "B" });
    await Promise.resolve();
    assert.equal(document.title, "B");
    assert.equal(canonical(), undefined);
    history.replaceState(null, "", "/notes/a");
    release.pop()();
    await Promise.resolve();
    assert.equal(canonical(), "https://example.org/notes/a");
    defaults.remove();
    createWebPage(reactive, player).exports.Head({ title: "Only" });
    await Promise.resolve();
    assert.equal(document.title, "Only");
    assert.equal(canonical(), undefined);
  });
  compile();
  assert.equal(read(join(out, "server/build-id")), id);
  writeFileSync(join(copy, "kxed-head.html"), '<link rel="stylesheet" href="/own.css">\n');
  writeFileSync(join(copy, "kxed-noscript.html"), "<style>.own{opacity:1}</style>");
  compile();
  const own = read(index);
  assert.notEqual(read(join(out, "server/build-id")), id, "应用片段计入构建 ID");
  assert.match(own, /<link rel="stylesheet" href="\/own.css">\n<meta name="kx-nsh-build"/);
  assert.match(own, /<noscript data-kx-nsh-keep><style>\.own\{opacity:1\}<\/style><\/noscript>/);
  rmSync(join(copy, "kxed-head.html"));
  rmSync(join(copy, "kxed-noscript.html"));
  compile();
  assert.equal(read(join(out, "server/build-id")), id);
  rmSync(join(copy, "App.tsx"));
  assert.throws(compile);
  assert.equal(read(index), html);
  assert.equal(read(join(out, "server/bundle.js")), server);
  assert.ok(!readdirSync(copy).some(name => name.startsWith(".kx-nsh-")));
  mkdirSync(join(out, "keep"));
  assert.throws(compile, /拒绝覆盖/);
  assert.ok(existsSync(join(out, "keep")));
});
