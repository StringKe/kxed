import type { Browser, Locator, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 标记照 src/sdui/notification/render.rs 的输出。
const note = (id: string) => `<div class="kxed-notification" data-livecell-key="notification:${id}" role="group" aria-label="Saved ${id}" tabindex="-1">` + `<p>Saved ${id}</p><button type="button">Undo ${id}</button><button type="button">Close ${id}</button></div>`
const served = (...items: string[]) => `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications"><div class="kxed-notifications" data-livecell-key="notifications">` + `<section role="status" aria-live="polite" data-livecell-key="notifications:status">${items.join('')}</section></div></div>`

const morph = (page: Page, ...ids: string[]) => page.evaluate((html) => window.morphNotifications(html), served(...ids.map(note)))
const expectFocused = async (locator: Locator) => await expect.poll(() => locator.evaluate((node) => node === document.activeElement), { timeout: 4_000 }).toBeTruthy()

async function within(run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, '<button type="button">before</button><div id="lc-livecell-notifications" data-livecell-id="livecell-notifications"></div>', {
    application: '<script defer src="/notifications.js"></script>',
    files: { '/notifications.js': { type: 'text/javascript', body: await bundle('src/runtime/ui/__tests__/notification-entry.ts') } },
  })
  try {
    await opened.page.waitForFunction(() => typeof window.morphNotifications === 'function')
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('F6 把焦点移到最新一条通知，操作按钮可用 Tab 到达，再按 F6 回到原处', async () => {
  await within(async (page) => {
    await morph(page, 'a')
    await morph(page, 'a', 'b')
    const before = page.getByRole('button', { name: 'before' })
    await before.focus()
    await page.keyboard.press('F6')
    await expectFocused(page.getByRole('region', { name: 'Notifications' }).getByRole('group', { name: 'Saved b' }))
    await page.keyboard.press('Tab')
    await expectFocused(page.getByRole('button', { name: 'Undo b' }))
    await page.keyboard.press('F6')
    await expectFocused(before)
  })
})

it('键盘关闭通知后焦点交给另一条，最后一条关掉后回到原处', async () => {
  await within(async (page) => {
    await morph(page, 'a', 'b')
    const before = page.getByRole('button', { name: 'before' })
    await before.focus()
    await page.keyboard.press('F6')
    await page.keyboard.press('Tab')
    await morph(page, 'a')
    await expectFocused(page.getByRole('group', { name: 'Saved a' }))
    await page.keyboard.press('Tab')
    await morph(page)
    await expectFocused(before)
    await expect.poll(() => page.getByRole('region', { name: 'Notifications' }).count(), { timeout: 4_000 }).toBe(0)
  })
})
