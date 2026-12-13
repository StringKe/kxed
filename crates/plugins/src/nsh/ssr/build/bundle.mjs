import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, renameSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, delimiter, dirname, extname, join, resolve, sep } from "node:path";
import { brotliCompressSync, gzipSync } from "node:zlib";
import { patchPage } from "./page.mjs";
import { transform, verifyServerBundle } from "./transform.mjs";

const here = import.meta.dirname;
const read = (file) => readFileSync(file, "utf8");
const excluded = new Set([".git", ".nsh", ".local", "node_modules", "target"]);
const alias = "kxed/nsh";

export function cli() {
  const binary = process.platform === "win32" ? "nsh.exe" : "nsh";
  const onPath = process.env.PATH.split(delimiter).map((dir) => join(dir, binary)).find(existsSync);
  const bin = realpathSync(process.env.NSH_BIN || onPath || binary);
  const version = execFileSync(bin, ["--version"], { encoding: "utf8" }).trim();
  if (!/^nsh 0\.9\.0(?:\s|$)/.test(version)) throw new Error("需要 nsh 0.9.0，当前为 " + version);
  const runtime = process.env.NSH_RUNTIME || resolve(dirname(bin), "../runtime");
  const web = join(runtime, "web");
  if (!existsSync(join(web, "nsh-browser.wasm"))) {
    throw new Error("未找到 Web 运行时。请安装 nsh 0.9.0 的 web 组件，并将 NSH_BIN 指向 bin/nsh");
  }
  return { bin, web };
}

export function prepare(app, root, out, server) {
  const src = join(root, server ? "quickjs" : "browser");
  cpSync(app, src, {
    recursive: true,
    filter(file) {
      if (file === app) return true;
      if (excluded.has(basename(file)) || basename(file).startsWith(".kx-nsh-") || file === out || file === root) return false;
      if (lstatSync(file).isSymbolicLink()) throw new Error("应用目录中不能有符号链接：" + file);
      return true;
    },
  });
  for (const file of readdirSync(src, { recursive: true })) {
    if (!/\.[cm]?[jt]sx?$/.test(file) || file.endsWith(".d.ts")) continue;
    const path = join(src, file);
    if (!lstatSync(path).isFile()) continue;
    const source = read(path);
    const result = transform(file, source, server);
    if (result !== source) writeFileSync(path, result);
  }
  const deps = join(app, "node_modules");
  if (existsSync(deps)) symlinkSync(deps, join(src, "node_modules"), "junction");

  const configPath = join(src, "nsh.json");
  const config = JSON.parse(read(configPath));
  if (config.root || config.rust) throw new Error("nsh 服务端构建需要 TSX 应用");
  const side = server ? "server.tsx" : "browser.tsx";
  const lib = join(src, "_kx_nsh");
  mkdirSync(lib);
  for (const file of [side, "shared.ts"]) cpSync(join(here, file), join(lib, file));
  config.resolve ??= {};
  config.resolve.alias ??= {};
  config.resolve.alias[alias] = "./_kx_nsh/" + side;
  if (server) {
    cpSync(join(here, "head.ts"), join(lib, "head.ts"));
    config.resolve.alias["kxed/nsh-head"] = "./_kx_nsh/head.ts";
  }
  config.web = { ...config.web, base: "/" };
  writeFileSync(configPath, JSON.stringify(config));
  return src;
}

function withServerImages(html, stage, images) {
  if (!existsSync(images)) return html;
  const script = /(<script type="application\/json" id="nsh-app">)([^<]+)(<\/script>)/;
  const match = html.match(script);
  if (!match) throw new Error("nsh Web 模板缺少应用清单");
  const manifest = JSON.parse(match[2]);
  let changed = false;
  for (const file of readdirSync(images, { recursive: true }).sort()) {
    const key = file.split(sep).join("/");
    if (Object.hasOwn(manifest.assets, key) || !/\.(?:png|jpe?g|gif|webp|svg|avif|bmp|heic)$/i.test(key)) continue;
    const path = join(images, file);
    if (!lstatSync(path).isFile()) continue;
    const bytes = readFileSync(path);
    const hash = createHash("sha256").update(bytes).digest("hex");
    const url = "/assets/kx." + hash + extname(file).toLowerCase();
    mkdirSync(join(stage, "web/assets"), { recursive: true });
    writeFileSync(join(stage, "web", url), bytes);
    manifest.assets[key] = url;
    changed = true;
  }
  if (!changed) return html;
  const data = JSON.stringify(manifest).replaceAll("<", "\\u003c");
  return html.replace(script, () => match[1] + data + match[3]);
}

