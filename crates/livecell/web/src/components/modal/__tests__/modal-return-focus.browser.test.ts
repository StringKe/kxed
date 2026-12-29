import type { Browser, Locator } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectAccessible } from '#tests/axe'
import { launchBrowser, openPage, styles } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const row = (id: string) => `<li id="${id}"><button type="button" class="kxed-button" x-on:click="show('first')">Delete ${id}</button></li>`
const expectFocused = async (locator: Locator) => await expect.poll(() => locator.evaluate((node) => node === document.activeElement), { timeout: 4_000 }).toBe(true)

it('打开弹窗的那一行在弹窗打开期间被删掉时，关闭弹窗后焦点交给下一行的同一按钮', async () => {
  const body = `<main id="kxed-main-content" tabindex="-1"><h1>Orders</h1><div x-data="kxedDisclosure()">
    <ul>${['a', 'b'].map(row).join('')}</ul>
    <div class="kxed-modal" role="dialog" aria-modal="true" aria-label="Confirm" x-ref="panel" x-show="open"><button type="button" x-on:click="dismiss()">OK</button></div>
  </div></main>`
  const { page, failures, close } = await openPage(browser, body, { head: styles('buttons.css') })
  try {
    await page.getByRole('button', { name: 'Delete a' }).focus()
    await page.keyboard.press('Enter')
    await expectFocused(page.getByRole('dialog', { name: 'Confirm' }).getByRole('button', { name: 'OK' }))
    await expectAccessible(page)
    await page.evaluate(() => window.element('#a').remove())
    await page.keyboard.press('Enter')
    await expectFocused(page.getByRole('button', { name: 'Delete b' }))
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})
