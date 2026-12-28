# Livecell 前端分层与目录

使用 kxed 搭后台的人只写 Rust，不需要前后端分离。kxed 内部要分开：Rust 声明页面、数据和权限并输出 HTML 结构，前端负责样式和交互，用自己的工具链构建，Rust 只读构建产物。

本文说明目标边界、目录和迁移步骤。第 7 节的第 1 到第 5 步已经实施，第 6 步与第 10 步完成了一部分，其余尚未开始。范围是 `crates/livecell`，以及写有界面类名的 `crates/plugins`。

每条决定标出依据：

- **已核实**：读过对应源码，或做过实验。
- **待验证**：方向可行，动手前要先做最小实验。
- **建议**：设计取舍，没有对错之分，可以改。

## 1. 结论

| 问题 | 决定 | 依据 |
| --- | --- | --- |
| HTML 由谁写 | Rust 继续用 `view!` 写结构 | 建议，理由见 3.1 |
| Alpine | 保留 | 已核实，见 3.2 |
| 源码放哪里 | 新建 `web/`，按组件分目录 | 建议 |
| 产物放哪里 | 继续放 `assets/`，只留产物和第三方文件 | 已核实，资源地址和多数检查不受影响，见 6.1 |
| 脚本打包 | 保持独立脚本包，共 10 个，格式不变 | 已核实，换目录后逐字节一致 |
| 拆出共享模块 | 不在本次范围 | 已核实，现有资源地址下会加载失败，见 6.2 |
| 应用自带的样式和脚本 | 继续用 `style!` 与 `script!` | 已核实，它们是公开接口 |
| 样式优先级 | 用 `@layer` 分层，层内靠「一个类只在一处写」 | 已实测，见第 5 节 |
| 样式语言 | 原生 CSS 加原生嵌套，不引入 SCSS | 建议 |
| 岛屿 `JsIsland` | 只用于图表这类展示组件 | 已核实，见 3.3 |
| 类名 | 保留 `kxed-` 类名，由 Rust 定义并生成给前端 | 可行性待验证，见 3.4 |

## 2. 现状

数字统计自提交 `078a08c98`，即第 1 步实施之前，Rust 部分不含测试。

### 2.1 Rust 怎么使用前端

1. **资源**：`style!` 与 `script!` 在编译期把文件嵌进程序，并登记到资源表。浏览器按 `assets/<内容哈希>/<路径>` 取文件，哈希由每个文件自己的内容算出。
2. **结构**：`view!` 在 `crates/livecell` 有 770 处，分布在 282 个文件；在 `crates/plugins` 有 41 处。
3. **交互**：渲染 HTML 时一并写出 Alpine 指令，`crates/livecell` 有 567 处，分布在 88 个文件。
4. **更新**：数据变化后，Rust 计算 HTML 差异，浏览器按补丁更新页面。

### 2.2 问题

| 问题 | 依据 |
| --- | --- |
| 源码与产物混放 | `assets/` 同一层有 106 个样式文件、4 个手写脚本和 18 个打包产物 |
| 一个功能散在多处 | 上传的脚本分在 `transports`、`extensions`、`components`、`bundles` 四个目录，样式另有 3 个文件 |
| 样式归属不清 | 1281 个类作为规则主体出现，其中 185 个的规则写在多个文件里；没有使用 `@layer` |
| 目录边界失守 | `browser/` 下有 8 对目录互相引用；底层代码还写死了部分组件的类名 |
| 清单重复 | 25 个核心样式的顺序在两个 Rust 文件里各写一份，靠测试保持一致 |
| 前后端靠字符串对应 | Rust 里写有约 2200 处 `kxed-` 类名，写错时编译不报错 |
| 前端代码写在 Rust 里 | 主题脚本和时区脚本是 Rust 字符串；另有 20 多处固定外观的内联样式 |
| 改样式反馈慢 | 样式编译进程序，改一处间距也要重新编译 Rust |
| 测试没有类型 | 240 个前端测试文件都是 `.mjs`，其中 207 个平铺在 `browser/tests` |

当时的 9 个脚本包里有 35 个模块重复，占打包输出的 17.7%。这是独立打包的代价，本次不处理。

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

保留 Alpine：显隐、过渡、状态联动、组件的创建与销毁由它承担，`alpine(...)` 又是公开接口。菜单、抽屉和选择器的主要逻辑已经在 TypeScript 里。

| 写法 | 处数 | 去向 |
| --- | ---: | --- |
| 只调一个方法，如 `close()` | 145 | 留在 Rust |
| 标记类，如 `x-ref`、`x-cloak` | 127 | 留在 Rust |
| 运行时拼接或变量 | 81 | 逐处判断，见下文 |
| 只读状态，如 `x-show="open"` | 79 | 留在 Rust |
| 赋值，如 `open = !open` | 60 | 移到 TypeScript |
| 挂载组件 | 36 | 留在 Rust |
| 条件或组合 | 34 | 只读的留下，如 `open ? 'true' : 'false'`；会触发动作的移走 |
| 自定义状态对象 | 5 | 移到 TypeScript |

