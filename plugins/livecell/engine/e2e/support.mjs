import { createRequire } from 'node:module'
import { chromium } from 'playwright-core'

const require = createRequire(import.meta.url)
const AXE = require.resolve('axe-core/axe.min.js')

export const MODES = [
  { name: 'light', colorScheme: 'light', viewport: { width: 1280, height: 800 } },
  { name: 'dark', colorScheme: 'dark', viewport: { width: 1280, height: 800 } },
  { name: 'mobile', colorScheme: 'light', viewport: { width: 375, height: 812 } },
]

// 由 `cargo xtask browser-regression` 启动 livecell-foundation 后注入；单独运行时同样要先起示例进程。
export function baseUrl() {
  const url = process.env.KXED_BROWSER_BASE_URL
  if (!url) throw new Error('KXED_BROWSER_BASE_URL is not set; run cargo xtask browser-regression')
  return url.replace(/\/$/, '')
}

export function launch() {
  const executablePath = process.env.KXED_BROWSER_CHROME
  return chromium.launch(executablePath ? { executablePath } : { channel: 'chrome' })
}

// 每个页面独立 context：主题、视口与 cookie 互不影响。失败信号来自 pageerror、console error 与 livecell:error 三处。
export async function open(browser, path, mode) {
  const context = await browser.newContext({ viewport: mode.viewport, colorScheme: mode.colorScheme })
  const page = await context.newPage()
  const failures = []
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
    window.__kxedE2e = { errors: [], connected: new Promise((resolve) => window.addEventListener('livecell:connected', () => resolve(true), { once: true })) }
    window.addEventListener('livecell:error', (event) => window.__kxedE2e.errors.push(String((event.detail && event.detail.message) || event.detail)))
  })
  const response = await page.goto(baseUrl() + path)
  if (!response || response.status() !== 200) throw new Error(`${path} returned HTTP ${response && response.status()}`)
  await page.waitForFunction(() => window.__kxedE2e.connected, null, { timeout: 10_000 })
  return {
    page,
    failures: async () => [...failures, ...(await page.evaluate(() => window.__kxedE2e.errors)).map((error) => `livecell:error: ${error}`)],
    close: () => context.close(),
  }
}

export async function axe(page) {
  await page.addScriptTag({ path: AXE })
  const result = await page.evaluate(() => window.axe.run(document, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] }, resultTypes: ['violations'] }))
  return result.violations.map((violation) => ({ id: violation.id, impact: violation.impact, nodes: violation.nodes.map((node) => ({ target: node.target.join(' '), html: node.html.slice(0, 160), data: node.any[0]?.data ?? null, summary: node.failureSummary })) }))
}

export async function horizontalOverflow(page) {
  return page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
}
