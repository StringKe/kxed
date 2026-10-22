import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { horizontalOverflow, launch } from './support.mjs'

// fly-tenant 上终局失败的结果页：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// 每条用例在桌面 1440 宽与手机 375 宽下各走一遍，结果页不横向溢出。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]
let browser

async function signIn(username, viewport) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL((url) => !url.pathname.startsWith('/account/login')), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function result(page) {
  const view = page.locator('.kxed-result')
  await view.waitFor()
  assert.ok((await horizontalOverflow(page)) <= 0, `${page.url()} scrolls horizontally`)
  return view
}

describe('fly-tenant result pages', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  for (const viewport of VIEWPORTS) {
    // 订单 ID 从 1 起分配，0 是无效链接：详情页以 Invalid 结束，标题是「请求无效」，说明取订单自己的文案，出口回到订单列表。
    test(`an order link with ID 0 ends in the invalid request page at ${viewport.width}px`, async () => {
      const { page, close } = await signIn('alice', viewport)
      try {
        await page.goto(`${BASE}/t/acme/orders/0`)
        const view = await result(page)
        assert.equal(await view.locator('.kxed-result-title').textContent(), 'Invalid request')
        await view.getByText('Order IDs in links start at 1; check the link or go back to the list').waitFor()
        const back = view.getByRole('link', { name: 'Back to Orders', exact: true })
        assert.equal(new URL(await back.getAttribute('href'), BASE).pathname, '/t/acme/orders')
      } finally {
        await close()
      }
    })
  }
})