分类由脚本完成，每类可能有几处误差，动手时以逐处阅读为准。

两类表达式不能简单移走：

- **由使用者条件编译出来的表达式。** `visible_when` 在 `condition/mod.rs` 里把条件树编译成 `&&`、`||` 和比较。可以改成 Rust 输出 JSON 条件、TypeScript 统一求值，但真值规则要和 Rust 端用同一组样例核对。
- **带数据的过滤表达式。** 勾选列表把每个选项的文字拼进表达式。

选择器的赋值与过滤已经移到 `kxedPicker`：开合由 `show()`、`close()`、`toggle()` 等方法完成，过滤由 `matches($el)` 读选项上的 `data-livecell-label`。选项被服务端增删或改名时，表达式文本不变，Alpine 不会重算，所以组件要监听选项变化并触发重算。

移走赋值时注意 `this`：嵌套组件的同名状态会遮住外层组件，`open = !open` 换成方法调用不总是等价。组件要在 `init` 里记下自己的 `this`。

防止倒退不能直接靠现有的 `csp_subset.rs`：它只在测试里运行，检查的是渲染后的 HTML，分不出表达式来自内置组件还是使用者。需要让内置组件走单独的内部入口，再对这个入口做检查。做法待验证。

### 3.3 重交互组件

| 组件 | 现在 | 决定 |
| --- | --- | --- |
| 图表、热力图 | 已经是 `JsIsland` 或独立驱动 | 保持，源码移到 `web/` |
| 富文本 | 服务端渲染字段外壳，前端挂载编辑器，用隐藏输入框提交内容 | 保持，只整理目录和参数类型 |
| 代码编辑器 | 服务端渲染 `<textarea>`，前端只在上面加颜色 | 保持 |

富文本和代码编辑器不改成岛屿。`JsIsland` 没有字段名、取值、校验和只读状态，改过去会丢掉表单提交、草稿和首屏内容。

岛屿本身缺两项：

- 没有加载中与失败状态。找不到驱动时静默返回，挂载报错只上报，页面留空。
- 参数没有与 Rust 对应的类型。

参数变化时调用 `update` 而不重新挂载，这项已经支持。

### 3.4 契约

目标是 Rust 定义类名、部件和尺寸，生成 TypeScript 常量，前端写错时类型检查失败。

现在没有可以直接生成的来源：约 380 个类名常量没有可遍历的清单，其余是散落的字面量和拼接；组件参数用 `format!` 或 `json!` 拼出，没有结构体。先用一个组件验证整条流程，再决定是否推广。类型检查管不到 CSS 文件里的类名，要另写检查核对。

类名不改名。Rust 测试里有约 2400 处引用类名，下游应用也直接使用了一部分。

## 4. 目录

