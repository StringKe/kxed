import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { MODES, launch, open, within } from './support'

interface ProbeWindow extends Window {
  samePage?: boolean
}

let browser: Browser
beforeAll(async () => {
  browser = await launch()
})
afterAll(async () => {
  await browser?.close()
})

it('冷导航在原文档里加载 Alpine 组件', async () => {
  await within(await open(browser, '/b', MODES[0]), async (page) => {
    const components = page.locator('script[src$="/kxed-sdui-components.js"]')
    expect(await components.count()).toBe(0)
    await page.evaluate(() => ((window as ProbeWindow).samePage = true))
    await page.locator('a[href="/a?tab=return"]').click()
    await page.waitForURL('**/a?tab=return')
    expect(await page.evaluate(() => (window as ProbeWindow).samePage)).toBe(true)
    expect(await components.count()).toBe(1)
    expect(await components.getAttribute('data-kxed-ready')).toBe('1')
  })
})

it('第一条通知加载自己的计时器，第二条通知复用它', async () => {
  await within(await open(browser, '/b', MODES[0]), async (page) => {
    const notice = page.locator('#lc-livecell-notifications').getByText('from B', { exact: true })
    const ping = page.locator('[data-livecell-click="ping"]')
    await ping.click()
    await notice.waitFor({ state: 'visible' })
    await notice.waitFor({ state: 'hidden', timeout: 10000 })
    await ping.click()
    await notice.waitFor({ state: 'visible' })
    expect(await page.locator('script[src$="/kxed-sdui-components.js"]').count()).toBe(1)
  })
})
