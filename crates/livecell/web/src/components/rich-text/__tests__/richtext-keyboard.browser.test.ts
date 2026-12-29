import type { Browser, Locator } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser } from '#tests/real-browser'
import { aceValue, caret, editable, expectCarrier, field, toHtml, toolButton, within } from './richtext-page'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const focused = (target: Locator) => target.evaluate((element) => element === document.activeElement)
const inBody = (target: Locator) => target.evaluate((body) => body.ownerDocument.hasFocus() && body === body.ownerDocument.activeElement)

it('工具栏只占一个 Tab 停靠点，方向键与 Home、End 在内部移动，Esc 回到正文', async () => {
  await within(browser, `<main><input id="name">${field('body', { value: '<p>abc</p>' })}</main>`, async (page) => {
    const toolbar = page.getByRole('toolbar')
    await expect.poll(() => toolbar.evaluate((element) => element.querySelectorAll('[tabindex="0"]').length)).toBe(1)

    const first = toolButton(page, 'paragraph')
    const bold = page.getByRole('button', { name: 'Bold', exact: true })
    await page.focus('#name')
    for (let step = 0; step < 6 && !(await focused(first)); step += 1) await page.keyboard.press('Tab')
    expect(await focused(first)).toBe(true)
    await page.keyboard.press('Tab')
    expect(await inBody(editable(page))).toBe(true)
    await page.keyboard.press('Shift+Tab')
    expect(await focused(first)).toBe(true)

    await page.keyboard.press('ArrowRight')
    expect(await focused(bold)).toBe(true)
    await page.keyboard.press('Tab')
    expect(await inBody(editable(page))).toBe(true)
    await page.keyboard.press('Shift+Tab')
    expect(await focused(bold)).toBe(true)

    await page.keyboard.press('End')
    expect(await focused(toolButton(page, 'table'))).toBe(true)
    await page.keyboard.press('Home')
    expect(await focused(first)).toBe(true)
    await page.keyboard.press('Escape')
    expect(await inBody(editable(page))).toBe(true)
  })
})

it('表格末格按 Tab 加一行，先按 Esc 再按 Tab 离开编辑器', async () => {
  const table = '<table><tbody><tr><td>a</td></tr></tbody></table>'
  await within(browser, `<main>${field('body', { value: table })}<button type="button">next</button></main>`, async (page) => {
    const lines = editable(page).locator('tr')
    await editable(page).locator('td').click()
    await caret(page, 'td')
    await page.keyboard.press('Tab')
    await expect.poll(() => lines.count()).toBe(2)

    await lines.nth(1).locator('td').click()
    await page.keyboard.press('Escape')
    await page.keyboard.press('Tab')
    expect(await focused(page.getByRole('button', { name: 'next' }))).toBe(true)
    expect(await lines.count()).toBe(2)
  })
})

it('图片清单里填替代文字写进 HTML，输入框不丢焦点，两种模式都可改', async () => {
  await within(browser, `<main>${field('body', { value: '<p><img src="media:a.png" alt=""></p>' })}</main>`, async (page) => {
    const input = page.getByRole('textbox', { name: 'imageAlt 1' })
    await input.focus()
    await page.keyboard.type('a "cat"')
    await expectCarrier(page, /alt="a &quot;cat&quot;"/)
    expect(await focused(input)).toBe(true)
    expect(await input.inputValue()).toBe('a "cat"')

    await toHtml(page)
    await input.fill('dog')
    await expectCarrier(page, '<p><img src="media:a.png" alt="dog"></p>')
    await expect.poll(() => aceValue(page)).toContain('alt="dog"')
    expect(await focused(input)).toBe(true)
  })
})
