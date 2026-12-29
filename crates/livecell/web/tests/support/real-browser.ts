import { readFileSync } from 'node:fs'
import { chromium, type Browser, type Page, type ViewportSize } from 'playwright-core'
import { build } from 'vite-plus'
import { expect } from 'vite-plus/test'
// 仓库根的 tests/repo/flags-layout.mjs 用 node 直接加载本文件，node 不补扩展名，所以这里和它引用的文件写全 .ts。
import { defined } from './defined.ts'
import { installPageHelpers } from './page-helpers.ts'
import { ASSETS, WEB } from './paths.ts'

declare global {
  interface Window {
    __kxedCsp: string[]
  }
}

export interface PageFile {
  type: string
  body: string | Buffer
  status?: number
}

export interface OpenPageOptions {
  head?: string
  application?: string
  files?: Record<string, PageFile>
  viewport?: ViewportSize
  init?: string | (() => unknown)
  runtime?: boolean
  richtext?: boolean
  stall?: string | RegExp
}

export type OpenedPage = Awaited<ReturnType<typeof openPage>>

// 真实 Chrome 夹具：按生产顺序 Morph -> runtime -> Alpine CSP 构建加载，页面带与 REQUIRED_CSP 相同的头。
// runtime 从当前源码在内存里打包，不读 assets/runtime.js，测的永远是本次改动。
const ORIGIN = 'http://kxed.test'
export const PAGE_CSP = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"

const bundles = new Map<string, Promise<string>>()

async function bundleEntry(entry: string) {
  const result = await build({
    configFile: false,
    logLevel: 'silent',
    root: WEB,
    build: { write: false, minify: false, target: 'es2022', rollupOptions: { input: WEB + entry, output: { format: 'iife' } } },
  })
  const built = Array.isArray(result) ? result[0] : result
  if (!('output' in built)) throw new Error(`打包 ${entry} 时进入了监听模式`)
  return defined(
    built.output.find((chunk) => chunk.type === 'chunk'),
    `${entry} 的产物`,
  ).code
}

// entry 是相对 web 目录的路径，同一 entry 在一个测试文件里只打包一次。
export function bundle(entry: string) {
  const known = bundles.get(entry)
  if (known) return known
  const built = bundleEntry(entry)
  bundles.set(entry, built)
  return built
}

const runtimeBundle = () => bundle('tests/support/runtime-entry.ts')
const BEFORE_ALPINE_BUNDLES = [
  ['/kxed-sdui-components.js', 'src/entries/sdui-components.ts'],
  ['/kxed-form-widgets.js', 'src/entries/form-widgets.ts'],
]
const RICHTEXT_BUNDLE = ['/kxed-richtext.js', 'src/entries/richtext.ts']
const AFTER_ALPINE_BUNDLES = [
  ['/kxed-table-grid.js', 'src/entries/table-grid.ts'],
  ['/kxed-passkey.js', 'src/entries/passkey.ts'],
  ['/kxed-upload.js', 'src/entries/upload.ts'],
  ['/kxed-ui-extras.js', 'src/entries/ui-extras.ts'],
  ['/kxed-clients.js', 'src/entries/clients.ts'],
]

const vendor = (name: string) => readFileSync(ASSETS + 'vendor/' + name, 'utf8')

