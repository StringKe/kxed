# @kxed/fluent

在浏览器、WebView 和小游戏里使用与 kxed 服务端相同的 [Fluent](https://projectfluent.org/) 文案。文案可以随程序打包，也可以由服务端发布后直接换上，不必重新发布客户端。

```bash
npm install @kxed/fluent@alpha
```

核心不依赖界面框架。Solid 用 `@kxed/fluent/solid`，Pixi 文字节点用 [`bindFluentText`](../game/pixi/README.md#显示多语言文字)，小游戏直接用 [`createGameI18n`](../game/core/README.md#多语言文案)。

## 快速接入

```ts
import { createFluentI18n } from '@kxed/fluent'

export const i18n = createFluentI18n({
  locale: 'zh-CN',
  defaultLocale: 'en',
  resources: {
    en: 'cart = { $count ->\n    [one] One item\n   *[other] { $count } items\n}',
    'zh-CN': 'cart = { $count } 件商品',
  },
  onIssue: (issue) => console.warn(issue.kind, issue.locale, issue.key),
})

i18n.t('cart', { count: 2 })
```

结果是「2 件商品」。`resources` 适合首屏文案。其余语言用 `loader` 按需加载，它返回 FTL 文本，也可以直接返回 Vite 的 `import('./locales/en.ftl?raw')`。没有这种语言时返回 `null`。

- 查找顺序是请求语言、逐段去掉末尾子标签的上级语言、`defaultLocale`、`en`，都没有时返回键名。缺键和插值出错交给 `onIssue`，同一语言的同一个键只报一次。
- `NUMBER` 和 `DATETIME` 的选项与[服务端](../../crates/i18n/README.md#数字金额与日期)相同。两端跑同一份[对照样例](../../crates/i18n/src/tests/conformance.json)。样例之外的语言和格式取决于浏览器自带的 `Intl` 数据，措辞可能与服务端略有差别。
- 数字缺省按语言自己的习惯输出，同一种语言在不同浏览器里可能不同。界面固定用 `0-9`，或页面由服务端渲染时，传 `numberingSystem: 'latn'`。它只影响参数，FTL 里直接写的数字照原样格式化。
- `t` 返回纯文本，不做 HTML 转义。从右到左的语言会在变量两侧插入不可见的方向隔离符，纯数字除外，比较或复制文本时要考虑它们。
- 键名只能用字母、数字、`-` 和 `_`，以字母开头，不能带点。

切换语言用 `await i18n.setLocale(tag)`。需要和图片等资源同时换上时，用 `prepare(tag)` 准备好，再调用返回值的 `commit()`。准备期间又切了别的语言时，`isStale()` 返回 `true`，`commit()` 返回 `false`。

## 只用目录或语言匹配

不需要加载、切换和订阅时，例如在构建脚本或 Worker 里拼文案，直接用 `FluentCatalog`。它只管按语言存文案和取文案。

```ts
import { FluentCatalog, fallbackChain, parseLocale } from '@kxed/fluent'

const catalog = new FluentCatalog({ defaultLocale: 'en', numberingSystem: 'latn' })
catalog.add('en', 'title = Orders')
catalog.add('zh-CN', 'title = 订单')

const locale = parseLocale('zh_cn') ?? 'en'
catalog.format(locale, 'title')
fallbackChain('zh-Hant-TW', 'en')
```

`parseLocale` 把 `zh_cn` 规范成 `zh-CN`，非法标签返回 `undefined`。`fallbackChain` 返回查词顺序，这里是 `zh-Hant-TW`、`zh-Hant`、`zh`、`en`。`catalog.get` 查不到返回 `undefined`，`catalog.format` 查不到返回键名并上报一次。

## 构建时检查译文

运行时会跳过写错的条目，界面只会显示别的语言或键名。构建脚本或测试里用 `@kxed/fluent/check` 提前拦下：

```ts
import { checkTranslations } from '@kxed/fluent/check'

const problems = checkTranslations(en, { hi, ur })
if (problems.length > 0) throw new Error(JSON.stringify(problems, null, 2))
```

它列出缺的键、多出的键和变量不一致的键，语法错误和重复键直接抛 `SyntaxError`。`readMessages(ftl)` 逐条给出键、正文和变量名，可用于翻译流程。这个入口带完整的语法解析器，不要打进页面。

## 在 Solid 里使用

```tsx
import { FluentProvider, createSolidFluent, useFluent } from '@kxed/fluent/solid'
import { i18n } from './i18n'

const fluent = createSolidFluent(i18n)

function Cart(props: { count: number }) {
  const { t, dir } = useFluent()
  return <p dir={dir()}>{t('cart', { count: props.count })}</p>
}

export const App = () => (
  <FluentProvider value={fluent}>
    <Cart count={2} />
  </FluentProvider>
)
```

换语言、换参数、换上新文案时只更新用到的文字，节点不重建。服务端渲染时每个请求创建自己的实例。`createSolidFluent` 返回 `SolidFluent`，除 `t` 和 `dir` 外还有 `locale`、`has` 和 `dispose`。`dispose` 只停止跟踪，不释放传入的实例。

## 换上服务端发布的文案

服务端用 [`publish_messages`](../../crates/plugins/docs/I18N.md#发布客户端文案) 发布，客户端用 `createDeliveryMessages` 读取。

```ts
import { createDeliveryMessages, createFluentI18n } from '@kxed/fluent'

declare const PUBLIC_KEY: string
declare const CLIENT_BUILD: number

const i18n = createFluentI18n({
  locale: 'en',
  resources: { en: 'title = Shop' },
  updates: createDeliveryMessages({
    channelUrl: 'https://example.com/_delivery/updates/shop/stable',
    publicKeyBase64: PUBLIC_KEY,
    clientBuild: CLIENT_BUILD,
    storage: {
      get: (key) => localStorage.getItem(key),
      set: (key, value) => localStorage.setItem(key, value),
      remove: (key) => localStorage.removeItem(key),
    },
  }),
})

await i18n.restoreMessages()
void i18n.updateMessages()
```

`restoreMessages` 只读本机缓存，放在首屏渲染之前，重启后不会先闪一下旧文字。`updateMessages` 访问网络，由应用决定时机，例如启动后、回到前台时，或收到服务端推送时。

| 情况 | 结果 |
| --- | --- |
| 有新文案 | 返回 `updated`，界面立即更新。只下载当前语言和回退语言的文件 |
| 已是最新，或从没发布过 | 返回 `current` 或 `none` |
| 断网、签名或内容不符、构建号比正在用的旧 | 返回 `failed` 和 `reason`，正在显示的文案不变 |
| 文案不适用于当前客户端构建号 | 返回 `failed`，`reason` 是 `client_out_of_range`，使用自带文案 |
| 切换语言时云端文件没下载成 | 先用自带文案，下一次 `updateMessages` 补上 |

每次发布都整体替换上一次发布的文案，没写进来的键回到自带文案。发布的文案可以引用自带的术语和消息。

使用前确认三件事：

- `crypto.subtle` 只在 HTTPS、`localhost` 等安全环境里可用。
- 页面与 Delivery 不同源时，服务端要允许该来源跨域读取。Capacitor 和 Tauri 的页面通常属于这种情况。
- 公钥写进程序包，不要从同一个服务端下载。

实现与边界见[更新测试](tests/updates.test.ts)、[与服务端的契约测试](tests/delivery_contract.test.ts)和 [Solid 测试](tests/solid.test.tsx)。
