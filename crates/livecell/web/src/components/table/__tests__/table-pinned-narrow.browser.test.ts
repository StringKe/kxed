import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'tables', 'table-view', 'infolist']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, viewport: ViewportSize, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const rect = (page: Page, selector: string) => page.locator(selector).evaluate((el) => el.getBoundingClientRect().toJSON() as DOMRect)

it('窄屏固定操作列不盖住相邻列，点击相邻列的排序键命中它自己', async () => {
  const body = `<div class="kxed-table-scroll"><table class="kxed-table" style="min-width:790px"><thead class="kxed-table-head"><tr class="kxed-table-row">
    <th class="kxed-table-header-cell" id="name">Name</th>
    <th class="kxed-table-header-cell" id="email"><a class="kxed-table-sort" id="sort" href="#sort">Email</a></th>
    <th class="kxed-table-header-cell kxed-table-fixed-end kxed-table-fixed-end-edge" id="actions" data-pin="end" style="width:max-content">Actions</th>
  </tr></thead><tbody class="kxed-table-body"><tr class="kxed-table-row"><td class="kxed-table-cell">a</td><td class="kxed-table-cell">b</td><td class="kxed-table-cell kxed-table-fixed-end" data-pin="end">c</td></tr></tbody></table></div>`
  await within(body, { width: 390, height: 800 }, async (page) => {
    const email = await rect(page, '#email')
    const actions = await rect(page, '#actions')
    const overlap = Math.min(email.right, actions.right) - Math.max(email.left, actions.left)
    expect(overlap <= 0, `Actions 表头压住 Email 表头 ${overlap}px`).toBeTruthy()
    const sort = await rect(page, '#sort')
    const hit = await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.id, [sort.left + sort.width / 2, sort.top + sort.height / 2] as const)
    expect(hit).toBe('sort')
  })
})

it('带复制键的条目与普通条目等高，值的位置一致', async () => {
  const copy = '<button type="button" class="kxed-button kxed-action-icon kxed-button-subtle" data-kxed-copy-button aria-label="Copy">c</button>'
  const entry = (id: string, value: string, extra = '') => `<div class="kxed-infolist-entry" id="${id}"><dt class="kxed-infolist-entry-label">L</dt><dd class="kxed-infolist-entry-value"><span class="v" style="display:block">${value}</span>${extra}</dd></div>`
  const body = `<dl class="kxed-infolist">${entry('plain', 'Ada')}${entry('copy', 'ada@example.com', copy)}</dl>`
  await within(body, { width: 1440, height: 800 }, async (page) => {
    const plain = await rect(page, '#plain')
    const copied = await rect(page, '#copy')
    expect(copied.height).toBe(plain.height)
    const plainValue = await rect(page, '#plain .v')
    const copiedValue = await rect(page, '#copy .v')
    expect(copiedValue.top - copied.top).toBe(plainValue.top - plain.top)
  })
})
