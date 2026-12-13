import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

let browser
beforeAll(async () => {
  browser = await launch()
})
afterAll(async () => {
  await browser?.close()
})

test('a cold navigation loads Alpine components in the original document', async () => {
  await within(await open(browser, '/b', MODES[0]), async (page) => {
    const components = page.locator('script[src$="/kxed-sdui-components.js"]')
    assert.equal(await components.count(), 0)
    await page.evaluate(() => (window.samePage = true))
    await page.locator('a[href="/a?tab=return"]').click()
    await page.waitForURL('**/a?tab=return')
    assert.equal(await page.evaluate(() => window.samePage), true)
    assert.equal(await components.count(), 1)
    assert.equal(await components.getAttribute('data-kxed-ready'), '1')
  })
})

test('the first notification loads its own timer and a second notification reuses it', async () => {
  await within(await open(browser, '/b', MODES[0]), async (page) => {
    const notice = page.locator('#lc-livecell-notifications').getByText('from B', { exact: true })
    const ping = page.locator('[data-livecell-click="ping"]')
    await ping.click()
    await notice.waitFor({ state: 'visible' })
    await notice.waitFor({ state: 'hidden', timeout: 10000 })
    await ping.click()
    await notice.waitFor({ state: 'visible' })
    assert.equal(await page.locator('script[src$="/kxed-sdui-components.js"]').count(), 1)
  })
})