function stamp(stage, bundle) {
  const index = join(stage, "web/index.html");
  const html = withServerImages(read(index), stage, join(bundle, "assets"));
  if (!html.includes("</head>")) throw new Error("nsh Web 模板缺少 </head>");
  const id = createHash("sha256").update(readFileSync(join(stage, "server/bundle.js")))
    .update("\0").update(html).digest("hex");
  const page = html.replace("</head>", '<meta name="kx-nsh-build" content="' + id + '">\n</head>');
  writeFileSync(index, page);
  writeFileSync(index + ".gz", gzipSync(page));
  writeFileSync(index + ".br", brotliCompressSync(page));
  writeFileSync(join(stage, "server/build-id"), id);
  return id;
}

function verifyDestination(out) {
  const stat = lstatSync(out, { throwIfNoEntry: false });
  if (!stat) return;
  if (stat.isDirectory()) {
    const files = readdirSync(out);
    if (files.length === 0 || (files.every(file => file === "server" || file === "web")
      && existsSync(join(out, "web/index.html")) && existsSync(join(out, "server/build-id"))
      && /^[a-f0-9]{64}$/.test(read(join(out, "server/build-id"))))) return;
  }
  throw new Error("拒绝覆盖非 nsh 构建目录：" + out);
}

function install(stage, out) {
  verifyDestination(out);
  if (!existsSync(out)) return renameSync(stage, out);
  const backup = join(dirname(stage), "previous");
  renameSync(out, backup);
  try {
    renameSync(stage, out);
  } catch (error) {
    renameSync(backup, out);
    throw error;
  }
  rmSync(backup, { recursive: true });
}

export function build(appDir, outDir, patchPlayer) {
  const app = realpathSync(appDir);
  const out = resolve(outDir);
  if (app === out || app.startsWith(out + sep)) throw new Error("输出目录不能包含应用");
  verifyDestination(out);
  const { bin, web } = cli();
  mkdirSync(dirname(out), { recursive: true });
  const workspace = mkdtempSync(join(dirname(out), ".kx-nsh-"));
  const root = mkdtempSync(join(tmpdir(), "kx-nsh-"));
  try {
    const stage = join(workspace, "new");
    const runtime = join(root, "runtime");
    cpSync(web, join(runtime, "web"), { recursive: true });
    const player = join(runtime, "web/nsh.js");
    writeFileSync(player, patchPlayer(read(player)));
    const page = join(runtime, "web/browser/page.js");
    writeFileSync(page, patchPage(read(page)));
    const run = (server, args) => {
      const cwd = prepare(app, root, out, server);
      execFileSync(bin, args, { cwd, stdio: "inherit", env: { ...process.env, NSH_RUNTIME: runtime } });
    };
    const bundle = join(root, "bundle");
    run(true, ["build", "--release", "--out", bundle]);
    verifyServerBundle(read(join(bundle, "bundle.js")));
    mkdirSync(join(stage, "server"), { recursive: true });
    cpSync(join(bundle, "bundle.js"), join(stage, "server/bundle.js"));
    const site = join(root, "site");
    run(false, ["package", "--target", "web", "--out", site]);
    const [dir] = readdirSync(site).filter((name) => existsSync(join(site, name, "index.html")));
    if (!dir) throw new Error("未生成 Web 页面");
    cpSync(join(site, dir), join(stage, "web"), { recursive: true });
    const id = stamp(stage, bundle);
    install(stage, out);
    return id;
  } finally {
    rmSync(root, { recursive: true, force: true });
    if (!existsSync(join(workspace, "previous"))) rmSync(workspace, { recursive: true, force: true });
  }
}