```text
crates/livecell/
  src/                          Rust，位置不变
  web/                          前端源码
    package.json  vite.config.ts  tsconfig.json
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
      patterns/                 筛选栏、批量操作条、资源表单、资源列表、资源页、版本历史
      shell/                    面板、侧栏、顶栏、应用切换、账户页、通行密钥
      sdk/                      给外部页面使用的客户端
      entries/                  10 个打包入口与脚本包声明
      scripts/                  不打包、原样复制的手写脚本：前端页面主题、图表与热力图驱动
      static/                   原样复制的图标
    tests/                      跨组件与通用测试
      support/                  浏览器启动、页面夹具等公共代码
      fixtures/                 Rust 导出的 HTML 样本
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
- 不建跨组件的补丁样式文件。后台对组件的修饰也写进组件自己的样式文件，需要时在里面另开一个 `@layer shell` 块。
- 同一功能的 Alpine 组件和插件放进同一个目录，例如菜单、页签和上传，不强求合并成一种写法。

### 4.2 依赖方向

`entries` -> `shell` -> `patterns` -> `components` -> `runtime`、`foundation`。`sdk` 只依赖 `runtime`。

组件之间默认不互相引用。确实建立在另一个组件上的，登记到例外清单并写明原因。清单里不再使用的条目也会报错，防止只增不减。现有两条例外：富文本贴图用上传组件的文件校验，表格单元格复制用复制组件的剪贴板写入。

规则都写在 `crates/livecell/web/vite.config.ts` 的 `lint` 段，违反时 `vp check` 失败：

| 拦下的写法 | 由谁报错 |
| --- | --- |
| 引用上层，如运行时引用组件 | `no-restricted-imports`，按目录各写一条 |
| 引用没有登记的兄弟组件 | `no-restricted-imports`，例外登记在 `COMPONENT_DEPS` |
| 登记了却没有用到的例外 | 自写规则 `crates/livecell/web/lint/layers.js` |
| 跨目录写 `../` | `no-restricted-imports` |
| 绕过 `index.ts` | 类型检查，别名解析不到文件 |
| 循环引用，包括只由类型构成的 | `import/no-cycle`，设 `ignoreTypes: false` |
| 用 `import('...')` 取类型来绕开上面几条 | `typescript/consistent-type-imports` |

每种写法都用故意写错的样例确认过会报错。改这组规则时注意两点：

- 后一条 `overrides` 会整个替换前一条里的同名规则，不会合并。每个文件只受命中的最后一条约束，所以例外条目要把上层限制再写一遍。
- 例外按文件路径登记。文件改名或删除后，旧登记不会报错，要一并改掉。

运行时不认识具体组件，靠下面的做法拿到需要的信息：

| 运行时需要 | 做法 |
| --- | --- |
| 判断组件属于哪个脚本包，以便补装 | 声明写在 `crates/livecell/web/src/entries/component-bundles.ts`，由运行时入口经 `bootstrap()` 传入，编进 `runtime.js`。要处理的正是脚本包加载失败，失败的脚本没有机会声明自己 |
| 哪些浮层打开时锁定背景滚动 | 组件注册时把选择器登记到两个脚本包共用的弹窗栈。`runtime.js` 与 `kxed-sdui-components.js` 各带一份模块，登记到模块变量时另一个包看不到 |
| 通知退场动画 | 代码放在 `runtime/ui`，运行时与组件都从那里引用 |
| SSE 的类型和重试逻辑 | 放在 `runtime/transport`，`sdk` 从那里转出 |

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
- 字符串路径不能用别名。测试读样式和产物时从 `crates/livecell/web/tests/support/paths.mjs` 取绝对路径；交给 `bundle()` 的入口写相对 `web/` 的路径。

TypeScript、`vp pack`、Vitest 和 Oxlint 都直接识别这个字段，不用在别处重复配置，换成别名后脚本包内容不变。VS Code 默认设置下，自动导入跨目录补成 `#` 别名，同目录补成 `./x`。

配置上有三个选择：

- **打包必须开 `failOnWarn`。** 别名拼错时，打包器默认只警告，并把它当成外部依赖打出坏包。
- **一个别名只映射一个目标，不写数组。** TypeScript 会依次尝试数组里的每一项；Node.js 只取第一个格式合法的目标，文件不存在也不看下一项。结果是类型检查通过，运行时却找不到模块。
- **不用 `tsconfig.json` 的 `paths`。** Vitest 默认解析不了 `.mjs` 测试里的 `paths`，同一份映射要在三处以上重复配置。

### 4.3 类与函数

需要长期持有状态、连接或定时器的逻辑用 class，例如传输、会话、命令队列、弹窗栈和编辑器封装。没有状态的处理用普通函数。

Alpine 组件单独对待，因为 Alpine 用代理包住组件对象。用仓库里的 Alpine CSP 版在浏览器里实测：

| 写法 | 结果 |
| --- | --- |
| class 加普通方法和 getter | 正常，`init`、`destroy`、`$el` 和嵌套组件都可用 |
| 普通方法里访问 `#私有字段` | 报错，方法不能执行 |
| 用箭头函数字段定义方法 | 不报错，但界面不更新 |
| 组件用工厂函数，内部持有一个带 `#私有字段` 的 class | 正常 |

采用最后一种，并固定成「逻辑类加适配对象」：逻辑类只管状态变化、键盘和定时器，不认识 Alpine；工厂函数把 Alpine 的读写包成适配对象交给它。

```ts
interface MenuAdapter {
  setState(state: { open: boolean }): void
}

class MenuLogic {
  #adapter: MenuAdapter
  #open = false
  #lifetime?: AbortController

  constructor(adapter: MenuAdapter) {
    this.#adapter = adapter
  }

  #onKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') this.#set(false)
  }

  #set(open: boolean) {
    this.#open = open
    this.#adapter.setState({ open })
  }

  init() {
    this.#lifetime = new AbortController()
    document.addEventListener('keydown', this.#onKeydown, { signal: this.#lifetime.signal })
  }

  destroy() {
    this.#lifetime?.abort()
  }

  toggle = () => this.#set(!this.#open)
}

export function menu() {
  let view: { open: boolean }
  const logic = new MenuLogic({ setState: (state) => Object.assign(view, state) })
  return {
    open: false,
    init(this: { open: boolean }) {
      view = this
      logic.init()
    },
    destroy: () => logic.destroy(),
    toggle: logic.toggle,
  }
}
```

`view` 必须在 `init` 里取自 `this`，那时它才是 Alpine 的响应式对象。这个结构已在浏览器里实测：点击和键盘能更新界面，同页多个实例和嵌套实例互不影响，元素移除后监听随之清除。

