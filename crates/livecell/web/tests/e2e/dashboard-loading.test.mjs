import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// fly-tenant 的首页仪表盘先输出加载态，推送通道连上后读数逐卡填入。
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

      // 单独解析首屏响应，保留服务端加载态，按标题文本定位以容纳动态槽位注释。
      const first = await page.request.get(`${BASE}/t/acme`, { headers: { accept: 'text/html' } })
      assert.equal(first.status(), 200)
      const cards = await page.evaluate(
        ({ html, heading }) => {
          const document = new DOMParser().parseFromString(html, 'text/html')
          return Array.from(document.querySelectorAll('section.kxed-widget'))
            .filter((card) => card.querySelector('h2.kxed-widget-heading')?.textContent.trim() === heading)
            .map((card) => ({ state: card.dataset.state, hasReading: card.textContent.includes('Total amount') }))
        },
        { html: await first.text(), heading: HEADING },
      )
      assert.deepEqual(cards, [{ state: 'loading', hasReading: false }])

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
