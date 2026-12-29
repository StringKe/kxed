import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { defined } from '#tests/defined'
import { launch } from './support'

// fly-tenant 的首页仪表盘先输出加载态，推送通道连上后读数逐卡填入。
// 变量由 `cargo xtask browser-regression` 迁移、写种子并启动 fly-tenant 后注入，缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const HEADING = 'Orders in this tenant'
let browser: Browser

describe('fly-tenant 仪表盘加载', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('首屏卡片处于加载态，加载完成后读数填入', async () => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
    const page = await context.newPage()
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    try {
      await page.goto(`${BASE}/account/login`)
      await page.locator('input[name="username"]').fill('alice')
      await page.locator('input[name="password"]').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
      await Promise.all([page.waitForURL('**/t/acme/**'), page.locator('form button[type="submit"]').click()])

      // 单独解析首屏响应，保留服务端加载态，按标题文本定位以容纳动态槽位注释。
      const first = await page.request.get(`${BASE}/t/acme`, { headers: { accept: 'text/html' } })
      expect(first.status()).toBe(200)
      const cards = await page.evaluate(
        ({ html, heading }: { html: string; heading: string }) => {
          const document = new DOMParser().parseFromString(html, 'text/html')
          return Array.from(document.querySelectorAll<HTMLElement>('section.kxed-widget'))
            .filter((card) => card.querySelector('h2.kxed-widget-heading')?.textContent.trim() === heading)
            .map((card) => ({ state: card.dataset.state, hasReading: card.textContent.includes('Total amount') }))
        },
        { html: await first.text(), heading: HEADING },
      )
      expect(cards).toStrictEqual([{ state: 'loading', hasReading: false }])

      await page.goto(`${BASE}/t/acme`)
      const loaded = page.locator('section.kxed-widget').filter({ has: page.getByRole('heading', { name: HEADING, exact: true }) })
      await loaded.getByText('Total amount', { exact: true }).waitFor()
      expect(await loaded.getAttribute('data-state'), '加载完的卡片不带状态标记').toBe(null)
      expect(await loaded.locator('[role="status"]').count(), '加载提示行已消失').toBe(0)
      expect(errors).toStrictEqual([])
    } finally {
      await context.close()
    }
  })
})
