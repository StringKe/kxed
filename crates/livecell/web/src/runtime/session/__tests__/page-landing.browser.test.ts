import type { Browser, Locator } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const region = (id: string, heading: string) => `<div id="lc-${id}" data-livecell-id="${id}"><div data-kxed-title="${heading} · Shop">
  <nav><a href="/orders" data-livecell-navigate>Orders</a></nav>
  <main id="kxed-main-content" tabindex="-1"><h1>${heading}</h1><a href="/orders?page=2" data-livecell-navigate>Next page</a></main>
</div></div>`
const expectFocused = async (locator: Locator) => await expect.poll(() => locator.evaluate((node) => node === document.activeElement), { timeout: 4_000 }).toBe(true)

it('站内换页后焦点落在新页面标题并播报页面标题；只改查询串时焦点留在原来的链接', async () => {
  const body = `<div data-livecell-page="home" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${region('home', 'Home')}</div>
    <div aria-live="polite" aria-relevant="additions" class="kxed-sr-only" id="kxed-announce-polite" role="log"></div>`
  const capabilities = { protocol: 1, transport: ['get', 'post'] }
  const { page, failures, close } = await openPage(browser, body, { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  try {
    const visits = [
      { id: 'orders-1', url: '/orders' },
      { id: 'orders-2', url: '/orders?page=2' },
    ]
    await page.route('**/live', (route) => {
      if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
      const request = route.request().postDataJSON() as { page: string; event_id: string }
      const visit = visits.shift()
      if (!visit) return route.abort()
      const effects = [
        { kind: 'morph', target: request.page, html: region(visit.id, 'Orders') },
        { kind: 'navigate', url: visit.url },
      ]
      return route.fulfill({ json: { version: 1, page: visit.id, connection: 'c2', csrf: 't2', revision: 0, event_id: request.event_id, returns: [], assets: [], effects } })
    })
    await page.getByRole('link', { name: 'Orders' }).focus()
    await page.keyboard.press('Enter')
    await expectFocused(page.getByRole('heading', { name: 'Orders', level: 1 }))
    const announced = () => page.getByRole('log').locator('> *').allTextContents()
    await expect.poll(announced).toStrictEqual(['Orders · Shop'])

    const next = page.getByRole('link', { name: 'Next page' })
    await next.focus()
    await page.keyboard.press('Enter')
    await expect.poll(() => page.evaluate(() => window.location.search)).toBe('?page=2')
    await expectFocused(next)
    expect((await announced()).length).toBeLessThan(2)
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})
