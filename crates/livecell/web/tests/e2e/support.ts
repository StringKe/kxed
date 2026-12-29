import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import type axeCore from 'axe-core'
import { chromium, type Browser, type BrowserContext, type BrowserContextOptions, type Cookie, type Locator, type Page, type ViewportSize } from 'playwright-core'
import { expect, inject } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { installPageHelpers } from '#tests/page-helpers'

declare global {
  interface Window {
    __kxedE2e: { errors: string[]; violations: string[]; connected: Promise<boolean> }
    axe: typeof axeCore
  }
}

export type SeedAccount = 'alice' | 'bob' | 'carol' | 'olivia'

declare module 'vitest' {
  interface ProvidedContext {
    /** global-setup.ts 给每个种子账户登录一次的结果：登录 cookie 与登录后的落点。 */
    signedIn: Record<SeedAccount, { cookies: Cookie[]; home: string }>
  }
}

export interface Mode {
  name: string
  colorScheme: 'light' | 'dark'
  viewport: ViewportSize
  timezoneId?: string
  locale?: string
}

export type OpenedPage = Awaited<ReturnType<typeof open>>

const require = createRequire(import.meta.url)
const AXE = readFileSync(require.resolve('axe-core/axe.min.js'), 'utf8')

// 与 kxed_livecell::REQUIRED_CSP 逐字一致：foundation 示例经 SecurityPlugin 下发它，页面在这条策略下不得有任何违规。
export const REQUIRED_CSP = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"

export const MODES: Mode[] = [
  { name: 'light', colorScheme: 'light', viewport: { width: 1280, height: 800 } },
  { name: 'dark', colorScheme: 'dark', viewport: { width: 1280, height: 800 } },
  { name: 'mobile', colorScheme: 'light', viewport: { width: 375, height: 812 } },
]

// 由 `cargo xtask browser-regression` 启动 livecell-foundation 后注入；单独运行时同样要先起示例进程。
export function baseUrl() {
  const url = process.env.KXED_TEST_BROWSER_BASE_URL
  if (!url) throw new Error('KXED_TEST_BROWSER_BASE_URL is not set; run cargo xtask browser-regression')
  return url.replace(/\/$/, '')
}

export async function launch() {
  const executablePath = process.env.KXED_BROWSER_CHROME
  if (executablePath) return chromium.launch({ executablePath })
  return chromium.launch({ channel: 'chrome' }).catch(() => chromium.launch())
}

// fly-tenant 上的一页：独立 context，还没有登录。
export async function openFlyPage(browser: Browser, options: BrowserContextOptions = {}) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en', ...options })
  await installPageHelpers(context)
  const page = await context.newPage()
  return { context, page, close: () => context.close() }
}

