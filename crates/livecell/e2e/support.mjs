import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { chromium } from 'playwright-core'

const require = createRequire(import.meta.url)
const AXE = readFileSync(require.resolve('axe-core/axe.min.js'), 'utf8')

// 与 kxed_livecell::REQUIRED_CSP 逐字一致：foundation 示例经 SecurityPlugin 下发它，页面在这条策略下不得有任何违规。
export const REQUIRED_CSP = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"

export const MODES = [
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

// 每个页面独立 context：主题、视口与 cookie 互不影响。失败信号来自 pageerror、console error、livecell:error、securitypolicyviolation 与文档响应缺少 REQUIRED_CSP 头。`prepare` 在首次导航之前拿到 context，用来装 route。
export async function open(browser, path, mode, prepare = async () => {}) {
  const context = await browser.newContext({ viewport: mode.viewport, colorScheme: mode.colorScheme, timezoneId: mode.timezoneId })
  await prepare(context)
  const page = await context.newPage()
  const failures = []
  // 浏览器发往服务端的全部 Livecell 报文：WebSocket 帧与 HTTP 回退的请求体，用例据此断言动作确实发出。
  const sent = []
  page.on('websocket', (socket) => socket.on('framesent', (frame) => sent.push(String(frame.payload))))
  page.on('request', (request) => {
    const body = request.method() === 'POST' ? request.postData() : null
    if (body) sent.push(body)
  })
  page.on('pageerror', (error) => failures.push(`pageerror: ${error.message}`))
  // 示例不提供 favicon，浏览器自动请求得到的 404 不是页面资源失败。
  const favicon = (url) => new URL(url).pathname === '/favicon.ico'
  page.on('response', (response) => {
    if (response.status() >= 400 && !favicon(response.url())) failures.push(`http ${response.status()}: ${response.url()}`)
  })
  page.on('console', (message) => {
    const url = message.location().url
    if (message.type() === 'error' && !(url && favicon(url))) failures.push(`console: ${message.text()}`)
  })
  await page.addInitScript(() => {
    window.__kxedE2e = { errors: [], violations: [], connected: new Promise((resolve) => window.addEventListener('livecell:connected', () => resolve(true), { once: true })) }
    window.addEventListener('livecell:error', (event) => window.__kxedE2e.errors.push(String((event.detail && event.detail.message) || event.detail)))
    document.addEventListener('securitypolicyviolation', (event) => window.__kxedE2e.violations.push(`${event.violatedDirective} ${event.blockedURI} ${event.sourceFile}:${event.lineNumber}`))
  })
  const response = await page.goto(baseUrl() + path)
  if (!response || response.status() !== 200) throw new Error(`${path} returned HTTP ${response && response.status()}`)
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
export async function within(opened, run) {
  try {
    await run(opened.page, opened)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

// 等到发出的报文里出现满足条件的一条，返回它。
export async function sentMessage(opened, predicate, timeout = 5_000) {
  const deadline = Date.now() + timeout
  for (;;) {
    const found = opened.sent.find(predicate)
    if (found) return found
    if (Date.now() > deadline) throw new Error(`no matching Livecell message among ${opened.sent.length} sent`)
    await opened.page.waitForTimeout(50)
  }
}

// `scope` 是可选的 CSS 选择器，只检查它选中的子树，例如一条刚改成已读的通知。
export async function axe(page, scope = null) {
  // addScriptTag 会插入内联 <script>，被页面的 script-src 'self' 拦下；evaluate 经 DevTools 协议执行，不受页面 CSP 约束。
  await page.evaluate(AXE)
  // 下拉与浮层带淡入：等有限次的动画与过渡结束，否则 color-contrast 取到的是半透明中途的颜色。
  await page.evaluate(async () => {
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    const finite = document.getAnimations().filter((animation) => animation.effect?.getComputedTiming().iterations !== Infinity)
    await Promise.allSettled(finite.map((animation) => animation.finished))
  })
  const result = await page.evaluate((selector) => window.axe.run(selector ? { include: [selector] } : document, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] }, resultTypes: ['violations'] }), scope)
  return result.violations.map((violation) => ({ id: violation.id, impact: violation.impact, nodes: violation.nodes.map((node) => ({ target: node.target.join(' '), html: node.html.slice(0, 160), data: node.any[0]?.data ?? null, summary: node.failureSummary })) }))
}

export async function horizontalOverflow(page) {
  return page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
}

// 把 token 解析成计算后的颜色，与控件的计算边框色同一种写法比较。
export function tokenColor(page, token) {
  return page.evaluate((name) => {
    const probe = document.body.appendChild(document.createElement('span'))
    probe.style.color = `var(${name})`
    const color = getComputedStyle(probe).color
    probe.remove()
    return color
  }, token)
}

// 订单列表行的删除：行已有「查看」与「编辑」时删除收进「More」菜单，经 Popconfirm 确认后行消失；宽屏与卡片布局同一条路径。
export async function deleteRow(page, row) {
  await row.getByRole('button', { name: 'More', exact: true }).click()
  await row.getByRole('menuitem', { name: 'Delete', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete', exact: true }).click()
  await row.waitFor({ state: 'detached' })
}

export const computed = (locator, property) => locator.evaluate((element, name) => getComputedStyle(element).getPropertyValue(name), property)
