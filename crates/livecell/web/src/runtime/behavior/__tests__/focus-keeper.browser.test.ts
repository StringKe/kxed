import type { Browser, Locator, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const button = (name: string, disabled = false) => `<button type="button"${disabled ? ' disabled' : ''}>${name}</button>`
const row = (id: string, index: number, all: string[]) => `<li class="row" data-livecell-key="row:${id}">${button(`Move ${id} up`, index === 0)}${button(`Move ${id} down`, index === all.length - 1)}<span>${button(`Delete ${id}`)}</span></li>`
const list = (...ids: string[]) => `<section id="lc-p" data-livecell-id="p"><h2>Orders</h2><ul>${ids.map(row).join('')}</ul></section>`
const shell = (content: string) => `<main id="kxed-main-content" tabindex="-1"><h1>Shop</h1>${content}</main>`

async function within(content: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, shell(content))
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const morph = (page: Page, html: string) => page.evaluate((next) => window.kxedHooks.morph('p', window.element('#lc-p'), next), html)
const named = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const isFocused = (locator: Locator) => locator.evaluate((node) => node === document.activeElement)
const expectFocused = async (locator: Locator) => await expect.poll(() => isFocused(locator), { timeout: 4_000 }).toBe(true)

it('服务端删掉焦点所在的行后，焦点依次交给下一行、上一行的同一按钮，删空后落在区域标题', async () => {
  await within(list('a', 'b', 'c'), async (page) => {
    await named(page, 'Delete b').focus()
    await morph(page, list('a', 'c'))
    await expectFocused(named(page, 'Delete c'))
    await morph(page, list('a'))
    await expectFocused(named(page, 'Delete a'))
    await morph(page, list())
    const heading = page.getByRole('heading', { name: 'Orders' })
    await expectFocused(heading)
    // 服务端 HTML 不带 tabindex，再来一次更新也不能把它摘掉。
    await morph(page, list())
    await nextFrame(page)
    expect(await isFocused(heading)).toBe(true)
  })
})

it('上移到第一位后按钮停用，焦点交给同一行的下移按钮', async () => {
  await within(list('a', 'b'), async (page) => {
    await named(page, 'Move b up').focus()
    await morph(page, list('b', 'a'))
    await expectFocused(named(page, 'Move b down'))
  })
})

it('按钮被确认块替换后，焦点进确认块；取消后回到按钮', async () => {
  const token = (content: string) => `<section id="lc-p" data-livecell-id="p"><h2>Tokens</h2><div>${content}</div></section>`
  const confirm = `<div role="group" aria-label="Revoke token">${button('Confirm')}${button('Cancel')}</div>`
  await within(token(button('Revoke')), async (page) => {
    await named(page, 'Revoke').focus()
    await morph(page, token(confirm))
    await expectFocused(named(page, 'Confirm'))
    await named(page, 'Cancel').focus()
    await morph(page, token(button('Revoke')))
    await expectFocused(named(page, 'Revoke'))
  })
})

it('没有服务端更新、浏览器自己停用按钮时，焦点留在同一字段里', async () => {
  await within(`<div data-livecell-field="members"><input type="checkbox" aria-label="Select all">${button('Move')}</div>`, async (page) => {
    await named(page, 'Move').focus()
    await named(page, 'Move').evaluate((move: HTMLButtonElement) => (move.disabled = true))
    await expectFocused(page.getByRole('checkbox', { name: 'Select all' }))
  })
})

it('用户自己离开控件后再更新，焦点不被拉回来', async () => {
  await within(list('a', 'b'), async (page) => {
    await named(page, 'Delete a').focus()
    await named(page, 'Delete a').blur()
    await morph(page, list('b'))
    // 接住焦点在更新后的下一帧发生，多等一帧就足以看出有没有动。
    await nextFrame(page)
    await nextFrame(page)
    expect(await page.evaluate(() => document.activeElement === document.body)).toBe(true)
  })
})
