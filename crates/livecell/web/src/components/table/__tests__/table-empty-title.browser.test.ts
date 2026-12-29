import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'button-loading', 'tables', 'color', 'button-variants', 'table-column', 'data-display', 'table-view', 'table-stack']
const EMPTY = '<span class="kxed-cell-empty">—</span>'
const link = (id: string, body: string, extra = ' kxed-table-empty-link') => `<a class="kxed-link${extra}" id="${id}" href="#${id}">${body}</a>`
const button = `<button type="button" class="kxed-button kxed-button-subtle kxed-table-inline-action kxed-table-empty-link" data-kxed-size="compact-xs" id="action">${EMPTY}</button>`
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

function table({ stack = false, pin = false, dir = 'ltr' } = {}) {
  const pinned = pin ? ' data-pin="start" style="inset-inline-start:var(--kxed-pin-offset, calc(3rem * 1))"' : ''
  const lead = pin ? ' data-pin="start" style="inset-inline-start:var(--kxed-pin-offset, calc(var(--kxed-table-lead) * 0))"' : ''
  const title = stack ? ' data-stack-title' : ''
  const fixed = pin ? ' kxed-table-fixed-start' : ''
  const row = (name: string, body: string) =>
    `<tr class="kxed-table-row" id="row-${name}"><td class="kxed-table-cell kxed-table-lead${fixed}"${lead}><input type="checkbox" class="kxed-checkbox" id="check-${name}"></td><td class="kxed-table-cell${fixed}" id="cell-${name}"${title}${pinned}>${body}</td><td class="kxed-table-cell" data-label="备注" id="next-${name}">第一行<br>第二行<br>第三行</td></tr>`
  const toggle = '<button type="button" class="kxed-table-tree-toggle" id="toggle" aria-expanded="false"></button>'
  const leaf = '<span class="kxed-table-tree-toggle" id="leaf-toggle" aria-hidden="true"></span>'
  return `<div class="kxed-table-scroll" dir="${dir}"><table class="kxed-table" data-density="middle"${stack ? ' data-stack="narrow"' : ''}><tbody class="kxed-table-body">
    ${row('full', link('full', '一条有标题的攻略文章', ''))}${row('empty', link('empty', EMPTY))}${row('action', button)}${row('tree', toggle + link('tree', EMPTY))}${row('leaf', leaf + link('leaf', EMPTY))}${row('other', link('other', EMPTY, ''))}
  </tbody></table></div>`
}

type TableOptions = NonNullable<Parameters<typeof table>[0]>

async function within(body: string, viewport: ViewportSize, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const hits = (page: Page, cell: string) =>
  page.locator(cell).evaluate((el) => {
    el.scrollIntoView({ block: 'center' })
    const box = el.getBoundingClientRect()
    const at = (x: number, y: number) => document.elementFromPoint(x, y)?.closest('a, button, input')?.id ?? null
    const reserved = el.hasAttribute('data-stack-title') ? parseFloat(getComputedStyle(el).paddingInlineEnd) : 0
    const [left, right, top, bottom] = [box.left + 2, box.right - 2 - reserved, box.top + 2, box.bottom - 3]
    const middle = (box.top + box.bottom) / 2
    return [at(left, top), at(right, bottom), at(left, middle), at((box.left + box.right) / 2, middle)]
  })

const wide = { width: 1280, height: 800 }
const narrow = { width: 390, height: 800 }
const HIT_CASES: [string, ViewportSize, TableOptions][] = [
  ['宽屏', wide, {}],
  ['宽屏固定列', wide, { pin: true }],
  ['宽屏 rtl', wide, { dir: 'rtl' }],
  ['窄屏', narrow, {}],
  ['窄屏固定列', narrow, { pin: true }],
  ['窄屏卡片', narrow, { stack: true }],
  ['窄屏卡片固定列', narrow, { stack: true, pin: true }],
]
for (const [name, viewport, options] of HIT_CASES) {
  it(`${name}：空值占位的链接与动作按钮铺满标题格，不越到相邻格`, async () => {
    await within(table(options), viewport, async (page) => {
      for (const id of ['empty', 'action']) expect(await hits(page, `#cell-${id}`)).toStrictEqual(Array(4).fill(id))
      const leaf = await page.locator('#leaf-toggle').evaluate((el) => {
        const box = el.getBoundingClientRect()
        return document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)?.id
      })
      expect(leaf).toBe('leaf')
      expect(await hits(page, '#next-empty')).toStrictEqual(Array(4).fill(null))
      for (const id of ['check-empty', 'toggle']) {
        const hit = await page.locator(`#${id}`).evaluate((el) => {
          const box = el.getBoundingClientRect()
          return document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)?.id
        })
        expect(hit).toBe(id)
      }
    })
  })
}

