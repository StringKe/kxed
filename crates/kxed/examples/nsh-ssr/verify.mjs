const { default: assert } = await import("node:assert/strict");
const { mkdtemp, writeFile } = await import("node:fs/promises");
const { tmpdir } = await import("node:os");
const { join } = await import("node:path");
const base = globalThis.site ?? "http://127.0.0.1:8080";
const output = await mkdtemp(join(tmpdir(), "nsh-ssr-"));
console.log(output);
const task = await taskSpace("验证 nsh 水合与重排");
const page = task.page("p1");
const save = (name, value) => writeFile(join(output, name), value);
const capture = name => page.screenshot({ path: join(output, name + ".png") });
const block = urls => page.cdp("Network.setBlockedURLs", { urls });
const viewport = width => page.cdp("Emulation.setDeviceMetricsOverride", {
  width, height: 844, deviceScaleFactor: 1, mobile: false,
});

async function read() {
  return page.evaluate(() => {
    const input = document.querySelector("input");
    const canvas = document.querySelector("canvas");
    const box = input.getBoundingClientRect();
    return {
      title: document.title,
      canonical: document.querySelector("link[rel=canonical]")?.href,
      text: document.querySelector("#app").innerText,
      field: [box.x, box.y, box.width, box.height],
      value: input.value,
      selection: [input.selectionStart, input.selectionEnd],
      focused: document.activeElement === input,
      width: innerWidth,
      canvas: canvas?.getBoundingClientRect().width ?? 0,
      pixel: canvas && [...canvas.getContext("2d").getImageData(3, canvas.height - 2, 1, 1).data],
      hydrated: document.querySelector("[data-nsh-hydrated]") != null,
      adoptions: window.adoptions,
      positions: Object.fromEntries(["h1", "p", "input"].map(s =>
        [s, getComputedStyle(document.querySelector(s)).position])),
      reused: window.refs && Object.fromEntries(Object.entries(window.refs).map(([s, node]) =>
        [s, !!node && node === document.querySelector(s)])),
    };
  });
}

try {
  const url = base + "/notes/42?ref=share";
  const response = await fetch(url);
  const html = await response.text();
  await save("raw.html", html);
  await save("headers.json", JSON.stringify(Object.fromEntries(response.headers), null, 2));
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("cache-control"), "private, no-store");
  assert.match(html, /<h1 [^>]*><span [^>]*>沿着潮线走<\/span>/);
  assert.match(html, /<p [^>]*><span [^>]*>退潮后/);
  assert.match(html, /href="\/notes\/43"/);
  assert.doesNotMatch(html, /<canvas\b|data-testid="bookmark"|>收藏路线</);
  const statuses = {};
  for (const path of ["/notes/missing", "/server/bundle.js", "/missing.wasm"]) {
    const missing = await fetch(base + path);
    statuses[path] = missing.status;
    assert.equal(missing.status, 404);
  }

  await viewport(390);
  await page.cdp("Network.enable");
  await block(["*nsh-start*.js*"]);
  await page.goto(url);
  const before = await read();
  assert.match(before.text, /启用客户端后可收藏路线/);
  assert.equal(before.canvas, 0);
  assert.equal(before.hydrated, false);
  await capture("before");
  await page.fill('css:input[placeholder="记下沿途见闻"]', "海边散步");
  await page.evaluate(() => {
    const refs = ["#app > .nsh-root", "h1", "p", "input", '[data-testid="credit"]'];
    window.refs = Object.fromEntries(refs.map(s => [s, document.querySelector(s)]));
    window.refs.input.setSelectionRange(1, 3);
    window.adoptions = 0;
    document.addEventListener("nsh:hydrated", () => window.adoptions++);
  });
  const typed = await read();
  assert.ok(!typed.hydrated && typed.focused && Object.values(typed.reused).every(Boolean));
  assert.equal(typed.value, "海边散步");
  assert.deepEqual(typed.selection, [1, 3]);
  await capture("typed");
  await block([]);
  await page.evaluate(() => {
    const script = document.createElement("script");
    script.type = "module";
    script.src = document.querySelector("script[type=module]").src + "?resume";
    document.body.append(script);
  });
  await page.waitForFunction(() => window.adoptions && document.body.innerText.includes("海边散步"));
  await page.waitForFunction(() => document.querySelector("input").getBoundingClientRect().top >
    document.querySelector('[data-testid="next"]').getBoundingClientRect().bottom);
  const after = await read();
  await capture("after");
  assert.equal(after.adoptions, 1);
  assert.ok(after.focused && after.hydrated);
  assert.deepEqual(after.reused, typed.reused);
  assert.equal(after.value, typed.value);
  assert.deepEqual(after.selection, typed.selection);
  assert.equal(before.positions.p, "static");
  assert.equal(after.positions.p, "absolute");
  assert.deepEqual(after.pixel, [21, 153, 125, 255]);
  assert.equal(after.canonical, base + "/notes/42");
  assert.equal(after.title, before.title);
  assert.doesNotMatch(after.text, /启用客户端后可收藏路线/);
  assert.match(after.text, /收藏路线/);
  assert.ok(Math.abs(before.field[1] - after.field[1]) < 8);
  await page.click('role:button[name="收藏路线"]');
  await page.waitForFunction(() => document.body.innerText.includes("已收藏"));
  await viewport(1024);
  await page.waitForFunction(() => document.querySelector("canvas").getBoundingClientRect().width > 900);
  const wide = await read();
  await capture("wide");
  assert.equal(wide.canvas - after.canvas, wide.width - after.width);
  assert.deepEqual(wide.reused, typed.reused);
  assert.ok(wide.field[1] < after.field[1]);
  assert.match(wide.text, /已收藏/);
  assert.deepEqual(wide.pixel, after.pixel);
  assert.equal(wide.value, after.value);
  await page.click('role:button[name="已收藏"]');
  await page.waitForFunction(() => document.body.innerText.includes("收藏路线"));
  await viewport(390);
  await page.click("href:/notes/43");
  await page.waitForFunction(() => location.pathname === "/notes/43" && document.querySelector("[data-nsh-hydrated]"));
  const next = await read();
  await capture("next");
  assert.match(next.text, /山谷里的第一班车/);
  assert.doesNotMatch(next.text, /沿着潮线走|海边散步/);
  assert.equal(next.value, "");
  assert.equal(next.canonical, base + "/notes/43");

  await block(["*.wasm*"]);
  await page.goto(url);
  await page.waitForFunction(() => document.querySelector("#status.failed"));
  const failed = await read();
  await capture("failure");
  assert.ok(!failed.hydrated && failed.text.includes("沿着潮线走"));
  await block([]);
  await page.click('role:button[name="Reload"]');
  await page.waitForFunction(() => document.querySelector("[data-nsh-hydrated]"));
  await page.fill("css:input", "重试成功");
  await page.waitForFunction(() => document.body.innerText.includes("重试成功"));
  const recovered = await read();
  await capture("recovered");
  assert.ok(recovered.canvas && recovered.hydrated);
  await save("results.json", JSON.stringify({ statuses, before, typed, after, wide, next, failed, recovered }, null, 2));
  console.log("水合、输入、交互、重排、跨页和重试均通过");
} finally {
  await task.finish({ keep: [] });
}