- 组件有键盘、焦点、定时器或多步状态时才拆出逻辑类。只有一个开关的组件直接写在工厂函数里。
- `init` 建立的监听和定时器由 `destroy` 全部撤销。监听统一用 `AbortController` 的 `signal`，不成对写移除。只有一个监听要在组件存续期间单独挂上、摘下时才写 `removeEventListener`，例如列宽拖拽、面板打开时的窗口尺寸监听、有未保存输入时的 `beforeunload`。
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

下表的规则违反时 `vp check` 失败。lint 规则写在 `crates/livecell/web/vite.config.ts`，自写的两条在 `crates/livecell/web/lint/classes.js`，编译选项在 `crates/livecell/web/tsconfig.json`。`denyWarnings` 已打开，没有列在这里的 lint 警告同样会让检查失败。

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

`??` 只在左边是 `null` 或 `undefined` 时取后备值。左边可能是空串、0 或 `false`，而且也要取后备值时保留 `||`，例如空的 `data-*` 属性按没写处理。这些文件登记在 `vite.config.ts` 的 `FALSY_FALLBACK`，按原因分组，登记后整份文件不查这一条。

工具查不出来、靠评审的约定：

- **函数**：模块顶层的多语句函数用 `function` 声明；单个表达式和函数体内的局部函数用箭头函数。不写 `const f = function () {}`。
- **类里的函数**：默认写原型方法；只有要当值传出去的，如监听器和交给 Alpine 的方法，才写箭头字段。不读实例状态的计算写成 `static` 或模块函数。
- **导出**：在声明处导出，不在文件末尾汇总。
- **类型**：推断结果与手写一致时不写返回类型；可选参数写 `x?: T`，不写 `x: T | undefined`。
- **豁免**：不在源码里写关闭检查的注释。必须豁免时登记到 `vite.config.ts`，按文件列出规则和原因。

`noUncheckedIndexedAccess` 与 `exactOptionalPropertyTypes` 没有打开，分别会报 229 处和 24 处。前者工作量大，单独决定是否开启。

### 4.5 测试写法

- 单个组件的用例断言可见结果：DOM、角色与名称、焦点、发出的请求。不断言内部状态，不监视私有方法，也不读取源码文本下断言。
- 只有依赖真实布局、焦点或指针的才写成浏览器用例，文件名用 `*.browser.test.ts`。逻辑类用普通用例测试，适配对象换成记录调用的假对象。
- 菜单、页签、下拉、弹窗这类组件按 WAI-ARIA 的键盘约定写一份共用检查，各组件调用它，不各写一套。
- 等待真实条件，不用固定时长。只有断言「某事不发生」时例外，并写明时长依据。
- 修缺陷时补回归用例，遵守仓库的测试约定。

## 5. 样式

### 5.1 实测

在本机后台取 5 个真实页面，把现有样式按文件归入四层，再比较全部元素的 45 项关键样式。对照组把层的顺序颠倒，用来确认测法有效。

| 页面 | 条件 | 元素 | 分层后有差异 | 颠倒对照 |
| --- | --- | ---: | ---: | ---: |
| 站点列表 | 亮色，1440 宽 | 1135 | 0 | 160 |
| 站点列表 | 暗色，1440 宽 | 1135 | 0 | 160 |
| 站点列表 | 亮色，390 宽 | 1135 | 0 | 238 |
| 表单 | 亮色，1440 宽 | 626 | 0 | 123 |
| 表单 | 暗色，390 宽 | 626 | 0 | 125 |
| 账户页 | 亮色，1440 宽 | 277 | 0 | 35 |
| 概览页 | 亮色，1440 宽 | 903 | 0 | 312 |

交互状态不全是零。在站点列表的 214 个可操作元素上测试：

| 状态 | 有差异 | 原因 |
| --- | ---: | --- |
| 悬停、按下 | 0 | |
| 键盘焦点 | 1 | 应用切换里的搜索框，焦点边框被外壳层的默认边框盖过 |
| 导航加载中 | 15 | `motion.css` 里的加载态归入底层后，输给外壳层的导航样式 |

所以按文件分层的静态外观风险低，状态样式要逐个核对。加层时的完整比对见 5.3。

