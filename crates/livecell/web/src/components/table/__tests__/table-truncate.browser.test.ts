import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'overlay', 'slots', 'tables', 'table-column', 'table-view', 'table-stack']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const LONG = 'https://links.example.com/landing/very-long-campaign-path/abcdefghijklmnop?source=spring-sale'
const copy =
  '<button type="button" class="kxed-action-icon kxed-color-gray kxed-button-subtle" data-kxed-copy-button data-kxed-size="sm" aria-label="Copy"><span class="kxed-button-section" data-position="start" aria-hidden="true"><svg viewBox="0 0 24 24" width="1em" height="1em"><rect width="14" height="14" x="8" y="8"/></svg></span></button>'

const value = (id: string, text: string, extra = '') => `<span data-kxed-tooltip-text="${text}" class="kxed-table-truncate"><span class="kxed-table-truncate-text" id="${id}">${text}</span>${extra}</span>`

const table = (stack = '') =>
  `<div class="kxed-table-scroll" id="scroll"><table class="kxed-table" data-density="middle"${stack}><tbody class="kxed-table-body"><tr class="kxed-table-row">
    <td class="kxed-table-cell" data-label="Host" style="white-space:nowrap">links.example.com</td>
    <td class="kxed-table-cell" data-label="Path" id="path-cell" style="width:100%">${value('path', LONG, copy)}</td>
    <td class="kxed-table-cell" data-label="Sub" id="sub-cell">${value('sub', 'ok', copy)}</td>
  </tr></tbody></table></div>`

async function measure(width: number, viewport: number, stack = '') {
  const opened = await openPage(browser, `<div style="width:${width}px">${table(stack)}</div>`, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: viewport, height: 600 } })
  try {
    return await opened.page.evaluate(() => {
      const overflow = (selector: string) => window.element(selector).scrollWidth - window.element(selector).clientWidth
      const box = (selector: string) => window.element(selector).getBoundingClientRect().toJSON() as DOMRect
      return {
        scroll: overflow('#scroll'),
        path: overflow('#path'),
        pathLines: Math.round(box('#path').height / Number.parseFloat(getComputedStyle(window.element('#path')).lineHeight)),
        pathText: box('#path'),
        cell: box('#path-cell'),
        button: box('#path-cell [data-kxed-copy-button]'),
        sub: box('#sub'),
        subButton: box('#sub-cell [data-kxed-copy-button]'),
      }
    })
  } finally {
    await opened.close()
  }
}

const inside = (inner: DOMRect, outer: DOMRect) => inner.width > 0 && inner.left >= outer.left - 0.5 && inner.right <= outer.right + 0.5

it('宽容器里长文本完整显示，复制键紧跟文字', async () => {
  const m = await measure(1400, 1500)
  expect(m.path, `被截断 ${m.path}px`).toBe(0)
  expect(m.pathLines).toBe(1)
  expect(m.subButton.left - m.sub.right, '短取值的复制键离文字太远').toBeLessThanOrEqual(12)
})

it('窄容器里省略长文本而不撑宽表格，复制键留在单元格里', async () => {
  const m = await measure(520, 900)
  expect(m.scroll, '表格出现横向滚动').toBeLessThanOrEqual(0)
  expect(m.path, '长文本没有被截断').toBeGreaterThan(0)
  expect(m.pathLines).toBe(1)
  expect(inside(m.button, m.cell), JSON.stringify(m)).toBeTruthy()
  expect(m.button.left).toBeGreaterThanOrEqual(m.pathText.right - 0.5)
})

it('从开头截断时露出末尾，冒号与数字顺序不变，复制拿到全文', async () => {
  const key = '12:34448:app_session_start:264309083319398400:1'
  const cell = `<span class="kxed-table-truncate"><span class="kxed-table-truncate-text" data-kxed-truncate-start><bdi dir="ltr">${key}</bdi></span></span>`
  const opened = await openPage(browser, `<div style="width:220px"><table class="kxed-table" style="table-layout:fixed;width:100%"><tbody><tr><td class="kxed-table-cell" id="cell">${cell}</td></tr></tbody></table></div>`, {
    head: `<style>${sheets.map(css).join('\n')}</style>`,
    viewport: { width: 600, height: 400 },
  })
  try {
    const m = await opened.page.evaluate(() => {
      const box = window.element('.kxed-table-truncate-text').getBoundingClientRect()
      const text = window.element('bdi').firstChild as Text
      const x = (index: number) => {
        const range = document.createRange()
        range.setStart(text, index)
        range.setEnd(text, index + 1)
        return range.getBoundingClientRect().left
      }
      const xs = Array.from({ length: text.length }, (_, index) => x(index))
      const selection = window.defined(getSelection())
      selection.selectAllChildren(window.element('bdi'))
      return { left: box.left, right: box.right, first: xs[0], last: xs.at(-1), ordered: xs.every((value, index) => value > (xs[index - 1] ?? Number.NEGATIVE_INFINITY)), copied: selection.toString() }
    })
    expect(m.first, JSON.stringify(m)).toBeLessThan(m.left)
    expect(m.last).toBeGreaterThan(m.left)
    expect(m.last).toBeLessThan(m.right)
    expect(m.ordered).toBeTruthy()
    expect(m.copied).toBe(key)
  } finally {
    await opened.close()
  }
})

it('窄屏堆叠成卡片时长文本折行，不溢出卡片', async () => {
  const m = await measure(340, 360, ' data-stack="narrow"')
  expect(m.scroll).toBeLessThanOrEqual(0)
  expect(m.path).toBeLessThanOrEqual(0)
  expect(m.pathLines).toBeGreaterThan(1)
  expect(inside(m.pathText, m.cell) && inside(m.button, m.cell), JSON.stringify(m)).toBeTruthy()
})