/** 把打包好的样式放进 head。查点按尺寸的 axe 规则要看真实样式。 */
export const styles = (...names: string[]) => `<style>${['tokens.css', 'tokens-components.css', 'livecell.css', ...names].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

export async function launchBrowser() {
  const executablePath = process.env.KXED_BROWSER_CHROME
  if (executablePath) return chromium.launch({ executablePath })
  return chromium.launch().catch(() => chromium.launch({ channel: 'chrome' }))
}

// files 是额外的同源资源；head 在三份脚本之前插入，application 在 Alpine 之后。
// richtext 另加载富文本 bundle：它带着整个编辑器，打包慢，只有用到的页面才要。
export async function openPage(browser: Browser, body: string, { head = '', application = '', files = {}, viewport, init, runtime = true, richtext = false, stall }: OpenPageOptions = {}) {
  const beforeAlpine = richtext ? [...BEFORE_ALPINE_BUNDLES, RICHTEXT_BUNDLE] : BEFORE_ALPINE_BUNDLES
  const context = await browser.newContext(viewport ? { viewport } : {})
  await installPageHelpers(context)
  const page = await context.newPage()
  const failures: string[] = []
  page.on('pageerror', (error) => failures.push(`pageerror: ${error.message}`))
  page.on('console', (message) => {
    if (message.type() === 'error' || message.type() === 'warning') failures.push(`${message.type()}: ${message.text()}`)
  })
  await page.addInitScript(() => {
    window.__kxedCsp = []
    document.addEventListener('securitypolicyviolation', (event) => window.__kxedCsp.push(`${event.violatedDirective} ${event.blockedURI}`))
  })
  if (init) await page.addInitScript(init)
  const scripts: Record<string, string> = { '/runtime.js': await runtimeBundle(), '/alpine.js': vendor('alpine-csp.min.js') }
  if (runtime) {
    for (const [routePath, entry] of [...beforeAlpine, ...AFTER_ALPINE_BUNDLES]) {
      scripts[routePath] = await bundle(entry)
    }
  }
  const beforeTags = runtime ? ['<script defer src="/runtime.js"></script>', ...beforeAlpine.map(([p]) => `<script defer src="${p}"></script>`)].join('') : ''
  const afterTags = runtime ? AFTER_ALPINE_BUNDLES.map(([p]) => `<script defer src="${p}"></script>`).join('') : ''
  const html = `<!doctype html><html lang="en"><head><meta charset="utf-8">${head}<title>kxed fixture</title>${beforeTags}<script defer src="/alpine.js"></script>${afterTags}${application}</head><body>${body}</body></html>`
  await page.route(ORIGIN + '/**', (route) => {
    const path = new URL(route.request().url()).pathname
    if (scripts[path] !== undefined) return route.fulfill({ contentType: 'text/javascript', body: scripts[path] })
    const file = files[path]
    if (file) return route.fulfill({ status: file.status ?? 200, contentType: file.type, body: file.body })
    if (path === '/') return route.fulfill({ contentType: 'text/html', headers: { 'content-security-policy': PAGE_CSP }, body: html })
    return route.fulfill({ status: 404, body: '' })
  })
  // 匹配 stall 的请求永远不回应，用来走超时路径。
  if (stall) await page.route(stall, () => {})
  await page.goto(ORIGIN + '/', stall ? { waitUntil: 'domcontentloaded' } : {})
  if (runtime) await page.waitForFunction(() => window.$kxed !== undefined)
  await nextFrame(page)
  return {
    page,
    failures: async () => [...failures, ...(await page.evaluate(() => window.__kxedCsp)).map((violation) => `csp: ${violation}`)],
    close: () => context.close(),
  }
}

export function nextFrame(page: Page) {
  return page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0))))
}

// x-show 与 $nextTick 的提交晚于事件几个 task，繁忙时晚多少帧没有上限，所以轮询到期望读数为止，超时报告最后一次读数。
// selector 为空时读当前焦点元素的 id，否则读该元素是否有布局盒（x-show 隐藏时没有）。
export async function expectReached(page: Page, selector: string, expected: string | boolean, limit = 4_000) {
  const last = await page.evaluate(
    async ({ target, wanted, budget }) => {
      const read = () => (target ? window.element(target).getClientRects().length > 0 : (document.activeElement?.id ?? ''))
      const deadline = performance.now() + budget
      while (read() !== wanted && performance.now() < deadline) await new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0)))
      return read()
    },
    { target: selector, wanted: expected, budget: limit },
  )
  expect(last, `${selector === '' ? '焦点' : selector} 在 ${limit}ms 内没有变成 ${expected}`).toBe(expected)
}
