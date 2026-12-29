import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = (style: string) => `
  <div class="kxed-field" style="width: 20rem">
    <div class="kxed-input-wrap">
      <textarea id="bio" class="kxed-textarea kxed-textarea-autosize" rows="1"${style ? ` style="${style}"` : ''}></textarea>
    </div>
  </div>`

async function within(style: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, field(style), {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css') } },
  })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const measure = (page: Page) =>
  page.evaluate(() => {
    const area = window.element('#bio')
    return { height: area.getBoundingClientRect().height, line: parseFloat(getComputedStyle(area).lineHeight), scrolls: area.scrollHeight > area.clientHeight + 1 }
  })

it('autosize 在行数上下限之间逐行长高，超过上限后滚动', async () => {
  await within('--kxed-textarea-min-rows: 2; --kxed-textarea-max-rows: 4', async (page) => {
    const empty = await measure(page)
    await page.fill('#bio', 'a\nb\nc')
    const three = await measure(page)
    expect(Math.abs(three.height - empty.height - three.line) < 1, `两行保持最小高度，第三行加一行高：${JSON.stringify({ empty, three })}`).toBeTruthy()
    await page.fill('#bio', 'a\nb\nc\nd\ne\nf\ng')
    const many = await measure(page)
    expect(Math.abs(many.height - three.height - many.line) < 1, `长到四行为止：${JSON.stringify({ three, many })}`).toBeTruthy()
    expect(many.scrolls).toBe(true)
  })
})

it('没有行数限制的 autosize 从一个控件高度起持续长高', async () => {
  await within('', async (page) => {
    const empty = await measure(page)
    expect(Math.round(empty.height), '1px 外框内是一个 sm 控件高度').toBe(34)
    await page.fill('#bio', Array.from({ length: 12 }, (_, i) => `line ${i}`).join('\n'))
    const grown = await measure(page)
    expect(grown.scrolls).toBe(false)
    expect(grown.height > empty.height + 10 * grown.line, JSON.stringify({ empty, grown })).toBeTruthy()
  })
})
