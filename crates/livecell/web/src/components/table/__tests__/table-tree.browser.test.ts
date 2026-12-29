import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it.each([
  ['ltr', 'ArrowRight', 'ArrowLeft'],
  ['rtl', 'ArrowLeft', 'ArrowRight'],
])('树形表格展开键在 %s 下用方向键展开与收起，焦点留在键上', async (dir, open, close) => {
  const body = `
    <div dir="${dir}">
      <table class="kxed-table" role="treegrid" aria-label="Files">
        <tbody class="kxed-table-body">
          <tr class="kxed-table-row" aria-level="1">
            <td class="kxed-table-cell"><button type="button" class="kxed-table-tree-toggle" aria-label="Expand row: src" aria-expanded="false"></button>src</td>
          </tr>
        </tbody>
      </table>
    </div>`
  const opened = await openPage(browser, body)
  try {
    const { page } = opened
    const toggle = page.getByRole('button', { name: 'Expand row: src' })
    await page.evaluate(() => {
      const button = window.element('button.kxed-table-tree-toggle')
      button.addEventListener('click', () => {
        button.setAttribute('aria-expanded', String(button.getAttribute('aria-expanded') !== 'true'))
      })
    })
    await toggle.focus()
    const expanded = () => toggle.getAttribute('aria-expanded')

    await page.keyboard.press(close)
    expect(await expanded()).toBe('false')
    await page.keyboard.press(open)
    expect(await expanded()).toBe('true')
    await page.keyboard.press(open)
    expect(await expanded()).toBe('true')
    await page.keyboard.press(close)
    expect(await expanded()).toBe('false')
    expect(await toggle.evaluate((el) => el === document.activeElement)).toBe(true)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
