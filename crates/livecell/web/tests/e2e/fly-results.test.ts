import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { defined } from '#tests/defined'
import { deleteRow, horizontalOverflow, launch } from './support'

// fly-tenant 上的失败页面：请求无效结果页、关联写入失败与根路径无权出口。`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// 每条用例在桌面 1440 宽与手机 375 宽下各走一遍，结果页不横向溢出。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]
let browser: Browser

async function signIn(username: string, viewport: ViewportSize) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
  await Promise.all([page.waitForURL((url) => !url.pathname.startsWith('/account/login')), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function result(page: Page) {
  const view = page.locator('.kxed-result')
  await view.waitFor()
  expect((await horizontalOverflow(page)) <= 0, `${page.url()} 横向滚动`).toBeTruthy()
  return view
}

// 新建一张订单并返回它的 ID：列表行链到 `/t/acme/orders/<id>/edit`。
async function createOrder(page: Page, reference: string) {
  await page.goto(`${BASE}/t/acme/orders/create`)
  await page.locator('input[name$="reference"]').fill(reference)
  await page.locator('input[name$="title"]').fill(`Lines check ${reference}`)
  await page.locator('input[name$="amount"]').fill('30')
  await page.getByRole('button', { name: 'Create', exact: true }).click()
  await page.waitForURL((url) => !url.pathname.endsWith('/create'))
  await page.goto(`${BASE}/t/acme/orders`)
  const href = await page.getByRole('row').filter({ hasText: reference }).getByRole('link').first().getAttribute('href')
  return new URL(defined(href, '订单链接'), BASE).pathname.split('/')[4]
}

describe('fly-tenant 结果页', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  for (const viewport of VIEWPORTS) {
    // 订单 ID 从 1 起分配，0 是无效链接：详情页以 Invalid 结束，标题是「请求无效」，说明取订单自己的文案，出口回到订单列表。
    it(`${viewport.width}px 宽下 ID 为 0 的订单链接落到请求无效页`, async () => {
      const { page, close } = await signIn('alice', viewport)
      try {
        await page.goto(`${BASE}/t/acme/orders/0`)
        const view = await result(page)
        expect(await view.locator('.kxed-result-title').textContent()).toBe('Invalid request')
        await view.getByText('Order IDs in links start at 1; check the link or go back to the list').waitFor()
        const back = view.getByRole('link', { name: 'Back to Orders', exact: true })
        expect(new URL(defined(await back.getAttribute('href'), '返回链接'), BASE).pathname).toBe('/t/acme/orders')
      } finally {
        await close()
      }
    })

    // 订单明细是订单下的 HasMany 关联：新建页打开之后订单被删进回收站，提交时 HasMany 在同一条写入里发现上级不在，页面显示 Fly 的关联失败文案而不是写进回收站里的订单；同一张订单删除之前能正常加明细。
    it(`${viewport.width}px 宽下给期间已删除的订单加明细时显示关联失败`, async () => {
      const { page, close } = await signIn('alice', viewport)
      try {
        const id = await createOrder(page, `LINES-${viewport.width}-${Date.now()}`)
        const lines = `${BASE}/t/acme/orders/${id}/lines`
        const add = async (item: string) => {
          await page.locator('input[name$="item"]').fill(item)
          await page.locator('input[name$="quantity"]').fill('2')
          await page.getByRole('button', { name: 'Create', exact: true }).click()
        }
        await page.goto(`${lines}/create`)
        await add('Paper')
        await page.waitForURL((url) => !url.pathname.endsWith('/create'))
        await page.goto(lines)
        await page.getByRole('row').filter({ hasText: 'Paper' }).waitFor()

        await page.goto(`${lines}/create`)
        const other = await page.context().newPage()
        await other.goto(`${BASE}/t/acme/orders`)
        const row = other.getByRole('row').filter({ has: other.locator(`a[href*="/orders/${id}/"]`) })
        await deleteRow(other, row)
        await other.close()

        await add('Ink')
        await page.getByText('Parent record not found; it may have been deleted, so reload and try again').waitFor()
        expect((await horizontalOverflow(page)) <= 0, `${page.url()} 横向滚动`).toBeTruthy()
      } finally {
        await close()
      }
    })

    // 别的租户的地址是 403 简单页：面板是 grid 子项，长按钮文字换行，不把页面撑出视口。
    it(`${viewport.width}px 宽下别的租户的列表是放得进视口的 403 页`, async () => {
      const { page, close } = await signIn('alice', viewport)
      try {
        const response = await page.goto(`${BASE}/t/globex/orders`)
        expect(response?.status()).toBe(403)
        const panel = page.locator('.kxed-simple-page-panel')
        await panel.waitFor()
        const box = defined(await panel.boundingBox(), '403 面板')
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
        expect(overflow <= 0 && box.x >= 0 && box.x + box.width <= viewport.width, JSON.stringify({ viewport, box, overflow })).toBeTruthy()
      } finally {
        await close()
      }
    })

    // 运维 Panel 的租户目录挂在根路径：业务租户的成员无权，列表没有上一级，403 结果页只给回账户页的出口；operator 看到列表。
    it(`${viewport.width}px 宽下无权成员从根路径租户目录只能回账户页`, async () => {
      const member = await signIn('bob', viewport)
      try {
        await member.page.goto(`${BASE}/`)
        const view = await result(member.page)
        expect(await member.page.locator('[data-status="403"]').count()).toBe(1)
        expect(await view.getByRole('link', { name: 'Up one level' }).count()).toBe(0)
        const exit = view.getByRole('link', { name: 'Return to your account', exact: true })
        expect(await exit.getAttribute('href')).toBe('/account/profile')
        await Promise.all([member.page.waitForURL('**/account/profile'), exit.click()])
      } finally {
        await member.close()
      }
      const operator = await signIn('olivia', viewport)
      try {
        await operator.page.goto(`${BASE}/`)
        await operator.page.getByRole('heading', { name: 'Tenants', exact: true }).waitFor()
        for (const tenant of ['acme', 'globex', 'ops']) await operator.page.getByRole('row').filter({ hasText: tenant }).first().waitFor()
        expect((await horizontalOverflow(operator.page)) <= 0).toBeTruthy()
      } finally {
        await operator.close()
      }
    })
  }
})
