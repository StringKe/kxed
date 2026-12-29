import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { defined } from '#tests/defined'
import { expectAccessible, horizontalOverflow, launch, signIn } from './support'

// 根路径的运维 Panel 挂在 examples/fly-tenant 上，变量由 `cargo xtask browser-regression` 注入；缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]
let browser: Browser

describe('fly-tenant 运维面板', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('暂停队列经确认气泡确认，通知紧贴顶栏下方，恢复时开关直接生效', async () => {
    for (const viewport of VIEWPORTS) {
      const { page, close } = await signIn(browser, 'olivia', { viewport })
      try {
        await page.goto(`${BASE}/queues`)
        const toggle = page.locator('.kxed-table-body').getByRole('switch').first()
        await toggle.and(page.locator('[aria-checked="true"]')).waitFor()
        await expectAccessible(page)
        await toggle.click()
        const confirm = page.getByRole('alertdialog')
        await confirm.waitFor()
        await expectAccessible(page)
        await confirm.getByRole('button', { name: 'Pause', exact: true }).click()
        const toast = page.locator('.kxed-notification').first()
        await toast.waitFor()
        await toast.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
        const placement = await toast.evaluate((element) => {
          const box = element.getBoundingClientRect()
          const topbar = window.element('.kxed-panel-topbar').getBoundingClientRect()
          const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
          return { clear: box.top >= topbar.bottom && box.bottom < innerHeight / 2, onTop: element.contains(hit) }
        })
        expect(placement.clear && placement.onTop, JSON.stringify({ viewport, placement })).toBeTruthy()
        await toggle.and(page.locator('[aria-checked="false"]')).waitFor()
        await toggle.click()
        await toggle.and(page.locator('[aria-checked="true"]')).waitFor()
      } finally {
        await close()
      }
    }
  })

  it('带长 SQL 的请求详情在代码块内滚动，页面本身不横向滚动', async () => {
    for (const viewport of VIEWPORTS) {
      const { page, close } = await signIn(browser, 'olivia', { viewport })
      try {
        await page.goto(`${BASE}/requests`)
        expect(await page.locator('.kxed-table-fixed-end').count(), '只读列表没有操作列').toBe(0)
        const row = page.locator('.kxed-table-body tr').first()
        await row.waitFor()
        await expectAccessible(page)
        const detail = await row.evaluate((tr) => tr.getAttribute('data-livecell-href') || tr.querySelector('a[href*="/requests/"]')?.getAttribute('href'))
        expect(detail ?? '').toMatch(/\/requests\/\d+/)
        await page.goto(new URL(defined(detail, '请求详情链接'), BASE).href)
        const code = page.locator('.kxed-infolist-code').first()
        await code.waitFor()
        await expectAccessible(page)
        const scrolls = await code.evaluate((element) => element.scrollWidth > element.clientWidth)
        expect(viewport.width > 400 || scrolls, '窄屏详情里有一行代码宽于代码块').toBeTruthy()
        expect(await horizontalOverflow(page), JSON.stringify(viewport)).toBe(0)
      } finally {
        await close()
      }
    }
  })
})
