# 用 kxed 直出 nsh 页面并水合

同一个 Rust 进程处理 HTTP、请求数据和首屏渲染。访问 `/notes/42` 可以在脚本启动前读手记、输入文字或跳转另一篇。启动后 Canvas 绘制海拔图，收藏按钮和笔记回显开始工作。示例的笔记和收藏只保存在当前页面。

## 运行示例

从仓库根目录执行。准备好 Node.js 22.3 以上版本、npm 和带 Web runtime 的 nsh 0.9.0。以下命令假定 `nsh` 直接指向安装目录下的可执行文件。使用 mise 时可先执行 `export NSH_BIN="$(mise where github:longbridge/nsh@0.9.0)/bin/nsh"`。分开安装的 runtime 可通过 `NSH_RUNTIME` 指向包含 `web/` 的目录。

```sh
builder=crates/plugins/src/nsh/ssr/build
demo=crates/kxed/examples/nsh-ssr
npm ci --prefix "$builder"
node "$builder/build.mjs" "$demo/app" target/nsh-site
cargo run --locked -p kxed --features nsh-ssr --example nsh-ssr
```

在浏览器打开 [第一篇手记](http://127.0.0.1:8080/notes/42)。示例默认从 `target/nsh-site` 加载，可用 `NSH_SSR_DIR` 覆盖。更换监听地址用 `KXED__SERVER__HTTP__BIND`。生产接入时将对外站点源显式传给 `NshSsr::load`，尤其是有反向代理时。

构建器将同一个应用分别编译成服务端源码和带水合支持的 Web 包。它使用临时的 nsh runtime 副本，保留原安装目录。运行示例只需要可执行文件和站点目录。不要把整个站点目录发布到静态服务器，只有 `web/` 可以公开。

## 接入现有应用

1. 在 [main.rs](main.rs) 的加载器里按路径和身份取数。返回 `NshPage`，其 JSON 对象会进入两端的 `host.params`。可从 [App.tsx](app/App.tsx) 看到正文、标题、输入框和 Canvas 怎样共用这些数据。
2. 用 nsh 的 `role="header"`、`accessibilityLevel`、`web={{ element: "p" }}`、`Link` 和 `Head` 表达页面语义。给需要保留的同级节点设置唯一稳定的 `testID`。服务端用参考视口算首屏，浏览器按实际字体和宽度重新计算。
3. 将只依赖单端环境的逻辑放进 `*.client.tsx` 或 `*.server.tsx`，在对应边界的子节点中引用。构建器从另一端删除该边界的子树，并将对应的单端模块替换为空模块。共享模块顶层代码仍会在两端执行。把 [类型声明](../../../plugins/src/nsh/ssr/build/kxed-nsh.d.ts) 加入应用的 `tsconfig.json`，参考[示例配置](app/tsconfig.json)。
4. 用构建器处理带 `nsh.json` 的独立应用目录。依赖放在应用内的 `node_modules`。工程外的相对导入、其他符号链接和自定义 Rust 入口不适用。初次渲染使用显式的 `host.params`，避免两端各请求一次。

```tsx
import { ClientOnly, ServerOnly } from "kxed/nsh";
import { Text, View } from "nsh";
import { Bookmarks } from "./Bookmarks.client";
import { Credit } from "./Credit.server";

function Footer() {
  return (
    <View>
      <ServerOnly id="credit"><Credit /></ServerOnly>
      <ClientOnly id="bookmark" fallback={<Text>启用客户端后可收藏路线</Text>}>
        <Bookmarks />
      </ClientOnly>
    </View>
  );
}
```

每个边界都需要稳定的页面内唯一 `id`。普通节点的 `testID` 避开 `kx:client:` 和 `kx:server:` 前缀。

- `ServerOnly` 的内容只在服务端执行。静态 HTML 会保留，链接可跳转。浏览器监测高度变化并反馈给 nsh，显式设置的高度优先。
- `ClientOnly` 先输出可选的 `fallback`，客户端第一个真实子节点插入时移除它。浏览器模块才能使用的依赖应放在对应的 `.client` 文件中。
- 直接从 `nsh` 导入的 `Canvas` 也可写在共享组件中。服务端保留尺寸和标识，浏览器执行 `draw`。给图表设置高度以预留空间。自定义图形组件若在初始化时访问浏览器接口，将整个组件放在 `ClientOnly` 内。

优先使用命名导入。构建器会检查最终服务端包，遇到仍引用原生 Canvas 的依赖、无法判断目标的动态索引或直接传递整个 nsh 命名空间时会报错。把相应逻辑移到 `.client.tsx` 并用 `ClientOnly` 包裹调用处。

## 验证

保留本地示例进程，从仓库根目录另开终端。第一条命令需要安装 ego-browser，结果目录包含原始响应、交互前后截图和 `results.json`。

```sh
ego-browser nodejs < crates/kxed/examples/nsh-ssr/verify.mjs
npm test --prefix crates/plugins/src/nsh/ssr/build
cargo test --locked -p kxed-plugins --features nsh-ssr --lib nsh::
```

验收脚本阻止首次启动，输入文字、选择文本后再加载原始入口。它检查相同节点、选区、绝对定位、Canvas 像素、宽屏重排、按钮切换、跨页跳转、缺失资源和 WASM 失败后的重试。详见[插件契约](../../../plugins/docs/NSH.md)。
