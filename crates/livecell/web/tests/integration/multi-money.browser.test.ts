import { readFileSync } from 'node:fs'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { expectAccessible } from '#tests/axe'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { Browser } from 'playwright-core'

const sheets = ['tokens', 'tokens-components', 'tables', 'table-column']
const head = `<style>${sheets.map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')}</style>`
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 结构与 MultiMoneyColumn 的输出一致。
const money = (id: string, attrs: string) => `<span id="${id}" class="kxed-multi-money" role="list"${attrs}>${['INR 200.00', 'VND 50,000', 'USDT 12.500000', 'BRL 1,234,567.89'].map((text) => `<span class="kxed-money-value" role="listitem">${text}</span>`).join(' ')}</span>`

for (const width of [1280, 375]) {
  it(`多币种金额在 ${width}px 宽下按币种整段换行、右对齐且不溢出`, async () => {
    const cell = (id: string, attrs: string) => `<td class="kxed-table-cell kxed-table-number" style="text-align:right">${money(id, attrs)}</td>`
    const body = `<div class="kxed-table-scroll"><table class="kxed-table" style="width:100%"><tbody class="kxed-table-body"><tr class="kxed-table-row">${cell('flow', '')}${cell('stack', ' data-stacked="true"')}</tr></tbody></table></div>`
    const { page, close } = await openPage(browser, body, { head, viewport: { width, height: 600 }, runtime: false })
    try {
      const read = (id: string) =>
        page.locator(`#${id}`).evaluate((list) => {
          const items = [...list.children].map((item) => ({ rects: item.getClientRects().length, ...item.getBoundingClientRect().toJSON() }) as DOMRect & { rects: number })
          const cell = window.defined(list.parentElement)
          return { items, end: cell.getBoundingClientRect().right - parseFloat(getComputedStyle(cell).paddingRight) }
        })
      for (const id of ['flow', 'stack']) {
        const { items, end } = await read(id)
        expect(items.map((item) => item.rects)).toStrictEqual([1, 1, 1, 1])
        const lines = new Map<number, DOMRect[]>()
        for (const item of items) lines.set(item.top, [...(lines.get(item.top) ?? []), item])
        if (id === 'stack') expect(lines.size).toBe(4)
        for (const line of lines.values()) {
          expect(Math.abs(Math.max(...line.map((item) => item.right)) - end), JSON.stringify({ id, end, items })).toBeLessThan(1)
          for (const [index, item] of line.entries()) if (index > 0) expect(item.left - defined(line[index - 1], '前一个币种').right).toBeGreaterThanOrEqual(8)
        }
      }
      expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0)
      expect(await page.locator('#flow').ariaSnapshot()).toContain('- listitem: VND 50,000')
      await expectAccessible(page)
    } finally {
      await close()
    }
  })
}
