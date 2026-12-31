# Livecell 前端分层与目录

使用 kxed 搭后台的人只写 Rust，不需要前后端分离。kxed 内部要分开：Rust 声明页面、数据和权限并输出 HTML 结构，前端负责样式和交互，用自己的工具链构建，Rust 只读构建产物。

本文说明边界、目录、样式规则和构建方式。没有做完的事见第 7 节。范围是 `crates/livecell`，以及写有界面类名的 `crates/plugins`。

每条决定标出依据：

- **已核实**：读过对应源码，或做过实验。
- **待验证**：方向可行，动手前要先做最小实验。
- **建议**：设计取舍，没有对错之分，可以改。

## 1. 结论

| 问题 | 决定 | 依据 |
| --- | --- | --- |
| HTML 由谁写 | Rust 用 `view!` 写结构 | 建议，理由见 3.1 |
| Alpine | 保留 | 已核实，见 3.2 |
| 源码放哪里 | 放在 `web/`，按组件分目录 | 建议 |
| 产物放哪里 | 放在 `assets/`，只有产物和第三方文件 | 已核实，见 6.1 |
| 脚本打包 | 独立脚本包，共 13 个 | 已核实，见 6.2 |
| 拆出共享模块 | 不拆 | 已核实，现有资源地址下会加载失败，见 6.2 |
| 应用自带的样式和脚本 | 用 `style!` 与 `script!` | 已核实，它们是公开接口 |
| 样式优先级 | 用 `@layer` 分层，层内靠「外观只写在归属文件」 | 已核实，见第 5 节 |
| 样式语言 | 原生 CSS 加原生嵌套，不引入 SCSS | 建议 |
| 岛屿 `JsIsland` | 只用于图表这类展示组件 | 已核实，见 3.3 |
| 类名 | 保留 `kxed-` 类名。菜单的名单由 Rust 定义并生成给前端，其余组件怎么核对待仓库所有者确认 | 已用菜单验证，见 3.4 |

## 2. 背景

Rust 通过四种机制使用前端：

1. **资源**：`style!` 与 `script!` 在编译期把文件嵌进程序，并登记到资源表。浏览器按 `assets/<内容哈希>/<路径>` 取文件，哈希由每个文件自己的内容算出。
2. **结构**：`view!` 输出 HTML，类名写在模板里。
3. **交互**：渲染 HTML 时一并写出 Alpine 指令。
4. **更新**：数据变化后，Rust 计算 HTML 差异，浏览器按补丁更新页面。

目录和分层要解决四件事：源码与产物分开放，一个功能的脚本、样式和测试在同一处，一个类的外观只在一处写，前端代码不写在 Rust 里。

## 3. 边界

```mermaid
flowchart LR
  subgraph R[Rust]
    A[页面声明与数据] --> B[渲染 HTML 结构]
    B --> C[加载资源]
  end
  subgraph F[前端 web]
    D[组件样式与交互] --> E[构建到 assets]
  end
  K[契约：类名、部件、尺寸]
  K --- B
  K --- D
  E --> C
```

| 归属 | 负责 | 不写 |
| --- | --- | --- |
| Rust | 数据、权限、校验、页面由哪些组件组成、HTML 结构 | 固定外观的样式、整段脚本、带赋值的表达式 |
| 前端 | 外观、动画、键盘、焦点、浮层 | 业务规则、权限判断 |

### 3.1 为什么结构留在 Rust

| 方案 | 好处 | 代价 |
| --- | --- | --- |
| Rust 写结构（采用） | 首屏直接输出内容，数据和权限判断留在服务端，局部更新机制不变 | 改组件结构仍要改 Rust |
| 前端写模板，Rust 编译期读入 | HTML、CSS、TypeScript 在同一目录 | 循环和条件要用模板语法重写，类型检查和编辑器支持要自建 |
| Rust 只给数据，前端渲染 | 分得最彻底，可直接用前端组件库 | 界面层重写，首屏要另做服务端渲染，下游自定义页面也要重写 |

### 3.2 Alpine 表达式怎么分

保留 Alpine：显隐、过渡、状态联动、组件的创建与销毁由它承担，`alpine(...)` 又是公开接口。内置组件的赋值、状态对象与带数据的表达式都写在 TypeScript 里。

| 写法 | 写在哪里 |
| --- | --- |
| 只调一个方法，如 `close()` | Rust |
| 标记类，如 `x-ref`、`x-cloak` | Rust |
| 只读状态，如 `x-show="open"` | Rust |
| 挂载组件 | Rust |
| 条件或组合 | 只读的写在 Rust，如 `open ? 'true' : 'false'`；会触发动作的写在 TypeScript |
| 运行时拼接或变量 | 只读值与方法调用写在 Rust，经 `Directive::directive` 写入，见下文 |
| 赋值，如 `open = !open` | TypeScript |
| 自定义状态对象 | TypeScript |

**由使用者条件编译出来的表达式。** `visible_when` 的条件树由 `crates/livecell/src/sdui/schema/condition/mod.rs` 写成 JSON 放进 `data-kxed-when`，浏览器用 `$when` 求值，实现在 `crates/livecell/web/src/runtime/behavior/condition.ts`。两侧的真值规则由同一份样例 `crates/livecell/web/tests/fixtures/condition-cases.json` 锁定，Rust 与前端各跑一遍。JSON 的 `1.0` 到浏览器里就是 `1`，两边要一致只能让服务端按数值比较，所以期望值是数字时比数值。

**带数据的过滤表达式。** 选择器与勾选列表的过滤由 `matches($el)` 完成，检索文字写在选项的 `data-*` 上。

**读 `data-*` 的方法要自己触发重算。** 服务端给选项改名，或原地切换界面语言时，表达式文本不变，Alpine 不会重算，画面停在旧文字。组件用 `watchAttributes` 监听这些属性，属性变化时推高一个版本号。

**赋值写进方法时注意 `this`。** 嵌套组件的同名状态会遮住外层组件，`open = !open` 换成方法调用不总是等价。组件要在 `init` 里记下自己的 `this`。正文可以放任意内容的组件，方法名带上组件名，例如 `toggleSpoiler()`，否则会遮住外层组件的同名方法。

**防止倒退靠源码检查。** 渲染后的 HTML 分不出表达式来自内置组件还是使用者，所以 `csp_subset.rs` 查不了。内置组件把算出来的指令值交给 `crates/livecell/src/sdui/directive.rs` 的 `Directive::directive`，它在 debug 构建里拒绝赋值。`cargo xtask code-shape` 的 `frontend_inline.rs` 拦下绕过它的写法、固定外观的内联样式和内联脚本。

