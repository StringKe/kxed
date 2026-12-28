import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, PAGE_CSP } from './support/real-browser.mjs'

const THEME_SCRIPT = readFileSync(fileURLToPath(new URL('../../../assets/theme.js', import.meta.url)), 'utf8')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('account login page without runtime blocks rapid double-click submit via theme.js and lands on dashboard instead of 403', async () => {
  const initialCsrf = 'a'.repeat(64)
  let activeCsrf = initialCsrf
  let loginPosts = 0

  const server = createServer((req, res) => {
    const url = new URL(req.url || '/', 'http://127.0.0.1')
    if (url.pathname === '/_livecell/assets/theme.js' && req.method === 'GET') {
      res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8' })
      res.end(THEME_SCRIPT)
      return
    }
    if (url.pathname === '/account/login' && req.method === 'GET') {
      res.writeHead(200, {
        'content-type': 'text/html; charset=utf-8',
        'content-security-policy': PAGE_CSP,
      })
      res.end(`<!doctype html><html><head><meta charset="utf-8"><script src="/_livecell/assets/theme.js"></script></head><body>
        <form method="post" action="/account/login" data-kxed-submit-guard="true" class="kxed-account-form">
          <input type="hidden" name="csrf" value="${initialCsrf}">
          <input name="username" value="alice" required>
          <input type="password" name="password" value="secret" required>
          <button id="login-submit" type="submit" class="kxed-button kxed-color-primary">登录</button>
        </form>
      </body></html>`)
      return
    }
    if (url.pathname === '/account/login' && req.method === 'POST') {
      loginPosts += 1
      let raw = ''
      req.on('data', (chunk) => (raw += chunk))
      req.on('end', () => {
        const params = new URLSearchParams(raw)
        if (params.get('csrf') !== activeCsrf) {
          res.writeHead(403, { 'content-type': 'text/html; charset=utf-8' })
          res.end('<!doctype html><html><body><p role="alert">页面已过期，请刷新页面后重新提交</p></body></html>')
          return
        }
        setTimeout(() => {
          activeCsrf = 'b'.repeat(64)
          res.writeHead(303, { location: '/dashboard' })
          res.end()
        }, 150)
      })
      return
    }
    if (url.pathname === '/dashboard' && req.method === 'GET') {
      res.writeHead(200, {
        'content-type': 'text/html; charset=utf-8',
        'content-security-policy': PAGE_CSP,
      })
      res.end('<!doctype html><html><body><h1>已登录面板</h1></body></html>')
      return
    }
    res.writeHead(404)
    res.end()
  })

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const { port } = server.address()
  const origin = `http://127.0.0.1:${port}`

  const context = await browser.newContext()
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

  try {
    await page.goto(origin + '/account/login')
    await page.click('#login-submit', { noWaitAfter: true })
    await page.click('#login-submit', { noWaitAfter: true, force: true })
    await page.waitForURL(origin + '/dashboard', { timeout: 5000 })
    const bodyText = await page.textContent('body')
    assert.ok(bodyText.includes('已登录面板'), `expected dashboard, got: ${bodyText}`)
    assert.ok(!bodyText.includes('页面已过期'), `unexpected 403 page: ${bodyText}`)
    assert.equal(loginPosts, 1, `expected exactly 1 login POST, got ${loginPosts}`)
    const csp = await page.evaluate(() => window.__kxedCsp || [])
    assert.deepEqual([...failures, ...csp], [])
  } finally {
    await context.close()
    server.closeAllConnections?.()
    await new Promise((resolve) => server.close(resolve))
  }
}, 15_000)

test('theme.js and affordancesPlugin loaded together allow the first submit and block the second', async () => {
  const body = `
    <form id="acct" class="kxed-account-form" data-kxed-submit-guard="true" action="#submitted">
      <button id="acct-btn" type="submit" class="kxed-button">Submit</button>
    </form>`
  const opened = await openPage(browser, body, {
    head: '<script src="/theme.js"></script>',
    files: { '/theme.js': { type: 'text/javascript', body: THEME_SCRIPT } },
  })
  try {
    const result = await opened.page.evaluate(() => {
      const acct = document.getElementById('acct')
      const btn = document.getElementById('acct-btn')
      const fire = () => {
        const ev = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: btn })
        acct.dispatchEvent(ev)
        return !ev.defaultPrevented
      }
      const first = fire()
      const second = fire()
      const pageshow = new Event('pageshow')
      Object.defineProperty(pageshow, 'persisted', { value: true })
      window.dispatchEvent(pageshow)
      const afterPageshow = fire()
      return { first, second, afterPageshow }
    })
    assert.deepEqual(result, { first: true, second: false, afterPageshow: true })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