### 5.2 规则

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
- **层内仍受加载顺序影响。** 同一层里权重相同的规则，后加载的生效，而组件样式的加载顺序随页面变化。`tab-groups.css`、`layouts.css`、`buttons.css`、`slots.css` 的注释都写明依赖先后。靠「一个类只在一处写」消除，并加检查。
- **给外部调整用的组件变量，默认值写在读取处。** 写成 `var(--kxed-x, 默认值)`，不在组件自己的类上声明。元素自身的声明总是压过继承来的值，声明在组件类上会让应用在外层容器的覆盖失效。尺寸档位这类内部变量不受此限。
- **不新增 `!important`，不写带标签名的类选择器**，如 `div.kxed-x`。
- **第三方编辑器的覆盖样式不进层。** Jodit 和 Ace 在运行时自己插入样式，这些样式不在任何层里。`richtext-theme.css` 进层后会全部失效。
- **应用样式不进层，普通声明会优先于框架样式。** 应用里 `a {}`、`button {}` 这类宽选择器也会赢过框架。带 `!important` 时相反，框架层内的会赢过应用的。自查办法见[升级指南](../how-to/UPGRADING.md#内置样式进入层叠层)。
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
- **方向。** 优先用逻辑属性，如 `margin-inline-start`。位移、旋转这类逻辑属性表达不了的，乘方向变量 `--kxed-dir`，它从左到右为 1，从右到左为 -1。前两种都不行时才写 `&:dir(rtl)`。
- **高度与变换。** 全屏高度只写 `dvh`。位移、缩放、旋转分别用 `translate`、`scale`、`rotate`，不合写进 `transform`。
- **响应式。** 断点只改变量，不重写整条布局规则。组件用容器查询按所在容器的宽度排版，不看窗口宽度。`@media` 与 `@container` 用同一组断点取值，`cargo xtask code-shape` 检查 `@media` 与 `@container`。
- **混色。** `color-mix()` 写明色彩空间，`in srgb` 或 `in oklab`。
- **回退。** 带 `var()` 的声明在解析时总被接受，计算时才失效，所以在它前面多写一行旧值不起回退作用。需要回退时用 `@supports` 分支。

### 5.3 加层结果

106 个样式文件都以层顺序声明开头，`cargo xtask code-shape` 检查首行和层外规则（`css_layers.rs`）。`crates/plugins/src/settings/fly/flags/features.css` 用在后台页面里，同样进 `components`。

| 层 | 文件 |
| --- | --- |
| `foundation` | `tokens.css`、`tokens-components.css`，以及 `livecell.css`、`motion.css`、`color.css` 里的重置、过渡类与配色方案 |
| `components` | 各组件的样式；`.kxed-color-*` 色调类也在这里，因为徽章用零权重写色调默认值，色调类放低一层会让徽章丢颜色 |
| `patterns` | 筛选、操作条、资源页、版本历史 |
| `shell` | 面板、导航、账户、应用切换、全局搜索，以及 `admin.css` |

下面 8 个文件里有不止一层，或留有层外规则：

| 文件 | 分块 |
| --- | --- |
| `livecell.css` | 重置与尺寸档进 `foundation`，`[x-cloak]` 在层外 |
| `color.css` | `color-scheme` 进 `foundation`，其余进 `components` |
| `route-skeleton.css` | 跳转中的链接光标进 `shell`，其余进 `components` |
| `widget.css` | 后台页面里的卡片留白与字号进 `shell`，其余进 `components` |
| `action-bar.css` | 页面底部为浮动条让位的规则进 `shell`，其余进 `patterns` |
| `table-view.css` | 空表格时隐藏「清除筛选」的规则进 `patterns`，其余进 `components` |
| `admin.css` | 窄屏行操作单元格的 `width: 100% !important` 进 `components`，其余进 `shell` |
| `richtext.css` | Jodit 覆盖在层外，其余进 `components` |

层外只有登记过的例外：

| 例外 | 原因 |
| --- | --- |
| `[x-cloak]` | 进 `foundation` 会压过 `patterns` 里查询筛选区的 `display: grid !important`，查询卡片在 Alpine 启动前整块消失 |
| `layout.css` 与 `tables.css` 的 `@property` | 登记全局变量，不参与层叠 |
| `richtext-theme.css` 整个文件、`richtext.css` 的 Jodit 段 | Jodit 与 Ace 自己的样式不在任何层里，覆盖规则进层就失效 |

**`!important` 的胜负**：层内的压过层外的，低层的压过高层的。两条 `!important` 可能落在同一元素时，要放进同一层，再靠选择器权重取胜。现有 26 处按这条核对过，胜负与加层前一致。

外观比对用浏览器用例产生的 535 份页面片段和 1 个登录页，共 37087 个元素，在 1440 宽亮色、390 宽暗色、1000 宽从右到左加减少动态三种条件下，逐元素比较计算样式，并强制悬停、按下、焦点、禁用和随机组合的属性状态。按需样式的加载次序取两种：外壳先到，这是后台页面的实际次序；外壳后到。另按全部 3254 条选择器造出结构，套上源码里出现过的类组合，比较每个属性由哪条规则取胜。

- 源码会输出的状态里，肉眼可见的部分没有差异，只有一处例外：已启用的「高级筛选」按钮改成给按钮变量赋值，若被禁用或忙碌，会显示禁用或忙碌外观。
- 比对查出两处原来靠后加载取胜的组件规则：代码编辑器的选区底色，以及手机宽度下验证码格的字号。它们会被 `admin.css` 的宽选择器盖住，所以让 `admin.css` 排除这两个类。
- 片段来自用例，不是整张后台页面；没有启动服务逐页走查。

### 5.4 始终加载的样式

26 个样式文件每页都加载，清单与次序只写在 `src/page/style_bundle.rs`：

```text
tokens  tokens-components  motion  route-skeleton  route-skeleton-form  livecell
input  field-shell  components  tag  layouts  surface  buttons  button-loading
collections  tables  infolist  widget  actions  notification  color  button-variants
layout  slots  table-tools  fly-table-ux
```

其余 80 个由 Rust 组件按需登记，都排在这 26 个之后。

- **次序就是胜负。** 同一层里权重相同的规则靠先后取胜。`layouts` 在 `surface` 之前，外框才盖得过无框的基础样式；`slots` 在 `buttons` 之后，复制反馈的颜色才盖得过禁用链接的颜色；熔接控件组写在 `layout` 里，才盖得过按钮的圆角。
- **从始终加载挪到按需之前，先查谁在用。** 跳转占位在来源页上直接输出分节、栅格、向导和页签的类，目标页的样式那时不一定已加载。所以分节、栅格与向导的基础形态留在 `layouts.css`，页签容器的排布留在 `surface.css`。
- **共用别人的类时，自己登记那份样式。** 例如侧栏底部的收起键套用导航条目的类，要登记 `panel-navigation.css`。

### 5.5 规则收回与嵌套

| 组 | 收回 | 嵌套 |
| --- | --- | --- |
| 按钮与浮层 | 已完成 | 已完成 |
| 表单字段 | 已完成 | 已完成 |
| 容器与展示 | 已完成 | 已完成，`layout.css`、`split.css`、`timeline.css` 留给第 7 步 |
| 表格与筛选 | 未开始 | 已完成 |
| 外壳与页面 | 未开始 | 已完成 |

收回后，其他组件和应用都通过变量调整外观，名单见[用变量调整组件](../../crates/livecell/docs/SDUI.md#用变量调整组件)。变量按三种写法分工：

- **档位变量**由组件自己按尺寸或外观赋值，如 `--kxed-button-tier-height`、`--kxed-surface-pad-size`。
- **对外变量**组件从不赋值，读取时以档位变量为默认值，如 `var(--kxed-surface-pad, var(--kxed-surface-pad-size))`。
- **框架内部调整某一个容器时写档位变量。** 对外变量会继承，写在详情页的外层容器上，里面分节的内边距也会一起变。

`--kxed-button-px` 与 `--kxed-close-size` 暂时只能写在按钮和关闭键元素上，因为字段档位和别的组件还在直接使用这两个名字。

改动前后逐条展开全部样式，比较每条规则的层、条件、选择器、优先级与声明。只有收回涉及的规则有变化，嵌套没有改变任何选择器的优先级。

## 6. 构建与加载

### 6.1 产物留在 `assets/`

`web/` 放源码，构建结果写回 `assets/`，文件名不变，样式原样复制。这样做的好处是下列内容不用改：

- 资源地址，以及浏览器端按 `assets/kxed-*.js` 写死的判断。
- `livecell.assets.local_dir` 的覆盖文件名。
- 第三方许可证检查、350 行豁免和产物一致性检查，它们都以 `assets/` 为准。
- 首屏脚本体积统计，它按 `runtime.js` 和 `kxed-*.js` 识别文件。
- 发布 crate 时包含的文件。只需在 `exclude` 里用 `web/**` 换掉旧的前端源码目录。

实验把 `browser/` 换到另一目录、用同一套配置打包，9 个脚本包去掉 source map 注释后与仓库里的文件逐字节一致。

`assets/` 必须留在仓库里：下游从 git 依赖编译 kxed，编译时不运行 Node。

### 6.2 为什么现在不拆共享模块

拆成 ES 模块加共享文件，脚本压缩后从 570 KB 降到 498 KB，gzip 后从 180 KB 降到 163 KB。按现有机制直接换会加载失败：

- 模块之间用相对路径引用，如 `./errors-BStp_Sah.js`。每个文件的地址带自己的哈希，相对路径会指到不存在的地址。
- 浏览器端靠 `document.currentScript` 标记脚本已就绪，它在模块里是空值，加载会被判为失败。
- Alpine 启动后不允许再装入模块脚本。
- 资源放在跨域 CDN 时，模块脚本要求 CDN 返回跨域许可，普通脚本不要求。
- 仓库规则要求 `runtime.js` 保持单入口单包。

要做就先改资源地址规则和浏览器端登记逻辑，单独立项。收益是 gzip 后少 17 KB，不影响本文的目录和分层。

### 6.3 两类必须保持特殊的脚本

- **主题脚本**要在首屏绘制前同步执行，不能延后，否则会闪屏。它由 `entries/theme.ts` 打包成 `theme.js`，与运行时共用同一个取值函数：先看用户保存的选择，再看 `data-kxed-default-theme`，都没有就跟随系统。默认配色由 Rust 写在 `<html>` 和脚本标签上。它还负责密码显隐和防重复提交，没有加载 `runtime.js` 的账户页依赖它。
- **时区脚本**没有拼接内容，可以直接移到 `web/`。

### 6.4 内联样式

列宽、进度、颜色、尺寸这类运行时数值必须写在 HTML 上，Alpine 启动前防闪烁的 `display:none` 也要保留。只移走固定外观，主要是 `crates/plugins` 里应用启动页的 14 处和 `checkbox_list` 的 3 处。

### 6.5 开发方式

目标是改样式不编译 Rust：用 Vite 开发服务器打开 Rust 导出的 HTML 样本。`form_shapes.rs` 已经把 17 种表单页固定成样本供浏览器用例使用，可以按同样方式扩展。

样本脱离服务端后，哪些交互还能正常工作，待验证。先用按钮、菜单和表单三个样本试一次，再决定投入。

### 6.6 工具分工

全部来自已安装的 `vite-plus`，入口统一是 `vp`。

| 工作 | 工具 | 现在 | 目标 |
| --- | --- | --- | --- |
| 打包 | `vp pack` | 已用，10 个入口 | 不变 |
| 格式化 | Oxfmt，`vp fmt` | 已用于 TypeScript、测试和样式；样式用双引号，其余用单引号 | 不变 |
| 代码检查 | Oxlint，`vp lint` | 已用，带类型信息，含依赖方向、循环引用和写法规则，警告也算失败 | 不变 |
| 类型检查 | `vp check` | 已用，测试是 `.mjs`，不在范围内 | 测试改成 TypeScript 后一并检查 |
| 测试 | Vitest，`vp test` | 已用，121 个测试文件自己启动浏览器 | 分成逻辑测试和浏览器测试两组 |
| 任务入口 | `vp run` | `bundle` 依次打包和复制，不缓存，因为产物写在工程目录之外 | 不变 |
| 开发预览 | `vp dev` | 未用 | 待验证，见 6.5 |

推送改动包含 `web/` 时，钩子运行 `vp check`。远端 CI 再加上 `vp test run` 和重新打包比对，完整门禁另跑启动真实服务的测试。

不交给它们的工作：

- **样式规则检查**。Oxlint 不检查 CSS，设计变量、断点和逻辑属性继续由 `cargo xtask code-shape` 检查。
- **启动真实服务的测试**。服务由 Rust 启动，Vitest 只负责执行用例。
- **产物与源码是否一致**。继续由 `cargo xtask gate` 重新打包后比对。

Vitest 自带的浏览器模式需要新增 `@vitest/browser-playwright`。现有的浏览器夹具按生产顺序加载脚本并带上安全策略，换过去能否保持同样的条件待验证，在此之前继续使用现有夹具。

## 7. 迁移步骤

各步分别提交，做完删除旧文件。

| 步骤 | 状态 | 内容 | 涉及范围 | 风险 |
| --- | --- | --- | --- | --- |
| 1. 搬源码 | 已实施 | 建 `web/`，搬 `browser/`、手写样式和脚本、`e2e/`，构建写回 `assets/`；合并两份核心样式清单 | 199 个 TypeScript 文件、106 个样式文件、240 个测试文件；`tools/xtask` 的样式检查范围 | 低，产物不变 |
| 2. 按功能归目录、统一写法 | 已实施 | 源码和测试按功能归目录，拆开混合职责的文件，解开反向依赖，跨目录导入改用别名；按 4.3、4.4 统一类、函数和监听撤销的写法；依赖方向与写法规则都由 `vp check` 检查 | 全部 TypeScript 与测试文件 | 中 |
| 3. 样式分层 | 已实施 | 全部样式按文件进层，外观不变，结果见 5.3 | 106 个样式文件 | 低 |
| 4. 样式归目录 | 已实施 | 样式文件搬进各自的组件目录并纳入格式化，文件名与外观不变 | 106 个样式文件 | 低 |
| 5. 拆混合文件 | 已实施 | 跨组件的样式拆回各自的归属文件，新建 `input.css`、`tag.css`、`button-variants.css`，删掉三个混合文件与没人用的旧类；分节与分组的样式改为始终加载，结果见 5.4 | 36 个样式文件（改 30、删 3、新增 3）、始终加载的清单、5 个布局组件与 `Builder` 的样式登记 | 中 |
| 6. 规则收回与嵌套 | 部分实施 | 分散的规则收回归属文件，改成嵌套写法。按钮浮层、字段、容器三组已完成收回与嵌套，表格筛选与外壳两组已完成嵌套、尚未收回，结果见 5.5 | 185 个多处定义的类 | 高 |
| 7. 用新特性简化 | 未开始 | 用门槛内的特性简化样式与脚本：容器查询的列数变量、`:has()` 表达错误态、方向变量、滚动锁交给样式、全局 `[hidden]` 规则、`subgrid`、表头整体吸顶、`dvh` 等 | 样式与相关脚本 | 中 |
| 8. 弹窗背景锁定与 `<dialog>` | 未开始 | 打开弹窗时锁住背景操作，改用原生 `<dialog>` | 弹窗与抽屉 | 中 |
| 9. 浮层进顶层 | 未开始 | 锚点浮层用 Popover 进入浏览器顶层 | 锚点浮层 | 中，服务端更新页面时移动节点会关掉浮层 |
| 10. 清出 Rust 里的前端代码 | 部分实施 | 主题脚本已合并，选择器表达式已改成组件方法；其余组件的赋值、条件求值、时区脚本与固定内联样式未开始 | 约 65 处赋值与状态，另有 81 处拼接和 34 处条件逐处判断 | 中 |
| 11. 契约 | 未开始 | 用一个组件验证生成流程，通过后推广 | 约 2200 处类名 | 输出不变，工作量待验证 |
| 12. 岛屿状态 | 未开始 | 补加载中、失败和参数类型 | `islands.ts`、图表驱动 | 低 |
| 13. 测试与脚本改成 TypeScript | 未开始 | 测试与脚本全部改成 TypeScript，纳入类型检查；新增开发依赖 `@types/node` | 240 多个测试文件，严格模式下约 8900 处类型错误；构建脚本、lint 规则和手写脚本 | 低，工作量大 |

第 13 步之前，测试保持 `.mjs`。

### 7.1 验收

| 步骤 | 验收 |
| --- | --- |
| 1 | 9 个脚本包和全部样式与改动前逐字节一致；在新目录里故意写错一处样式，检查必须报错 |
| 2 | 用例数量不减少，断言不放宽；反向引用、`private` 与构造参数属性的样例被 `vp check` 拦下 |
| 3、5、6、7 | 按 5.1 的方法比较全部后台页面的静态外观，以及悬停、焦点、加载、打开浮层、亮暗与手机宽度；差异逐条确认 |
| 4 | 搬目录后产物逐字节一致；格式化后计算样式不变 |
| 8 | 弹窗打开时背景不能操作；键盘操作、焦点返回和点击外部关闭正常 |
| 9 | 浮层不被祖先裁切；服务端刷新后打开状态保持 |
| 10 | 受影响组件的键盘操作、焦点返回、点击外部关闭，以及服务端刷新后的状态保持；首屏不闪烁 |
| 11 | 渲染输出不变，生成文件与仓库一致 |
| 12 | 驱动缺失、加载失败和挂载报错时，页面都显示错误 |
| 13 | 用例数量不减少，断言不放宽；`vp check` 覆盖全部测试文件且没有错误 |

第 1 步要特别核对样式检查。`css_tokens.rs`、`css_logical.rs`、`css_media.rs` 按目录前缀筛选文件，范围没改对时不会报错，而是什么都不检查。

### 7.2 对下游的影响

已核对的下游应用没有直接写 Alpine。会受影响的是样式步骤，即第 3 到第 7 步：

- 两个应用用自己的 CSS 覆盖框架的表格页签、分节和栅格。按 5.1 的方法测了这两个应用的 9 个页面，静态外观没有差异；悬停和选中切换没有测，升级时要走查。
- 应用源码里有 234 处直接使用 `kxed-` 类名，类名保留后不用改。
- 应用使用的 `style!`、`script!`、`AssetSource`、`ADMIN_STYLE` 和 `registerIsland` 都保持不变。

## 8. 待验证事项

| 事项 | 影响 | 怎么验证 |
| --- | --- | --- |
| 完整后台页面加层后的外观 | 第 3 步的结论是否覆盖整页 | 用 5.1 的方法比较真实后台的列表、表单、弹窗、下拉与富文本页面 |
| HTML 样本脱离服务端能否预览交互 | 6.5 的开发方式是否成立 | 按钮、菜单、表单三个样本 |
| 类名与参数能否从 Rust 生成 | 第 11 步是否推广 | 用一个组件走完整条流程 |
| 如何只检查内置组件的表达式 | 第 10 步能否防止倒退 | 给内置组件单独的写入入口 |
| 81 处拼接表达式的去向 | 第 10 步的工作量 | 逐处阅读 |
| Vitest 浏览器模式能否保持现有夹具的加载顺序和安全策略 | 121 个测试文件是否换用它 | 先迁移一个用例对比，再确认新增依赖 |