检查没有拦下的存量写法逐处列在基线里，只减不增。它们是内联样式和没有走这个入口的指令，都不含赋值。写法与检查范围见[Rust 里的前端代码检查](../../crates/livecell/docs/SDUI-DESIGN.md#rust-里的前端代码检查)。

### 3.3 重交互组件

| 组件 | 做法 |
| --- | --- |
| 图表、热力图 | `JsIsland` 或独立驱动，源码在 `web/` |
| 富文本 | 服务端渲染字段外壳，前端挂载编辑器，用隐藏输入框提交内容 |
| 代码编辑器 | 服务端渲染 `<textarea>`，前端只在上面加颜色 |

富文本和代码编辑器不改成岛屿。`JsIsland` 没有字段名、取值、校验和只读状态，改过去会丢掉表单提交、草稿和首屏内容。

岛屿的状态由运行时统一处理：

- **加载中。** 驱动挂载前，样式按「空的挂载位、还没有就绪标记」画占位，服务端不多输出节点。
- **失败。** 找不到驱动、参数解析失败、挂载或更新抛错时，岛屿位置显示错误提示并派发 `livecell:error`。提示文字由 Rust 按页面语言写在根节点上。驱动异步失败时调用 `ctx.fail(error)`。
- **驱动缺失的判定。** 页面加载完再等 1 秒仍没有注册才算缺失，之后注册的驱动会撤掉错误并挂载。
- **参数类型。** 图表与热力图的参数写成 `KxedChartPayload`、`KxedHeatmapPayload`，与 Rust 的字段靠人工对照。
- **参数变化**时调用 `update` 而不重新挂载。

图表与仪表盘的外层是 `role="img"` 与 `role="meter"`，读屏可能不朗读里面的错误提示。

### 3.4 契约

目标是 Rust 定义类名、部件和尺寸，生成 TypeScript 常量，前端写错时类型检查失败。

现在没有可以直接生成的来源：约 380 个类名常量没有可遍历的清单，其余是散落的字面量和拼接；组件参数用 `format!` 或 `json!` 拼出，没有结构体。类型检查管不到 CSS 文件里的类名，要另写检查核对。

菜单已经走通整条流程：

| 环节 | 位置 |
| --- | --- |
| 名单：15 个类名、3 个部件名、5 个尺寸 | `crates/livecell/src/sdui/menu/contract.rs`，只在测试时编译 |
| 名单与渲染输出一致，生成文件没有过期 | `crates/livecell/src/sdui/menu/tests/contract.rs`，用环境变量改成写回模式即重新生成 |
| 生成的常量与联合类型 | `crates/livecell/web/src/components/menu/contract.ts` |
| `menu.css` 的类名与尺寸在名单里，名单里的类名都有样式 | `cargo xtask code-shape` 的 `css_contract.rs` |

验证得到四个事实：

- **Rust 模板里的类名换不成常量。** `view!` 会给取值是表达式的属性补槽位标记并重排槽位号，渲染输出因此改变。名单只能另写一份，由用例核对，做不到渲染代码直接引用名单。
- **受益的引用很少。** 菜单自己的脚本不用任何类名，引用菜单类名的 3 处都在别的组件里。全部前端代码的 238 处类名选择器里，94 处引用别的目录的类名，与「组件之间默认不互相引用」冲突。
- **写错字符串仍然拦不住。** 只有引用常量或标了类型的地方受类型检查保护。
- **推广代价高。** 约 60 个组件目录各要一份名单和一个用到全部部件的渲染样例，估计手写 2500 到 4000 行。

据此的建议是不推广到全部组件，改为在 `code-shape` 里加一条扫描：样式与 TypeScript 引用的 `kxed-` 类名，在 Rust、TypeScript 或手写脚本里都要有写入方，拼接出来的类名登记例外。估计 100 到 150 行加用例，不用改现有组件。试跑已找出 7 个样式类名和 2 个 TypeScript 选择器没有写入方，下游应用是否在用没有核对。采用扫描时，菜单这一份名单应撤掉，免得留一个特例。

验证结果如上，推广方式待仓库所有者确认。

类名不改名。Rust 测试大量引用类名，下游应用也直接使用了一部分。

## 4. 目录

```text
crates/livecell/
  src/                          Rust
  web/                          前端源码
    package.json  vite.config.ts
    tsconfig.json                 只指向下面两份：源码一份，测试一份
    tsconfig.src.json  tsconfig.test.json
    build/                        打包入口清单，复制样式与第三方文件的脚本
    lint/                         自写的 Oxlint 规则
    src/
      foundation/               设计变量、动效、重置、配色
      runtime/
        protocol/ transport/ session/ dom/
        behavior/               Alpine 注册与公共方法
        island/                 岛屿的挂载接口
        ui/                     运行时自己要用的最小界面：通知、对话框、关闭键、骨架屏
      components/
        button/ field/ input/ select/ upload/ menu/ modal/ tabs/ table/
        rich-text/ code-editor/ chart/
      patterns/                 筛选栏、批量操作条、资源表单、资源页、版本历史、后台外观层
      shell/                    面板、侧栏、顶栏、应用切换、账户页、通行密钥
      sdk/                      给外部页面使用的客户端
      entries/                  13 个打包入口与脚本包声明
      scripts/                  不打包、原样复制的手写脚本：时区 cookie
      static/                   原样复制的图标
    tests/                      跨组件与通用测试
      support/                  浏览器启动、页面夹具等公共代码
      fixtures/                 Rust 导出的 HTML 样本，两侧共读的条件样例
      integration/              断线恢复、站内跳转、多个组件配合
      e2e/                      启动真实服务的整页测试
  assets/                       只有产物和第三方文件，不手改
    vendor/
  tests/  docs/
```

组件只列代表，没有全部展开。一个组件目录的内容：

```text
components/menu/
  menu.css        样式
  menu.ts         Alpine 组件与事件处理
  index.ts        对外入口
  __tests__/
    menu.test.ts
```

没有交互的组件不建 `.ts` 实现文件，目录里只有样式。

样式文件名在 `web/src/` 里不能重复：构建时递归收集全部 `.css`，按文件名平铺复制到 `assets/`，重名会让构建失败。

测试按归属放：只涉及一个组件或一个模块的放在它自己的 `__tests__/`，跨组件的和公共代码放 `web/tests/`。`runtime`、`patterns`、`shell` 下的模块同样适用。

### 4.1 归类

- 单个控件放 `components`，几个控件的固定组合放 `patterns`，只有后台外壳使用的放 `shell`。
- 一个类的基础样式只写在它所属的组件目录。其他组件要调整时，改它提供的 CSS 变量。
- 不新建跨组件的补丁样式文件。后台页面的整体排版，以及只在后台页面成立的组件修饰，集中在 `crates/livecell/web/src/shell/admin/admin.css`；与单个组件绑定的，写进组件自己的样式文件，另开一个 `@layer shell` 块。唯一的例外是后台外观层 `patterns/admin-surface/`：灰底区块、表格与指标卡的后台样式跨多个组件，按区块、表格、指标卡分三个文件，基础组件保持默认外观，见[后台外观层](../../crates/livecell/docs/SDUI-DESIGN.md#后台外观层)。
- 同一功能的 Alpine 组件和插件放进同一个目录，例如菜单、页签和上传，不强求合并成一种写法。

### 4.2 依赖方向

`entries` -> `shell` -> `patterns` -> `components` -> `runtime`、`foundation`。`sdk` 只依赖 `runtime`。

组件之间默认不互相引用。确实建立在另一个组件上的，登记到例外清单并写明原因。清单里不再使用的条目也会报错，防止只增不减。现有两条例外：富文本贴图用上传组件的文件校验，表格单元格复制用复制组件的剪贴板写入。

规则都写在 `crates/livecell/web/vite.config.ts` 的 `lint` 段，违反时 `vp check` 失败：

| 拦下的写法 | 由谁报错 |
| --- | --- |
| 引用上层，如运行时引用组件 | `no-restricted-imports`，按目录各写一条 |
| 引用没有登记的兄弟组件 | `no-restricted-imports`，例外登记在 `COMPONENT_DEPS` |
| 登记了却没有用到的例外 | 自写规则 `crates/livecell/web/lint/layers.ts` |
| 跨目录写 `../` | `no-restricted-imports` |
| 绕过 `index.ts` | 类型检查，别名解析不到文件 |
| 循环引用，包括只由类型构成的 | `import/no-cycle`，设 `ignoreTypes: false` |
| 用 `import('...')` 取类型来绕开上面几条 | `typescript/consistent-type-imports` |

改这组规则后，用故意写错的样例确认会报错，并注意两点：

- 后一条 `overrides` 会整个替换前一条里的同名规则，不会合并。每个文件只受命中的最后一条约束，所以例外条目要把上层限制再写一遍。
- 例外按文件路径登记。文件改名或删除后，旧登记不会报错，要一并改掉。

运行时不引用组件的代码，靠下面的做法拿到需要的信息：

| 运行时需要 | 做法 |
| --- | --- |
| 判断组件属于哪个脚本包，以便补装 | 声明写在 `crates/livecell/web/src/entries/component-bundles.ts`，由运行时入口经 `bootstrap()` 传入，编进 `runtime.js`。要处理的正是脚本包加载失败，失败的脚本没有机会声明自己 |
| 打开的弹窗是哪一层、背景停用谁 | 浮层打开时进入两个脚本包共用的弹窗栈，栈停用最上层以外的内容。`runtime.js` 与 `kxed-sdui-components.js` 各带一份模块，存在模块变量里时另一个包看不到 |
| 什么时候锁定背景滚动 | 不经过脚本。浮层在根上写 `data-kxed-open`，`actions.css` 用 `:root:has(...)` 判断 |
| 哪些元素要留在浏览器顶层 | 定位脚本打开锚点浮层时写 `popover="manual"` 与 `data-kxed-floating`，通知栈有内容时同样处理，收起后移除。页面更新移动节点会让浏览器关掉它们，更新结束时按文档顺序补开，见 `crates/livecell/web/src/runtime/dom/top-layer.ts` |
| 通知退场动画 | 代码放在 `runtime/ui`，运行时与组件都从那里引用 |
| SSE 的类型和重试逻辑 | 放在 `runtime/transport`，`sdk` 从那里转出 |

下列文件仍按类名识别组件。lint 只看导入，拦不住字符串：

| 目录 | 文件 | 识别的对象 |
| --- | --- | --- |
| `runtime/behavior` | `floating.ts` | 提示箭头、选择框、树选择、取色器、时间面板、级联、面板顶栏 |
| `runtime/behavior` | `affordances.ts` | 账户表单、面板顶栏、面板标题 |
| `runtime/behavior` | `alpine.ts` | 字段说明 |
| `runtime/session` | `nav-preview.ts` | 侧栏项、顶部导航、页签条 |
| `runtime/session` | `form-draft.ts`、`form-draft-select.ts`、`field-store.ts` | 选择框、树选择、日期等选择面板、弹窗、抽屉、选项与表格的搜索框 |
| `runtime/session` | `client-validation.ts` | `Repeater`、`Builder`、禁用的折叠面板 |
| `runtime/session` | `model-input.ts` | 开关 |
| `runtime/session` | `connection-marks.ts` | `Alert` |
| `runtime/session`、`runtime/dom` | `page-restore.ts`、`patch-guards.ts` | 表格列设置、表格筛选 |
| `runtime/dom` | `optimistic-dom.ts` | 选择框勾号 |

通知、关闭键与跳转骨架的类归 `runtime/ui`，运行时使用它们不算例外。

#### 导入别名

跨目录导入用 Node.js 的 subpath imports，即 `package.json` 的 `imports` 字段，别名以 `#` 开头：

| 别名 | 指向 |
| --- | --- |
| `#foundation/*`、`#runtime/*` | 具体文件，如 `#runtime/dom/node` 指向 `src/runtime/dom/node.ts` |
| `#components/*`、`#patterns/*`、`#shell/*` | 该目录的 `index.ts`，写不出绕过入口的路径 |
| `#sdk` | `src/sdk/index.ts` |
| `#tests/*` | `tests/support/` 下的测试公共代码 |

写法约定：

- 同一目录写 `./x`，跨目录写 `#` 别名，`src` 里不写 `../`。
- `__tests__/` 引用被测目录时写 `../x`，出了被测目录写别名。
- `entries` 没有别名，只有测试可以引用它，写相对路径。
- 字符串路径不能用别名。测试读样式和产物时从 `crates/livecell/web/tests/support/paths.ts` 取绝对路径；交给 `bundle()` 的入口写相对 `web/` 的路径。

TypeScript、`vp pack`、Vitest 和 Oxlint 都直接识别这个字段，不用在别处重复配置。VS Code 默认设置下，自动导入跨目录补成 `#` 别名，同目录补成 `./x`。

配置上有三个选择：

- **打包必须开 `failOnWarn`。** 别名拼错时，打包器默认只警告，并把它当成外部依赖打出坏包。
- **一个别名只映射一个目标，不写数组。** TypeScript 会依次尝试数组里的每一项；Node.js 只取第一个格式合法的目标，文件不存在也不看下一项。结果是类型检查通过，运行时却找不到模块。
- **不用 `tsconfig.json` 的 `paths`。** Vitest 默认不读 `paths`，同一份映射要在三处以上重复配置。

### 4.3 类与函数

需要长期持有状态、连接或定时器的逻辑用 class，例如传输、会话、命令队列、弹窗栈和编辑器封装。没有状态的处理用普通函数。

Alpine 组件单独对待，因为 Alpine 用代理包住组件对象。使用 Alpine CSP 版时，各种写法的结果如下：

| 写法 | 结果 |
| --- | --- |
| class 加普通方法和 getter | 正常，`init`、`destroy`、`$el` 和嵌套组件都可用 |
| 普通方法里访问 `#私有字段` | 报错，方法不能执行 |
| 用箭头函数字段定义方法 | 不报错，但界面不更新 |
| 组件用工厂函数，内部持有一个带 `#私有字段` 的 class | 正常 |

组件默认写成工厂函数，内部状态放在闭包变量里，`init` 里用 `self = this` 记下 Alpine 的响应式对象，后续都经 `self` 读写。成块的独立逻辑，如富文本的编辑面与图片清单，写成带 `#` 私有成员的 class，由工厂函数持有，用回调对象与外面联系。

下面是菜单组件的骨架，完整实现见 `crates/livecell/web/src/components/menu/menu.ts`：

```ts
export function menu(options: MenuOptions = {}) {
  const trigger = options.trigger ?? 'trigger'
  const panel = options.panel ?? 'panel'
  let self: ReturnType<typeof menu> & AlpineMagics
  let floating: FloatingHandle | null = null

  return component({
    open: false,
    init() {
      self = this
      self.$watch('open', (value) => {
        floating?.stop()
        floating = value ? attachFloating(self.$refs[trigger] ?? self.$el, self.$refs[panel], { gap: 8 }) : null
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
    },
    toggle() {
      self.open = !self.open
    },
  })
}
```

`self` 必须在 `init` 里取自 `this`，那时它才是 Alpine 的响应式对象。

组件的状态类型由 `component()`（`#runtime/behavior/alpine`）从返回对象推断，不另写接口。

- 方法的参数类型写在方法上，返回类型不写。组件对象里读 `this` 上字段的 getter 要写返回类型：不写时它的 `this` 会变成 `any`，写错字段名也不报错。不读 `this` 字段的 getter 和类里的 getter 照「返回类型」一条，推断得出就不写。
- 初值推得太窄时，`null` 和 `[]` 用断言写宽，例如 `null as Element | null`、`[] as OpenedTab[]`；`{}` 先在函数体里声明成带类型的 `const`，再放进对象。
- 逻辑多到能单独命名、不需要读 Alpine 状态时才拆成 class。
- `init` 建立的监听和定时器由 `destroy` 全部撤销。监听统一用 `AbortController` 的 `signal`，不成对写移除。只在一段操作期间挂上、随后摘下的才写 `removeEventListener`，例如列宽拖拽、面板打开时的窗口尺寸监听、有未保存输入时的 `beforeunload`。
- class 用组合，不用继承搭组件层级。错误类型继承 `Error` 除外。

#### 交给页面的实例

Alpine 代理的不只是组件对象。页面把 `$kxed` 或 `window.Kxed` 给出的实例存进 `x-data`，Alpine 同样会代理它，经代理调用的方法访问不到 `#` 私有成员。这类实例要让 Alpine 跳过，按能不能加字段选一种做法：

| 做法 | 用在 | 原因 |
| --- | --- | --- |
| 构造函数末尾 `Object.freeze(this)` | `$kxed`、`$kxed.request`、`$kxed.fields` | 没有公开的可写字段，默认用这种 |
| 构造函数末尾 `Object.preventExtensions(this)` | `window.Kxed.viewPatcher` 返回的补丁器 | 已有字段仍可写，只是不能再加新字段 |
| 在原型上定义 `__v_skip` | `window.Kxed.clients` 里的客户端、注册表和 `SseParser` | 页面会继承这些类再给实例加字段，前两种会让加字段报错 |

- 跳过代理之后，Alpine 不再追踪实例内部的变化。界面要跟着变时，用它公开的订阅，例如客户端的 `onState`。
- 只在运行时内部持有的类直接写 `#`，不加标记。
- 新增一个会交给页面的类时，补一条浏览器用例：把实例存进 `x-data`，再经组件状态调用它的方法。

### 4.4 代码写法

下表的规则违反时 `vp check` 失败。lint 规则写在 `crates/livecell/web/vite.config.ts`，自写的两条在 `crates/livecell/web/lint/classes.ts`，编译选项在 `crates/livecell/web/tsconfig.src.json`，测试继承同一套严格选项。`build/` 与 `lint/` 各有一份 `tsconfig.json`，Node 的类型只在那两处和测试里可用，不进浏览器源码。`denyWarnings` 已打开，没有列在这里的 lint 警告同样会让检查失败。

| 规则 | 由谁检查 |
| --- | --- |
| 私有成员用 `#name`，不用 TypeScript 的 `private` | 自写规则 `classes/no-private-keyword` |
| 不写 `public` | Oxlint，`explicit-member-accessibility` |
| 不用构造参数属性 | Oxlint，`parameter-properties` |
| 类成员按字段、构造函数、方法排列，同类里私有在前、公开在后，`static` 优先 | 自写规则 `classes/member-order`，可自动修复 |
| 覆写成员写 `override` | 编译选项 `noImplicitOverride` |
| 纯类型导入写 `import type`，同一模块只写一条导入 | Oxlint，`consistent-type-imports` 与 `import/no-duplicates` |
| 空值默认用 `??`，取值链用 `?.` | Oxlint，`prefer-nullish-coalescing` 与 `prefer-optional-chain` |
| 原型方法不直接当值传出，测试也适用 | Oxlint，`unbound-method` |
| 不等待的 Promise 写 `void` | Oxlint，`no-floating-promises` |
| 文件名用 kebab-case | Oxlint，`filename-case` |
| 没有未使用的变量与参数，分支都有返回 | 编译选项 `noUnusedLocals`、`noUnusedParameters`、`noImplicitReturns` |
| 纯类型的导入与导出带 `type` | 编译选项 `verbatimModuleSyntax` |
| 对象类型写 `interface` | Oxlint，`consistent-type-definitions` |
| 不写多余的类型断言、泛型实参和原始类型标注 | Oxlint，`no-unnecessary-type-assertion`、`no-unnecessary-type-arguments`、`no-inferrable-types` |
| 构造后不再赋值的私有字段写 `readonly` | Oxlint，`prefer-readonly` |
| 重载签名相邻，getter 与 setter 成对，不重复导出，不用 `Function` 类型 | Oxlint，`adjacent-overload-signatures`、`grouped-accessor-pairs`、`import/export`、`no-unsafe-function-type` |
| 判断是否包含用 `includes`；能用逻辑赋值、`??`、`\|\|`、`**`、剩余参数和展开语法的地方不写长写法，不用 `Array` 构造函数 | Oxlint，`prefer-includes`、`logical-assignment-operators`、`no-unneeded-ternary`、`prefer-logical-operator-over-ternary`、`prefer-exponentiation-operator`、`prefer-rest-params`、`prefer-spread`、`no-array-constructor` |

传给 `String()` 的 `unknown` 值要先断言成 `string | number | boolean` 这类原始类型，否则 `no-base-to-string` 报错；这两种断言写法登记在 `no-unnecessary-type-assertion` 的 `typesToIgnore`。

`??` 只在左边是 `null` 或 `undefined` 时取后备值。左边可能是空串、0 或 `false`，而且也要取后备值时保留 `||`，例如空的 `data-*` 属性按没写处理。这些文件登记在 `vite.config.ts` 的 `FALSY_FALLBACK`，按原因分组，登记后整份文件不查这一条。

工具查不出来、靠评审的约定：

- **函数**：模块顶层的多语句函数用 `function` 声明；单个表达式和函数体内的局部函数用箭头函数，定义在第一次调用之前。需要自己的 `this`、重载、生成器或 `asserts` 返回类型时在任何位置都用 `function`。不写 `const f = function () {}`。
- **类里的函数**：默认写原型方法；只有要当值传出去的，如监听器和交给 Alpine 的方法，才写箭头字段。不读实例状态的计算写成 `static` 或模块函数。
- **导出**：在声明处导出，不在文件末尾汇总。
- **返回类型**：推断结果与手写一致时不写，导出与否都一样。类型谓词、`asserts`、递归函数、`never`，以及去掉后类型会变宽的（字面量联合、元组）要写。导出函数与公开方法的具名类型去掉后会展开成匿名类型的也写，例如 `Unsubscribe`、`KxedDispose`、`KxedThemeMode`，这样悬停和报错里仍显示类型名。
- **其他类型标注**：有初始值的变量、字段、默认参数和能从上下文推出的回调参数不标类型；DOM 查询的泛型实参照写，例如 `querySelector<HTMLElement>`。可选参数写 `x?: T`，不写 `x: T | undefined`。
- **判空**：同时判断 `null` 与 `undefined` 写 `x == null`、`x != null`。
- **Node 脚本**：`build/` 下的脚本写 `import path from 'node:path'`，目录取 `import.meta.dirname`，读写文件放进 `main()`，末尾写 `if (import.meta.main) main()`。
- **豁免**：不在源码里写关闭检查的注释。必须豁免时登记到 `vite.config.ts`，按文件列出规则和原因。

`noUncheckedIndexedAccess` 与 `exactOptionalPropertyTypes` 没有打开。前者要改的地方多，是否开启单独决定。

### 4.5 测试写法

- 测试接口从 `vite-plus/test` 显式导入。用例写 `it`，分组写 `describe`；只测一个主题的文件平铺，不为一条用例套 `describe`。
- 标题与失败说明用简体中文，写成「什么情况下怎样」的陈述句，例如「菜单打开时按 Tab 关闭菜单，并从触发键继续」，句尾不加句号；同一文件里标题不重复。组件名、属性名、事件名与按键保持英文，`describe` 可以只写符号名。
- 断言用 `expect`：原始值与同一引用用 `toBe`，对象与数组用 `toStrictEqual`，不用更松的 `toEqual`。失败时看不出原因的，把说明写在 `expect` 的第二个参数。
- `toStrictEqual` 比元素是对象的 `Set` 或 `Map` 时分不清字段缺失与值为 `undefined`，要展开成数组、排好序再比。
- 等 Promise 失败写 `await expect(promise).rejects.toThrow(/原因/)`；先存成变量的，最后也要 `await`。
- 每条用例至少有一处 `expect`，或调用一个断言辅助函数。只靠等待判断成败的，把最后一个等待写成 `await expect(page.waitForFunction(ready)).resolves.not.toThrow()`。
- 断言辅助函数以 `expect` 开头，例如 `crates/livecell/web/tests/support/real-browser.ts` 的 `expectReached`。用例外壳、准备数据和取数的函数不加这个前缀，例如 `within`、`measure`。
- 单个组件的用例断言可见结果：DOM、角色与名称、焦点、发出的请求。不断言内部状态，不监视私有方法，也不读取源码文本下断言。
- 只有依赖真实布局、焦点或指针的才写成浏览器用例，文件名用 `*.browser.test.ts`。不依赖布局与焦点的逻辑用普通用例测试。
- 菜单、页签、下拉、弹窗这类组件的键盘用例按 WAI-ARIA 的键盘约定写。
- 等待真实条件，不用固定时长。只有断言「某事不发生」时例外，并写明时长依据。这一条没有检查，靠评审。
- 修缺陷时补回归用例，遵守仓库的测试约定。

测试与测试公共代码都是 TypeScript，4.4 节的写法同样适用。类型上另有几条：

- 不写 `any`、非空断言 `!`、`@ts-ignore` 与 `@ts-nocheck`，由 lint 检查；也不写 `as unknown as X`，靠评审。`@ts-expect-error` 只用在故意传错类型来测运行时校验的那一行，后面写明原因。
- 取必有的值用辅助函数，取不到就报出缺的是什么：测试代码里用 `#tests/defined` 的 `defined(value, '说明')`，页面回调里用 `window.element<T>(selector)` 与 `window.defined(value, '说明')`。页面回调在浏览器里执行，用不到测试文件的导入。
- `openPage` 与端到端的 `open` 已经装好页面辅助；自己调用 `browser.newContext()` 的，在打开页面之前调用 `installPageHelpers(context)`。
- 替身字段齐全时直接标类型。只实现一部分的用 `#tests/fake` 的 `fake<T>({...})`，它核对字段名、基本类型的值和方法字段是不是函数，不核对嵌套对象与方法签名。替换全局对象用 `vi.stubGlobal`，`vi.fn` 写类型参数。
- `postDataJSON()`、`JSON.parse()`、`toJSON()` 返回 `any`，取字段之前先标类型，例如 `const message: WireMessage = request.postDataJSON()`。
- 用例挂在页面 `window` 上的变量，在本文件里写 `type ProbeWindow = typeof window & {...}`，不写进全局声明，否则各文件会互相冲突。

## 5. 样式

### 5.1 规则

```css
@layer foundation, components, patterns, shell;

@layer components {
  .kxed-field {
    display: grid;

    & > .kxed-label {
      margin-block-end: var(--kxed-space-1);
    }
  }
}
```

- **每个单独下发的样式文件都以同一条层顺序声明开头。** 组件样式按需加载，先到的文件会决定层的顺序。
- **状态样式跟着组件走。** 导航加载态放进导航组件，不留在 `motion.css`。
- **层内仍受加载顺序影响。** 同一层里权重相同的规则，后加载的生效，而组件样式的加载顺序随页面变化。`tab-groups.css`、`layouts.css`、`buttons.css`、`slots.css` 的注释都写明依赖先后。靠约定消除：外观只写在归属文件，外层只写定位、尺寸与变量。没有检查，评审时核对。
- **给外部调整用的组件变量，默认值写在读取处。** 写成 `var(--kxed-x, 默认值)`，不在组件自己的类上声明。元素自身的声明总是压过继承来的值，声明在组件类上会让应用在外层容器的覆盖失效。尺寸档位这类内部变量不受此限。
- **不新增 `!important`，也不新增带标签名的类选择器**，如 `div.kxed-x`。现有的用来提高优先级，或区分同名类的不同元素。
- **第三方编辑器的覆盖样式不进层。** Jodit 和 Ace 在运行时自己插入样式，这些样式不在任何层里。`richtext-theme.css` 进层后会全部失效。
- **应用样式不进层，普通声明会优先于框架样式。** 应用里 `a {}`、`button {}` 这类宽选择器也会赢过框架。带 `!important` 时相反，框架层内的会赢过应用的。自查办法见[升级指南](../how-to/UPGRADING-STYLES.md#内置样式进入层叠层)。
- **改别的组件的外观，用变量，不直接写属性。** 高层直接写底色、文字色或边框，会连对方的悬停、禁用和忙碌态一起盖掉。

不引入 SCSS：它编译后仍是普通 CSS，不解决优先级问题；嵌套由浏览器支持，变量用 CSS 变量才能随主题切换。

#### 浏览器门槛

最低支持 Chrome 129、Safari 18.4、Firefox 133，分别发布于 2024-09、2025-03、2024-11。Edge 同 Chrome。版本数字来自 MDN 兼容数据。

- 门槛以内的 CSS 特性可以无条件使用。
- 高于门槛的特性只能渐进使用：不支持时只少一个增强，功能和布局不坏，或者用 `@supports` 分支。

定这组版本有两个理由：

- 内置样式无条件使用 `light-dark()`、`:has()`、`@property`、相对颜色语法 `rgb(from ...)` 和 `round()`。其中要求最高的是 Chrome 125、Safari 18、Firefox 128。
- 弹出层放在尺寸容器（设了 `container-type` 的元素）里时，要到门槛版本定位才正确。

#### 编码约定

- **原生嵌套。** 样式写原生 CSS，嵌套用浏览器原生语法。嵌套时声明全部写在嵌套规则前面，因为部分门槛内的版本会把写在嵌套规则后面的声明提前。
- **父选择器列表。** `&` 等价于 `:is(父选择器列表)`，优先级取列表里最高的一个。列表成员的优先级不同时，不在列表下嵌套，拆开写或保持平铺。
- **嵌套的限制。** 不能用 `&-title` 拼类名。父级是伪元素时不能嵌套。祖先条件写成 `.kxed-fly &`。嵌套最多三层。
- **方向。** 优先用逻辑属性，如 `margin-inline-start`。位移、旋转这类逻辑属性表达不了的，乘方向变量 `--kxed-dir`，它从左到右为 1，从右到左为 -1，定义在 `tokens.css`，取自最近一层的 `dir` 属性。`transform-origin`、`clip-path` 这类只能写关键字或整段换掉的，才写 `&:dir(rtl)`。
- **隐藏。** 组件不写 `[hidden] { display: none }`，`livecell.css` 有一条全局规则压过所有 `display`。带 `hidden` 仍要显示的元素要加进那条规则的排除清单。排除清单里的元素自己写隐藏规则。
- **浮层。** 经运行时打开的锚点浮层与通知不写 `z-index`，它们显示期间在浏览器顶层。面板自己声明 `position`，浏览器给 `[popover]` 的其余默认外观由 `livecell.css` 清掉。
- **折叠。** `interpolate-size: allow-keywords` 只写在根上，`height` 到 `auto` 的过渡直接写 `transition`。
- **高度与变换。** 全屏高度只写 `dvh`。需要分别过渡、或应用可能单独覆盖的位移、缩放、旋转，分别用 `translate`、`scale`、`rotate`。其余可以写 `transform`。
- **响应式。** 断点优先只改变量。新写的组件排版优先用容器查询；与外壳同步换排的，以及还没有改的表格等组件，仍用 `@media`。两者用同一组断点取值，由 `cargo xtask code-shape` 检查。
- **混色。** `color-mix()` 写明色彩空间，`in srgb` 或 `in oklab`。
- **回退。** 带 `var()` 的声明在解析时总被接受，计算时才失效，所以在它前面多写一行旧值不起回退作用。需要回退时用 `@supports` 分支。

`cargo xtask code-shape` 检查首行与层外规则、断点取值、左右方向的外边距与内边距、`text-align`、`float`、`clear`，以及设计变量。其余约定靠评审。

### 5.2 文件归层

每个样式文件都以层顺序声明开头，首行和层外规则由 `css_layers.rs` 检查。功能开关页的样式 `crates/plugins/src/settings/fly/flags/features.css` 也进内置层，写在 `components`。层检查与内联检查的范围见[CSS token 检查](../../crates/livecell/docs/SDUI-DESIGN.md#css-token-检查)与[Rust 里的前端代码检查](../../crates/livecell/docs/SDUI-DESIGN.md#rust-里的前端代码检查)。

| 层 | 文件 |
| --- | --- |
| `foundation` | `tokens.css`、`tokens-components.css`，以及 `livecell.css`、`motion.css`、`color.css` 里的重置、过渡类与配色方案 |
| `components` | 各组件的样式；`.kxed-color-*` 色调类也在这里，因为徽章用零权重写色调默认值，色调类放低一层会让徽章丢颜色 |
| `patterns` | 筛选、操作条、资源页、版本历史，以及后台外观层 `block.css`、`table.css`、`stat.css` |
| `shell` | 面板、导航、账户、应用切换、全局搜索，以及 `admin.css` |

下面 8 个文件里不止一个分块，只含层外 `@property` 的文件和整份在层外的 `richtext-theme.css` 见后面的例外表：

| 文件 | 分块 |
| --- | --- |
| `livecell.css` | 重置与尺寸档进 `foundation`，强制色模式的焦点、选中与分隔线进 `shell`，`[x-cloak]` 在层外 |
| `color.css` | `color-scheme` 进 `foundation`，其余进 `components` |
| `route-skeleton.css` | 跳转中的链接光标与占位出现时收起原内容的规则进 `shell`，其余进 `components` |
| `widget.css` | 后台页面里的卡片留白与字号进 `shell`，其余进 `components` |
| `action-bar.css` | 页面底部为浮动条让位的规则进 `shell`，其余进 `patterns` |
| `table-view.css` | 空表格时隐藏「清除筛选」的规则进 `patterns`，其余进 `components` |
| `admin.css` | 窄屏行操作单元格的 `width: 100% !important` 进 `components`，其余进 `shell` |
| `richtext.css` | Jodit 覆盖在层外，其余进 `components` |

层外只有登记过的例外：

| 例外 | 原因 |
| --- | --- |
| `[x-cloak]` | 进 `foundation` 会压过 `patterns` 里查询筛选区的 `display: grid !important`，查询卡片在 Alpine 启动前整块消失 |
| `tokens.css`、`layout.css` 与 `tables.css` 的 `@property` | 登记全局变量，不参与层叠 |
| `richtext-theme.css` 整个文件、`richtext.css` 的 Jodit 段 | Jodit 与 Ace 自己的样式不在任何层里，覆盖规则进层就失效 |

**`!important` 的胜负**：层内的压过层外的，低层的压过高层的。两条 `!important` 可能落在同一元素时，要放进同一层，再靠选择器权重取胜。全局的 `[hidden]` 规则放在 `foundation`，利用的就是低层更强：组件与应用都压不过它。

**`admin.css` 的宽选择器**排除代码编辑器与验证码格，否则会盖住选区底色和手机宽度下的字号。

### 5.3 始终加载的样式

下面 29 个样式文件每页都加载，清单与次序只写在 `crates/livecell/src/page/style_bundle.rs`：

```text
tokens  tokens-components  motion  route-skeleton  route-skeleton-form  livecell
input  field-shell  components  tag  layouts  surface  buttons  button-loading
collections  tables  infolist  widget  actions  notification  color  button-variants
layout  slots  table-tools  fly-table-ux  block  table  stat
```

其余由 Rust 组件按需登记，都排在这 29 个之后。

- **次序就是胜负。** 同一层里权重相同的规则靠先后取胜。`layouts` 在 `surface` 之前，外框才盖得过无框的基础样式；`slots` 在 `buttons` 之后，复制反馈的颜色才盖得过禁用链接的颜色；熔接控件组写在 `layout` 里，才盖得过按钮的圆角。
- **从始终加载挪到按需之前，先查谁在用。** 跳转占位在来源页上直接输出分节、栅格、向导和页签的类，目标页的样式那时不一定已加载。所以分节、栅格与向导的基础形态留在 `layouts.css`，页签容器的排布留在 `surface.css`。
- **共用别人的类时，自己登记那份样式。** 例如侧栏底部的收起键套用导航条目的类，要登记 `panel-navigation.css`。

### 5.4 用变量调整组件外观

其他组件和应用都通过变量调整外观，名单见[用变量调整组件](../../crates/livecell/docs/SDUI-DESIGN.md#用变量调整组件)。变量按三种写法分工：

- **档位变量**由组件自己按尺寸或外观赋值，如 `--kxed-button-tier-height`、`--kxed-surface-pad-size`。
- **对外变量**组件从不赋值，读取时以档位变量为默认值，如 `var(--kxed-surface-pad, var(--kxed-surface-pad-size))`。
- **框架内部调整某一个容器时写档位变量。** 对外变量会继承，写在详情页的外层容器上，里面分节的内边距也会一起变。

`--kxed-button-px` 与 `--kxed-close-size` 只能写在按钮和关闭键元素上，因为字段档位和别的组件直接使用这两个名字。

下面几处仍由外层直接写外观，它们不涉及悬停、禁用这类状态：

- 单元格与堆叠卡片里的 `Tag`，以及 `data-display.css` 里带语义色的 `Tag` 的底色与文字色。
- 表格单元格与详情条目里没有语义色的 `Badge` 的底色与文字色。
- 提示气泡的换行与最大宽度，表格工具条里字段外壳的横排。
- 密钥展示里代码块的边框、底色与字体。
- 后台页面里结果页标题与分节标题的字号、分节标题的字重、横幅提示的边框。
- 手机宽度的输入字号。

## 6. 构建与加载

### 6.1 产物留在 `assets/`

`web/` 放源码，构建结果写回 `assets/`，样式原样复制。下列内容都以 `assets/` 为准：

- 资源地址，以及浏览器端按 `assets/kxed-*.js` 写死的判断。
- `livecell.assets.local_dir` 的覆盖文件名。
- 第三方许可证检查、350 行豁免和产物一致性检查。
- 首屏脚本体积统计，它按 `runtime.js` 和 `kxed-*.js` 识别文件。
- 发布 crate 时包含的文件，前端源码由 `exclude` 的 `web/**` 排除。

`assets/` 必须留在仓库里：下游从 git 依赖编译 kxed，编译时不运行 Node。

### 6.2 为什么不拆共享模块

独立脚本包之间有重复的模块。拆成 ES 模块加共享文件，gzip 后的脚本体积能少约一成，但按现有机制直接换会加载失败：

- 模块之间用相对路径引用，如 `./errors-BStp_Sah.js`。每个文件的地址带自己的哈希，相对路径会指到不存在的地址。
- 浏览器端靠 `document.currentScript` 标记脚本已就绪，它在模块里是空值，加载会被判为失败。
- Alpine 启动后不允许再装入模块脚本。
- 资源放在跨域 CDN 时，模块脚本要求 CDN 返回跨域许可，普通脚本不要求。
- 仓库规则要求 `runtime.js` 保持单入口单包。

要做就先改资源地址规则和浏览器端登记逻辑，单独立项。它不影响本文的目录和分层。

### 6.3 两类必须保持特殊的脚本

- **主题脚本**要在首屏绘制前同步执行，不能延后，否则会闪屏。它由 `crates/livecell/web/src/entries/theme.ts` 打包成 `theme.js`，与运行时共用同一个取值函数：先看用户保存的选择，再看 `data-kxed-default-theme`，都没有就跟随系统。默认配色由 Rust 写在 `<html>` 和脚本标签上。它还负责密码显隐和防重复提交，没有加载 `runtime.js` 的账户页依赖它。
- **前端页面的主题脚本**同样要在首屏绘制前同步执行。它由 `crates/livecell/web/src/entries/frontend-theme.ts` 打包，经 `__theme.js` 下发，嵌在后台里时跟随外层页面的配色。

时区脚本没有首屏要求，放在 `crates/livecell/web/src/scripts/timezone-cookie.js`，按普通应用脚本延后加载。

### 6.4 内联样式

列宽、进度、颜色、尺寸这类运行时数值写在 HTML 上，Alpine 启动前防闪烁的 `display:none` 也保留。固定外观写在样式文件里：应用启动页在 `app-launcher.css`，多选分组在 `choice.css`，半圆进度条、详情行内条目、操作条占位与金额文本在各自组件的样式里。

详情行内条目的对齐与间距带 `!important`：使用者逐条声明的排版要压过 `descriptions.css` 里权重更高的横排规则。`display` 不带，条目上的 `x-show` 才能隐藏它。

### 6.5 开发方式

目标是改样式不编译 Rust：用 Vite 开发服务器打开 Rust 导出的 HTML 样本。`form_shapes.rs` 把一组表单页固定成样本供浏览器用例使用，可以按同样方式扩展。

样本脱离服务端后，哪些交互还能正常工作，待验证。先用按钮、菜单和表单三个样本试一次，再决定投入。

### 6.6 工具分工

全部来自已安装的 `vite-plus`，入口统一是 `vp`。

| 工作 | 工具 | 现在 | 目标 |
| --- | --- | --- | --- |
| 打包 | `vp pack` | 已用，13 个入口 | 不变 |
| 格式化 | Oxfmt，`vp fmt` | 已用于 TypeScript、测试和样式；样式用双引号，其余用单引号 | 不变 |
| 代码检查 | Oxlint，`vp lint` | 已用，带类型信息，含依赖方向、循环引用和写法规则，警告也算失败 | 不变 |
| 类型检查 | `vp check` | 已用，覆盖源码、测试、构建脚本与 lint 规则 | 不变 |
| 测试 | Vitest，`vp test` | 已用，`*.browser.test.ts` 自己启动浏览器 | 分成逻辑测试和浏览器测试两组 |
| 任务入口 | `vp run` | `bundle` 依次打包和复制，不缓存，因为产物写在工程目录之外 | 不变 |
| 开发预览 | `vp dev` | 未用 | 待验证，见 6.5 |

推送改动包含 `web/` 时，钩子运行 `vp check` 和 axe 与焦点用例（按文件名筛选）。远端 CI 再加上 `vp test run` 和重新打包比对，完整门禁另跑启动真实服务的测试。

不交给它们的工作：

- **样式规则检查**。Oxlint 不检查 CSS，设计变量、断点和逻辑属性由 `cargo xtask code-shape` 检查。检查按目录前缀筛选文件，搬动样式目录时要同步改范围，否则它不报错，而是什么都不检查。
- **启动真实服务的测试**。服务由 Rust 启动，Vitest 只负责执行用例。
- **产物与源码是否一致**。由 `cargo xtask gate` 重新打包后比对。

Vitest 自带的浏览器模式需要新增 `@vitest/browser-playwright`。现有的浏览器夹具按生产顺序加载脚本并带上安全策略，换过去能否保持同样的条件待验证，在此之前使用现有夹具。

## 7. 未完成的工作

| 工作 | 内容 | 风险 | 验收 |
| --- | --- | --- | --- |
| 列设置与筛选面板进顶层 | 表格列设置与筛选面板由 `<details>` 改成服务端输出的 `popover="auto"`。先让 `leaveTopLayer` 分清属性是谁写的，它现在会无条件移除 `popover` | 中，服务端更新页面时移动节点会关掉浮层 | 面板不被祖先裁切；服务端刷新后打开状态保持 |
| 清出 Rust 里其余的前端代码 | 逐处改掉基线里列着的内联样式与指令，见 3.2 | 中 | 键盘操作、焦点返回、点击外部关闭，以及服务端刷新后的状态保持；首屏不闪烁；基线条目随之减少 |
| 类名契约是否推广 | 结果与建议见 3.4，待仓库所有者决定 | 低，渲染输出不变 | 渲染输出不变，生成文件与仓库一致；改用扫描时，没有写入方的类名会报错 |
| 运行时不再按类名识别组件 | 去掉 4.2 列出的按类名识别组件的写法，换成什么做法还没有定 | 中 | 4.2 的清单清空，相关浏览器用例的断言不放宽 |
| 时区脚本改成 TypeScript | `timezone-cookie.js` 现在原样复制到 `assets/`，改成 TypeScript 要先纳入打包 | 低 | 脚本行为不变，`vp check` 覆盖它且没有错误 |

## 8. 待验证事项

| 事项 | 影响 | 怎么验证 |
| --- | --- | --- |
| 整张后台页面的样式优先级 | 浏览器用例覆盖的是页面片段，整页里同时加载的样式更多 | 走查真实后台的列表、表单、弹窗、下拉与富文本页面，含悬停、焦点、暗色与手机宽度 |
| 表格断点是否改成容器查询 | 窄内容区里的表格排版 | 先让主内容区做容器，再逐页走查 |
| HTML 样本脱离服务端能否预览交互 | 6.5 的开发方式是否成立 | 按钮、菜单、表单三个样本 |
| 组件参数能否从 Rust 生成 | 类名契约是否扩大到参数。类名、部件名与尺寸已确认可以生成 | 选一个参数多的组件走完整条流程 |
| 页面内容多时插入节点变慢 | 每次局部更新的耗时。`route-skeleton.css` 有一条挂在页面根上的 `:has(> .kxed-route-skeleton)`，Chromium 里每次插入节点都会重算整页样式，120 行的表插一行约 15 毫秒，去掉后约 0.8 毫秒 | 改成由 `route-skeleton.ts` 写属性触发，再用同一张表测一次 |
| 会话过期提示被浮层盖住 | 过期提示不在浏览器顶层，与打开着的浮层重叠时在下面 | 让它也进顶层，再核对弹窗、对话框与通知同时出现时的先后 |
| 没有 `moveBefore` 的浏览器里，原生对话框打开期间页面恰好更新 | 弹窗里开着的浮层补开后会画到对话框上面且点不动。读代码得出，没有实测 | 在门槛版本的浏览器里复现，再决定补开时是否跳过 |
| 每次局部更新重算全页显隐条件 | 400 个条件、1500 行表格的页面一次更新约 18.6 毫秒，只重算更新范围内的条件约 1.3 毫秒；普通表单页感觉不到 | 条件数量真的上百时，改成只重算更新范围内的元素 |
| Vitest 浏览器模式能否保持现有夹具的加载顺序和安全策略 | 浏览器测试是否换用它 | 先迁移一个用例对比，再确认新增依赖 |