// 在 fly-tenant 的登录页真实登录，等到离开登录页，返回登录请求的响应。
// 服务端按来源与用户名限流，300 秒内 10 次，成功也计数；只有会改写或结束会话的用例和新建的账户才调用它，其余用 signIn。
export async function login(page: Page, username: string, returnTo?: string) {
  const url = new URL('/account/login', process.env.KXED_TEST_FLY_BASE_URL)
  if (returnTo) url.searchParams.set('return_to', returnTo)
  await page.goto(url.href)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(defined(process.env.KXED_TEST_FLY_SEED_PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
  const [response] = await Promise.all([page.waitForResponse((candidate) => candidate.request().method() === 'POST' && new URL(candidate.url()).pathname === '/account/login'), page.locator('form button[type="submit"]').click()])
  if (response.status() === 429) throw new Error(`登录被限流：${username}`)
  if (response.status() !== 303) throw new Error(`${username} 登录失败：HTTP ${response.status()}`)
  await page.waitForURL((current) => !current.pathname.startsWith('/account/login'))
  return response
}

// 以种子账户打开一页，停在这个账户登录后的落点。全部用例共用 global-setup.ts 登录出来的同一个会话，
// 所以拿到它的用例不能退出登录、切换租户、模拟别人或改这个账户的密码：会话 ID 一换，其余用例全部掉线。
export async function signIn(browser: Browser, account: SeedAccount, options: BrowserContextOptions = {}) {
  const { cookies, home } = inject('signedIn')[account]
  const opened = await openFlyPage(browser, { ...options, storageState: { cookies, origins: [] } })
  await opened.page.goto(home)
  if (new URL(opened.page.url()).pathname.startsWith('/account/')) throw new Error(`${account} 共用的登录已失效，停在 ${opened.page.url()}`)
  return opened
}

// 每个页面独立 context：主题、视口与 cookie 互不影响。失败信号来自 pageerror、console error、livecell:error、securitypolicyviolation 与文档响应缺少 REQUIRED_CSP 头。`prepare` 在首次导航之前拿到 context，用来装 route。
export async function open(browser: Browser, path: string, mode: Mode, prepare: (context: BrowserContext) => Promise<unknown> = async () => {}) {
  const context = await browser.newContext({ viewport: mode.viewport, colorScheme: mode.colorScheme, timezoneId: mode.timezoneId, locale: mode.locale ?? 'en' })
  await installPageHelpers(context)
  await prepare(context)
  const page = await context.newPage()
  const failures: string[] = []
  // 浏览器发往服务端的全部 Livecell 报文：WebSocket 帧与 HTTP 回退的请求体，用例据此断言动作确实发出。
  const sent: string[] = []
  page.on('websocket', (socket) => socket.on('framesent', (frame) => sent.push(String(frame.payload))))
  page.on('request', (request) => {
    const body = request.method() === 'POST' ? request.postData() : null
    if (body) sent.push(body)
  })
  page.on('pageerror', (error) => failures.push(`pageerror: ${error.message}`))
  // 示例不提供 favicon，浏览器自动请求得到的 404 不是页面资源失败。
  const favicon = (url: string) => new URL(url).pathname === '/favicon.ico'
  page.on('response', (response) => {
    if (response.status() >= 400 && !favicon(response.url())) failures.push(`http ${response.status()}: ${response.url()}`)
  })
  page.on('console', (message) => {
    const url = message.location().url
    if (message.type() === 'error' && !(url && favicon(url))) failures.push(`console: ${message.text()}`)
  })
  await page.addInitScript(() => {
    window.__kxedE2e = { errors: [], violations: [], connected: new Promise((resolve) => window.addEventListener('livecell:connected', () => resolve(true), { once: true })) }
    window.addEventListener('livecell:error', (event) => {
      const { detail } = event as CustomEvent<{ message?: string } | null>
      window.__kxedE2e.errors.push(detail?.message ?? JSON.stringify(detail))
    })
    document.addEventListener('securitypolicyviolation', (event) => window.__kxedE2e.violations.push(`${event.violatedDirective} ${event.blockedURI} ${event.sourceFile}:${event.lineNumber}`))
  })
  const response = await page.goto(baseUrl() + path)
  if (response?.status() !== 200) throw new Error(`${path} returned HTTP ${response?.status()}`)
  const policy = response.headers()['content-security-policy']
  if (policy !== REQUIRED_CSP) failures.push(`content-security-policy: ${policy}`)
  await page.waitForFunction(() => window.__kxedE2e.connected, null, { timeout: 10_000 })
  return {
    page,
    sent,
    failures: async () => {
      const reported = await page.evaluate(() => window.__kxedE2e)
      return [...failures, ...reported.errors.map((error) => `livecell:error: ${error}`), ...reported.violations.map((violation) => `csp: ${violation}`)]
    },
    close: () => context.close(),
  }
}

// 交互用例的外壳：执行交互后整页不得留下任何失败信号，无论成败都关闭 context。
export async function within(opened: OpenedPage, run: (page: Page, opened: OpenedPage) => Promise<unknown>) {
  try {
    await run(opened.page, opened)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

// 等到发出的报文里出现满足条件的一条，返回它。
export async function sentMessage(opened: OpenedPage, predicate: (message: string, index: number) => boolean, timeout = 5_000) {
  const deadline = Date.now() + timeout
  for (;;) {
    const found = opened.sent.find(predicate)
    if (found) return found
    if (Date.now() > deadline) throw new Error(`no matching Livecell message among ${opened.sent.length} sent`)
    await opened.page.waitForTimeout(50)
  }
}

// `scope` 是可选的 CSS 选择器，只检查它选中的子树，例如一条刚改成已读的通知。
// 配色以主题取值为准，不另设对比度下限，所以关掉 color-contrast；其余 WCAG A/AA 规则照常检查。
export async function axe(page: Page, scope: string | null = null) {
  // addScriptTag 会插入内联 <script>，被页面的 script-src 'self' 拦下；evaluate 经 DevTools 协议执行，不受页面 CSP 约束。
  await page.evaluate(AXE)
  const result = await page.evaluate((selector) => window.axe.run(selector ? { include: [selector] } : document, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] }, rules: { 'color-contrast': { enabled: false } }, resultTypes: ['violations'] }), scope)
  return result.violations.map((violation) => ({ id: violation.id, impact: violation.impact, nodes: violation.nodes.map((node) => ({ target: node.target.join(' '), html: node.html.slice(0, 160), data: node.any[0]?.data ?? null, summary: node.failureSummary })) }))
}

export async function horizontalOverflow(page: Page) {
  return page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
}

// 把 token 解析成计算后的颜色，与控件的计算边框色同一种写法比较。
export function tokenColor(page: Page, token: string) {
  return page.evaluate((name) => {
    const probe = document.body.appendChild(document.createElement('span'))
    probe.style.color = `var(${name})`
    const color = getComputedStyle(probe).color
    probe.remove()
    return color
  }, token)
}

// 点开行上的删除：行操作放得下时删除平铺在行尾，放不下或在窄屏卡片里收进「More」菜单。
export async function openRowDelete(page: Page, row: Locator) {
  await row.waitFor()
  const inline = row.getByRole('button', { name: 'Delete', exact: true })
  if (await inline.isVisible()) return inline.click()
  await row.getByRole('button', { name: 'More', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Delete', exact: true }).click()
}

// 订单列表行的删除是破坏性操作，经 Modal 确认后行消失；宽屏与卡片布局同一条路径。
export async function deleteRow(page: Page, row: Locator) {
  await openRowDelete(page, row)
  await page.getByRole('dialog').getByRole('button', { name: 'Delete', exact: true }).click()
  await row.waitFor({ state: 'detached' })
}

export const computed = (locator: Locator, property: string) => locator.evaluate((element, name) => getComputedStyle(element).getPropertyValue(name), property)
