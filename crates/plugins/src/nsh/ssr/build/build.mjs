import { patchPlayer } from "../web/patch.mjs";
import { build } from "./bundle.mjs";

const [app, out, ...extra] = process.argv.slice(2);
if (!app || !out || extra.length) throw new Error("用法：node build.mjs <应用目录> <输出目录>");
const id = build(app, out, patchPlayer);
console.log("已生成 nsh 双端产物 " + id);
