import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// fly-tenant 的首页仪表盘：首屏 HTML 不等卡片取数，卡片先是加载态，WebSocket 连上后读数逐卡填入。
// 变量由 `cargo xtask browser-regression` 迁移、写种子并启动 fly-tenant 后注入，缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const HEADING = 'Orders in this tenant'
let browser

describe('fly-tenant dashboard loading', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('the first screen shows the card loading and the reading fills in once it loads', async () => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
    const page = await context.newPage()
    const errors = []
    page.on('pageerror', (error) => errors.push(error.message))
    try {
      await page.goto(`${BASE}/account/login`)
      await page.locator('input[name="username"]').fill('alice')
      await page.locator('input[name="password"]').fill(PASSWORD)
      await Promise.all([page.waitForURL('**/t/acme/**'), page.locator('form button[type="submit"]').click()])

      // 首屏 HTML 是 mount 返回时定下的那一份：只经 HTTP 取，不执行脚本，看到的就是 WebSocket 连上之前的页面。
      const first = await page.request.get(`${BASE}/t/acme`, { headers: { accept: 'text/html' } })
      assert.equal(first.status(), 200)
      const html = await first.text()
      const at = html.indexOf(`>${HEADING}</h3>`)
      assert.ok(at > 0, 'the first screen carries the card heading')
      const card = html.slice(html.lastIndexOf('<section', at), html.indexOf('</section>', at))
      assert.match(card, /data-state="loading"/, 'the card is loading on the first screen')
      assert.doesNotMatch(card, /Total amount/, 'no reading before the card loads')

      await page.goto(`${BASE}/t/acme`)
      const loaded = page.locator('section.kxed-widget').filter({ has: page.getByRole('heading', { name: HEADING, exact: true }) })
      await loaded.getByText('Total amount', { exact: true }).waitFor()
      assert.equal(await loaded.getAttribute('data-state'), null, 'a loaded card carries no state marker')
      assert.equal(await loaded.locator('[role="status"]').count(), 0, 'the loading line is gone')
      assert.deepEqual(errors, [])
    } finally {
      await context.close()
    }
  })
})
