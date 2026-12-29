import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { MODES, launch, open, sentMessage, within, type OpenedPage } from './support'

type ProbeWindow = typeof window & { __searchDone: Promise<unknown> }

// 纯界面状态不回传服务端：筛选抽屉与高级搜索抽屉只开合、下拉选回当前值，都不发 Livecell 报文；开合随下一次真实请求送达。
const [LIGHT] = MODES
const PHONE = { ...LIGHT, viewport: { width: 375, height: 812 } }
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 从 `from` 起新发出的、写字段的报文。
const fieldWrites = (opened: OpenedPage, from: number) => opened.sent.slice(from).filter((message) => message.includes('field:'))

it('开合高级搜索抽屉在执行搜索之前不发报文', async () => {
  await within(await open(browser, '/shipments', LIGHT), async (page, opened) => {
    const trigger = page.locator('.kxed-query-filter-advanced-trigger')
    const drawer = page.locator('.kxed-bar-filter-drawer[role="dialog"]')
    const before = opened.sent.length
    await trigger.click()
    await drawer.waitFor()
    await drawer.locator('.kxed-bar-filter-drawer-head button').click()
    await drawer.waitFor({ state: 'hidden' })
    await trigger.click()
    await drawer.waitFor()
    await page.keyboard.press('Escape')
    await drawer.waitFor({ state: 'hidden' })
    expect(fieldWrites(opened, before), '开合只发生在浏览器里').toStrictEqual([])
    // 「搜索」是真实请求：抽屉在点击时收起，请求完成后保持收起，重绘不会把它再弹出来。
    await trigger.click()
    await drawer.waitFor()
    await page.evaluate(() => {
      ;(window as ProbeWindow).__searchDone = new Promise((resolve) => window.addEventListener('kxed:message.completed', resolve, { once: true }))
    })
    await drawer.locator('[data-kxed-filter-submit]').click()
    await page.evaluate(() => (window as ProbeWindow).__searchDone)
    await drawer.waitFor({ state: 'hidden' })
    expect(await trigger.getAttribute('aria-expanded'), '搜索重绘页面后抽屉保持收起').toBe('false')
  })
})

it('开合窄屏筛选抽屉不发报文', async () => {
  await within(await open(browser, '/shipments', PHONE), async (page, opened) => {
    const trigger = page.locator('.kxed-query-filter-trigger')
    const close = page.locator('.kxed-query-filter-head button')
    const before = opened.sent.length
    await trigger.click()
    await close.waitFor()
    await close.click()
    await close.waitFor({ state: 'hidden' })
    expect(fieldWrites(opened, before)).toStrictEqual([])
  })
})

it('选回当前每页条数时只收起下拉', async () => {
  await within(await open(browser, '/users', LIGHT), async (page, opened) => {
    const root = page.locator('[data-livecell-custom-select]:has(.kxed-pagination-select)')
    const current = root.locator('[role="option"][aria-selected="true"]')
    const before = opened.sent.length
    await root.locator('.kxed-pagination-select').click()
    await current.click()
    await root.locator('[role="option"]').first().waitFor({ state: 'hidden' })
    expect(fieldWrites(opened, before), '相同的值不发送').toStrictEqual([])
    // 换成别的值照常回传。
    await root.locator('.kxed-pagination-select').click()
    await root.locator('[role="option"][aria-selected="false"]').first().click()
    await sentMessage(opened, (message, index) => index >= before && message.includes('field:'))
  })
})
