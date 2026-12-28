import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage, PAGE_CSP } from '#tests/real-browser'

let browser
let themeScript

beforeAll(async () => {
  browser = await launchBrowser()
  themeScript = await bundle('src/entries/theme.ts')
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('account login page without runtime blocks rapid double-click submit via theme.js and lands on dashboard instead of 403', async () => {
  const initialCsrf = 'a'.repeat(64)
  let activeCsrf = initialCsrf
  let loginPosts = 0
  // 登录请求等第二次点击落下才回应；按固定时长回应的话，机器忙时页面先跳走，第二次就点在下一页上。
  const { promise: clickedTwice, resolve: respond } = Promise.withResolvers()
  // 第二次点击等第一个请求到达服务端：更早的话浏览器会直接丢掉第一个请求，没有拦截也只收到一次。
  const { promise: posted, resolve: receive } = Promise.withResolvers()

  const server = createServer((req, res) => {
    const url = new URL(req.url || '/', 'http://127.0.0.1')
    if (url.pathname === '/_livecell/assets/theme.js' && req.method === 'GET') {
      res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8' })
      res.end(themeScript)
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
      receive()
      let raw = ''
      req.on('data', (chunk) => (raw += chunk))
      req.on('end', () => {
        const params = new URLSearchParams(raw)
        if (params.get('csrf') !== activeCsrf) {
          res.writeHead(403, { 'content-type': 'text/html; charset=utf-8' })
          res.end('<!doctype html><html><body><p role="alert">页面已过期，请刷新页面后重新提交</p></body></html>')
          return
        }
        void clickedTwice.then(() => {
          activeCsrf = 'b'.repeat(64)
          res.writeHead(303, { location: '/dashboard' })
          res.end()
        })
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
    // 第一次点击发出请求后，按选择器查找会等跳转结束，第二次点不下去；按坐标点不受影响。
    const button = await page.locator('#login-submit').boundingBox()
    const click = () => page.mouse.click(button.x + button.width / 2, button.y + button.height / 2)
    await click()
    await posted
    await click()
    respond()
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

test('the password toggle works from theme.js alone and keeps focus in the field', async () => {
  const body = `<input id="secret" type="password" value="x">
    <button id="toggle" type="button" data-kxed-password-toggle="secret" data-kxed-show-label="显示" data-kxed-hide-label="隐藏">o</button>`
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<script src="/theme.js"></script>',
    files: { '/theme.js': { type: 'text/javascript', body: themeScript } },
  })
  try {
    const { page } = opened
    const read = () => page.evaluate(() => [document.querySelector('#secret').type, document.querySelector('#toggle').ariaPressed, document.querySelector('#toggle').ariaLabel, document.activeElement.id])
    await page.focus('#secret')
    await page.click('#toggle')
    assert.deepEqual(await read(), ['text', 'true', '隐藏', 'secret'])
    await page.click('#toggle')
    assert.deepEqual(await read(), ['password', 'false', '显示', 'secret'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('theme.js and affordancesPlugin loaded together allow the first submit and block the second', async () => {
  const body = `
    <form id="acct" class="kxed-account-form" data-kxed-submit-guard="true" action="#submitted">
      <button id="acct-btn" type="submit" class="kxed-button">Submit</button>
    </form>`
  const opened = await openPage(browser, body, {
    head: '<script src="/theme.js"></script>',
    files: { '/theme.js': { type: 'text/javascript', body: themeScript } },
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
