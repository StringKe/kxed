import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLE = ['tokens.css', 'tokens-components.css', 'input.css', 'components.css', 'buttons.css', 'tables.css', 'button-variants.css', 'table-view.css', 'table-column.css', 'fly-table-ux.css', 'repeatable-table.css', 'table-stack.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('')

type ProbeWindow = typeof window & { opened: (string | undefined)[][]; changes: string[] }

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 标记照服务端输出：record_url 是带 data-kxed-row-link 的链接，record_action 是同一标记的行内按钮，选择框直接放在单元格里。
const link = (id: number) => `<a id="link-${id}" class="kxed-link" data-kxed-row-link="" data-livecell-navigate="" href="#detail-${id}">渠道${id}</a>`
const action = (id: number) => `<button id="link-${id}" data-kxed-size="compact-xs" class="kxed-button kxed-color-gray kxed-button-subtle kxed-table-inline-action" type="button" data-kxed-row-link="" data-livecell-click="open">渠道${id}</button>`
const titleCell = (id: number, title: string) => {
  const [tag, scope] = title.startsWith('<') ? ['th', ' scope="row"'] : ['td', '']
  return `<${tag}${scope} id="title-${id}" class="kxed-table-cell" style="width:200px">${title}</${tag}>`
}
const row = (id: number, title: string, selectable = true) => `
  <tr id="row-${id}" class="kxed-table-row" data-livecell-key="row:${id}">
    ${selectable ? `<td id="pick-${id}" class="kxed-table-cell" style="width:80px"><input id="check-${id}" class="kxed-checkbox" data-kxed-row-select="" type="checkbox" value="${id}"></td>` : ''}
    ${titleCell(id, title)}
    <td id="text-${id}" class="kxed-table-cell" style="width:200px">联系人${id}</td>
    <td class="kxed-table-cell" style="width:200px"><a id="other-${id}" class="kxed-link" data-livecell-navigate="" href="#other-${id}">别处${id}</a></td>
  </tr>`
const table = (id: string, rows: string) => `<div class="kxed-table-wrap"><div class="kxed-table-scroll"><table id="${id}" class="kxed-table" style="width:700px"><tbody class="kxed-table-body">${rows}</tbody></table></div></div>`

const BODY = `
  <div id="body-text">正文</div>
  ${table('linked', row(1, link(1)) + row(2, link(2)) + row(3, action(3)))}
  ${table('plain', row(4, '没有详情页', false) + row(5, '也没有', false))}
  ${table('picking', row(6, '没有详情页') + row(7, '也没有'))}
  <div class="kxed-table-widget-scroll"><table class="kxed-table-widget" data-striped="true"><tbody class="kxed-table-body">${[8, 9]
    .map((id) => `<tr id="row-${id}" class="kxed-table-row"><th scope="row" class="kxed-table-widget-td kxed-table-cell">${link(id)}</th><td id="text-${id}" class="kxed-table-widget-td kxed-table-cell">联系人${id}</td></tr>`)
    .join('')}</tbody></table></div>`

const halfChecked = row(10, link(10)).replace('data-kxed-row-select=""', 'data-kxed-row-select="" data-livecell-indeterminate=""')
const SELECTING = `
  ${table('halved', halfChecked + row(11, link(11)))}
  ${table('elsewhere', row(12, link(12))).replace('class="kxed-table"', 'class="kxed-table" data-kxed-has-selection=""')}`

const EXPANDED = table('expandable', `${row(13, link(13), false)}<tr id="open-13" class="kxed-table-row kxed-table-expanded-row"><td class="kxed-table-expanded-cell" colspan="3"><p id="note-13">展开说明</p>${table('nested', row(14, link(14), false))}</td></tr>`)

const LONG = '很长的备注内容'.repeat(12)
const cells = (kind: string, base: string, title: string) => `
  <th scope="row" id="${kind}-title" class="${base}" data-label="名称"${title}>${link(kind === 'widget' ? 15 : 16)}</th>
  <td id="${kind}-short" class="${base}" data-label="负责人">张三</td>
  <td id="${kind}-long" class="${base}" data-label="备注">${LONG}</td>`
const CARDS = `
  <div class="kxed-table-widget-scroll"><table class="kxed-table-widget" data-stack="narrow"><tbody class="kxed-table-body"><tr class="kxed-table-row">${cells('widget', 'kxed-table-widget-td kxed-table-cell', '')}</tr></tbody></table></div>
  <div class="kxed-infolist"><div class="kxed-table-scroll"><table class="kxed-table" data-density="compact" data-stack="narrow"><tbody class="kxed-table-body"><tr class="kxed-table-row">${cells('repeatable', 'kxed-table-cell', ' data-stack-title=""')}</tr></tbody></table></div></div>`

it('只有半选父行或别处有选中项时，点行是勾选而不跳转', async () => {
  await within(async (page, hash) => {
    for (const id of [11, 12]) {
      await page.click(`#text-${id}`)
      expect(await page.isChecked(`#check-${id}`), `第 ${id} 行`).toBe(true)
    }
    expect(await hash()).toBe('')
  }, SELECTING)
})

it('展开区里的明细表有整行链接时，外层展开行不变悬停色也不出手型', async () => {
  await within(async (page) => {
    const idle = await background(page, '#open-13')
    await page.hover('#note-13')
    expect(await background(page, '#open-13')).toBe(idle)
    expect(await page.locator('#note-13').evaluate((el) => getComputedStyle(el).cursor)).toBe('auto')
  }, EXPANDED)
})

it('390 宽下卡片表与明细表的长文字折行，格子内容不超出可见宽', async () => {
  await within(
    async (page) => {
      for (const kind of ['widget', 'repeatable']) {
        for (const part of ['title', 'short', 'long']) {
          expect(await page.locator(`#${kind}-${part}`).evaluate((el) => el.scrollWidth - el.clientWidth), `${kind}-${part}`).toBeLessThanOrEqual(0)
        }
        const height = async (part: string) => defined(await page.locator(`#${kind}-${part}`).boundingBox(), '单元格的边界框').height
        expect(await height('long'), kind).toBeGreaterThan(2 * (await height('title')))
      }
    },
    CARDS,
    390,
  )
})

it('卡片表与明细表的行标题外观与相邻数据格一致', async () => {
  await within(async (page) => {
    for (const kind of ['widget', 'repeatable']) {
      const look = (part: string) =>
        page.locator(`#${kind}-${part}`).evaluate((el) => {
          const { textAlign, verticalAlign, fontWeight, fontSize, lineHeight, padding } = getComputedStyle(el)
          return { textAlign, verticalAlign, fontWeight, fontSize, lineHeight, padding }
        })
      expect(await look('title'), kind).toStrictEqual(await look('short'))
    }
  }, CARDS)
})

it('带整行链接的总览卡片表点行进详情，斑马纹行也有悬停底色，分隔线只有一条', async () => {
  await within(async (page, hash) => {
    expect(await page.locator('#text-9').evaluate((el) => getComputedStyle(el).borderTopWidth)).toBe('0px')
    const striped = await background(page, '#text-9')
    await page.hover('#text-9')
    expect(await background(page, '#text-9')).not.toBe(striped)
    await page.click('#text-9')
    expect(await hash()).toBe('#detail-9')
  })
})

async function within(run: (page: Page, hash: () => Promise<string>) => Promise<void>, body = BODY, width = 1000) {
  const head = `<style>${STYLE}:root{--kxed-duration-fast:0s}</style>`
  const opened = await openPage(browser, body, { head, viewport: { width, height: 800 } })
  try {
    const { page } = opened
    await page.evaluate(() => {
      const probe = window as ProbeWindow
      probe.opened = []
      probe.changes = []
      window.open = (url, target, features) => {
        probe.opened.push([url?.toString(), target, features])
        return null
      }
      document.addEventListener('change', (event) => probe.changes.push((event.target as Element).id))
    })
    await run(page, () => page.evaluate(() => location.hash))
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const style = (page: Page, selector: string) =>
  page.locator(selector).evaluate((el) => {
    const { color, fontWeight, textDecorationLine } = getComputedStyle(el)
    return { color, fontWeight, textDecorationLine }
  })
const background = (page: Page, selector: string) => page.locator(selector).evaluate((el) => getComputedStyle(el).backgroundColor)
const probed = (page: Page) => page.evaluate(() => ({ opened: (window as ProbeWindow).opened, changes: (window as ProbeWindow).changes }))

it('整行入口的主列是正文色中等字重，悬停行或键盘聚焦时出下划线，别处链接仍是链接色', async () => {
  await within(async (page) => {
    const text = (await style(page, '#body-text')).color
    for (const id of ['#link-1', '#link-3']) {
      expect(await style(page, id), id).toStrictEqual({ color: text, fontWeight: '600', textDecorationLine: 'none' })
    }
    expect((await style(page, '#other-1')).color).not.toBe(text)

    await page.hover('#text-1')
    expect((await style(page, '#link-1')).textDecorationLine).toBe('underline')
    expect((await style(page, '#other-1')).textDecorationLine).toBe('none')
    await page.hover('#text-3')
    expect((await style(page, '#link-3')).textDecorationLine).toBe('underline')

    await page.mouse.move(0, 0)
    await page.focus('#check-2')
    await page.keyboard.press('Tab')
    expect((await style(page, '#link-2')).textDecorationLine).toBe('underline')
    expect(await page.locator('#link-2').evaluate((el) => getComputedStyle(el).outlineStyle)).not.toBe('none')
  })
})

it('主列是行标题，外观与相邻数据格一致，点它的留白照样进详情', async () => {
  await within(async (page, hash) => {
    const look = (selector: string) =>
      page.locator(selector).evaluate((el) => {
        const { textAlign, verticalAlign, fontWeight, fontSize, lineHeight, padding, borderTopWidth, cursor } = getComputedStyle(el)
        return { textAlign, verticalAlign, fontWeight, fontSize, lineHeight, padding, borderTopWidth, cursor }
      })
    expect(await page.getByRole('rowheader', { name: '渠道2' }).count()).toBe(1)
    expect(await look('#title-2')).toStrictEqual(await look('#text-2'))
    await page.click('#title-2', { position: { x: 190, y: 10 } })
    expect(await hash()).toBe('#detail-2')
  })
})

it('没有勾选时点行进详情，有勾选行后点行改为切换勾选，链接照旧', async () => {
  await within(async (page, hash) => {
    await page.click('#text-1')
    expect(await hash()).toBe('#detail-1')
    await page.evaluate(() => history.replaceState(null, '', location.pathname))

    await page.click('#check-1')
    await page.click('#text-2')
    expect(await page.isChecked('#check-2')).toBe(true)
    await page.click('#text-2')
    expect(await page.isChecked('#check-2')).toBe(false)
    expect(await hash()).toBe('')
    expect((await probed(page)).changes).toStrictEqual(['check-1', 'check-2', 'check-2'])

    await page.click('#pick-2', { position: { x: 70, y: 10 } })
    expect(await page.isChecked('#check-2')).toBe(false)

    await page.click('#other-2')
    expect(await hash()).toBe('#other-2')
    await page.click('#link-2')
    expect(await hash()).toBe('#detail-2')
    await page.focus('#link-1')
    await page.keyboard.press('Enter')
    expect(await hash()).toBe('#detail-1')
    expect(await page.isChecked('#check-2')).toBe(false)

    const box = defined(await page.locator('#text-2').boundingBox(), '单元格的边界框')
    await page.mouse.move(box.x + 4, box.y + box.height / 2)
    await page.mouse.down()
    await page.mouse.move(box.x + 60, box.y + box.height / 2, { steps: 4 })
    await page.mouse.up()
    expect(await page.isChecked('#check-2')).toBe(false)

    await page.click('#text-6')
    expect(await page.isChecked('#check-6')).toBe(false)
    expect(await page.getAttribute('#row-6', 'data-kxed-highlighted')).toBe('true')
    await page.click('#check-7')
    await page.click('#text-6')
    expect(await page.isChecked('#check-6')).toBe(true)
  })
})

it('按住 Cmd 或 Ctrl 点行与中键点行在新标签页打开主列链接，行动作与别处链接不受理', async () => {
  await within(async (page, hash) => {
    await page.click('#check-1')
    await page.click('#text-1', { modifiers: ['Meta'] })
    // macOS 上按住 Control 的真实点击只出右键菜单，这里直接派发事件。
    await page.dispatchEvent('#text-2', 'click', { ctrlKey: true })
    await page.click('#text-2', { button: 'middle' })
    await page.click('#text-3', { modifiers: ['Meta'] })
    await page.click('#text-3', { button: 'middle' })
    await page.click('#text-4', { button: 'middle' })
    await page.click('#text-2', { modifiers: ['Shift'] })
    const origin = await page.evaluate(() => location.origin)
    expect((await probed(page)).opened).toStrictEqual([1, 2, 2].map((id) => [`${origin}/#detail-${id}`, '_blank', 'noopener']))
    expect(await page.isChecked('#check-2')).toBe(false)
    expect(await hash()).toBe('')
  })
})

it('不可点的行悬停不变色不出手型，点击标记色与可点行悬停色明显不同', async () => {
  await within(async (page) => {
    for (const scheme of ['light', 'dark']) {
      await page.evaluate((value) => (document.documentElement.style.colorScheme = value), scheme)
      await page.mouse.move(0, 0)
      const idle = await background(page, '#row-5')
      await page.hover('#text-5')
      expect(await background(page, '#row-5'), scheme).toBe(idle)
      expect(await page.locator('#text-5').evaluate((el) => getComputedStyle(el).cursor)).toBe('auto')

      await page.hover('#text-1')
      const hovered = await background(page, '#row-1')
      expect(hovered, scheme).not.toBe(idle)
      await page.click('#text-4')
      await page.mouse.move(0, 0)
      expect(await page.getAttribute('#row-4', 'data-kxed-highlighted')).toBe('true')
      const marked = await background(page, '#row-4')
      expect(marked, scheme).not.toBe(hovered)
      expect(marked, scheme).not.toBe(idle)
      await page.click('#text-4')
    }
  })
})