const LAYOUT_CASES: [string, ViewportSize, TableOptions][] = [
  ['宽屏', wide, {}],
  ['窄屏卡片', narrow, { stack: true }],
]
for (const [name, viewport, options] of LAYOUT_CASES) {
  it(`${name}：铺满点击区不改列宽、行高与占位位置，没标记的链接只有文字可点`, async () => {
    await within(table(options), viewport, async (page) => {
      const measure = () => page.locator('td, .kxed-cell-empty').evaluateAll((all) => all.map((el) => el.getBoundingClientRect().toJSON() as DOMRect))
      const filled = await measure()
      for (const id of ['full', 'other']) expect((await hits(page, `#cell-${id}`))[1]).toBe(null)
      await page.locator('.kxed-table-empty-link').evaluateAll((all) => all.forEach((el) => el.classList.remove('kxed-table-empty-link')))
      await page.evaluate(() => window.scrollTo(0, 0))
      expect(await measure()).toStrictEqual(filled)
      expect(await hits(page, '#cell-empty')).not.toStrictEqual(Array(4).fill('empty'))
    })
  })
}

it('动作按钮忙碌时加载圈仍叠在按钮正中', async () => {
  await within(table(), wide, async (page) => {
    const offset = await page.locator('#action').evaluate((el) => {
      el.dataset.kxedBusyDelayed = 'true'
      const before = getComputedStyle(el, '::before')
      const [button, cell] = [el.getBoundingClientRect(), window.defined(el.closest('td')).getBoundingClientRect()]
      const center = (start: string, size: string, border: string) => parseFloat(start) + (parseFloat(size) + 2 * parseFloat(border)) / 2
      const boxed = before.boxSizing === 'border-box'
      const border = boxed ? '0' : before.borderTopWidth
      return [cell.left + center(before.left, before.width, border) - button.left - button.width / 2, cell.top + center(before.top, before.height, border) - button.top - button.height / 2, before.visibility] as const
    })
    expect(offset[2]).toBe('visible')
    expect(Math.abs(offset[0]) < 2 && Math.abs(offset[1]) < 2, JSON.stringify(offset)).toBeTruthy()
  })
})

it('动作按钮在格内空白处按下再松开，仍触发一次点击', async () => {
  await within(table(), wide, async (page) => {
    await page.locator('#action').evaluate((el) => el.addEventListener('click', () => (el.dataset.clicks = String(Number(el.dataset.clicks ?? 0) + 1))))
    const box = defined(await page.locator('#cell-action').boundingBox(), '动作格的边界框')
    await page.mouse.click(box.x + box.width - 6, box.y + 4, { delay: 250 })
    expect(await page.locator('#action').getAttribute('data-clicks')).toBe('1')
  })
})

it('键盘焦点框沿格子内沿画出，不被单元格裁掉', async () => {
  const cases: [ViewportSize, TableOptions][] = [
    [wide, {}],
    [narrow, { stack: true }],
    [narrow, { stack: true, pin: true }],
  ]
  for (const [viewport, options] of cases) {
    await within(table(options), viewport, async (page) => {
      for (const id of ['empty', 'action']) {
        await page.locator(`#check-${id}`).focus()
        await page.keyboard.press('Tab')
        expect(await page.evaluate(() => document.activeElement?.id)).toBe(id)
        const ring = await page.locator(`#${id}`).evaluate((el) => {
          const [own, after] = [getComputedStyle(el), getComputedStyle(el, '::after')]
          const cell = window.defined(el.closest('td'))
          return {
            own: own.outlineStyle,
            style: after.outlineStyle,
            width: parseFloat(after.outlineWidth),
            offset: parseFloat(after.outlineOffset),
            size: [parseFloat(after.width), parseFloat(after.height)],
            cell: [cell.clientWidth - (cell.hasAttribute('data-stack-title') ? parseFloat(getComputedStyle(cell).paddingInlineEnd) : 0), cell.clientHeight],
            check: window.defined(cell.previousElementSibling).getBoundingClientRect().left - cell.getBoundingClientRect().left,
          }
        })
        expect(ring.own).toBe('none')
        expect(ring.style).toBe('solid')
        expect(ring.width > 0 && ring.offset + ring.width <= 0, JSON.stringify(ring)).toBeTruthy()
        if (options.stack) expect(ring.check >= ring.size[0], JSON.stringify(ring)).toBeTruthy()
        ring.size.forEach((value, index) => expect(Math.abs(value - ring.cell[index]) < 1, JSON.stringify(ring)).toBeTruthy())
      }
    })
  }
})
