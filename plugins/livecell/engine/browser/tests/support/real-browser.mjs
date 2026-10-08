import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright-core'
import { build } from 'vite-plus'

// 真实 Chrome 夹具：按生产顺序 Morph -> runtime -> Alpine CSP 构建加载，页面带与 REQUIRED_CSP 相同的头。
// runtime 从当前源码在内存里打包，不读 assets/runtime.js，测的永远是本次改动。
const ENGINE = fileURLToPath(new URL('../../../', import.meta.url))
const ORIGIN = 'http://kxed.test'
export const PAGE_CSP = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"

let runtime = null

function runtimeBundle() {
  runtime ??= build({
    configFile: false,
    logLevel: 'silent',
    root: ENGINE,
    build: { write: false, minify: false, target: 'es2017', rollupOptions: { input: ENGINE + 'browser/index.ts', output: { format: 'iife' } } },
  }).then((result) => (Array.isArray(result) ? result[0] : result).output.find((chunk) => chunk.type === 'chunk').code)
  return runtime
}

const vendor = (name) => readFileSync(ENGINE + 'assets/vendor/' + name, 'utf8')

export function launchBrowser() {
  const executablePath = process.env.KXED_BROWSER_CHROME
  return chromium.launch(executablePath ? { executablePath } : { channel: 'chrome' })
}

// files 是额外的同源资源（路径 -> { type, body, status }）；head 在三份脚本之前插入，application 在 Alpine 之后。
export async function openPage(browser, body, { head = '', application = '', files = {}, viewport, init } = {}) {
  const context = await browser.newContext(viewport ? { viewport } : {})
  const page = await context.newPage()
  const failures = []
  page.on('pageerror', (error) => failures.push(`pageerror: ${error.message}`))
  page.on('console', (message) => {
    if (message.type() === 'error' || message.type() === 'warning') failures.push(`${message.type()}: ${message.text()}`)
  })
  await page.addInitScript(() => {
    window.__kxedCsp = []
    document.addEventListener('securitypolicyviolation', (event) => window.__kxedCsp.push(`${event.violatedDirective} ${event.blockedURI}`))
  })
  if (init) await page.addInitScript(init)
  const scripts = { '/morph.js': vendor('alpine-morph.min.js'), '/runtime.js': await runtimeBundle(), '/alpine.js': vendor('alpine-csp.min.js') }
  const html = `<!doctype html><html><head><meta charset="utf-8">${head}<script defer src="/morph.js"></script><script defer src="/runtime.js"></script><script defer src="/alpine.js"></script>${application}</head><body>${body}</body></html>`
  await page.route(ORIGIN + '/**', (route) => {
    const path = new URL(route.request().url()).pathname
    if (scripts[path] !== undefined) return route.fulfill({ contentType: 'text/javascript', body: scripts[path] })
    const file = files[path]
    if (file) return route.fulfill({ status: file.status || 200, contentType: file.type, body: file.body })
    if (path === '/') return route.fulfill({ contentType: 'text/html', headers: { 'content-security-policy': PAGE_CSP }, body: html })
    return route.fulfill({ status: 404, body: '' })
  })
  await page.goto(ORIGIN + '/')
  await page.waitForFunction(() => window.$kxed !== undefined)
  await nextFrame(page)
  return {
    page,
    failures: async () => [...failures, ...(await page.evaluate(() => window.__kxedCsp)).map((violation) => `csp: ${violation}`)],
    close: () => context.close(),
  }
}

export function nextFrame(page) {
  return page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0))))
}

// x-show、$nextTick 与 x-show 的点击兼容显示分别在 microtask、调度器与动画帧里提交；
// 连续三帧读数不变才返回，机器繁忙时也不会读到半途的状态。
// selector 为空时读当前焦点元素的 id，否则读该元素是否有布局盒（x-show 隐藏时没有）。
export function settled(page, selector = '') {
  return page.evaluate(async (target) => {
    const read = () => (target ? document.querySelector(target).getClientRects().length > 0 : document.activeElement?.id || '')
    let last = read()
    for (let stable = 0; stable < 3;) {
      await new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0)))
      const now = read()
      stable = now === last ? stable + 1 : 0
      last = now
    }
    return last
  }, selector)
}
