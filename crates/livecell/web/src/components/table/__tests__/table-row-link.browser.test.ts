import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLE = ['tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'components.css', 'tables.css', 'table-view.css', 'table-column.css', 'fly-table-ux.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const row = (id: number, name: string) => `
  <tr id="row-${id}" class="kxed-table-row" data-livecell-key="row:${id}">
    <td id="pick-${id}" class="kxed-table-cell" style="width:80px"><input id="check-${id}" class="kxed-checkbox" type="checkbox" data-kxed-row-select></td>
    <td id="name-${id}" class="kxed-table-cell" style="width:200px">${name}</td>
    <td id="toggle-${id}" class="kxed-table-cell" style="width:200px"><span id="switch-${id}" class="kxed-toggle-cell"><input type="checkbox" role="switch" class="kxed-toggle"><span class="kxed-toggle-on">开</span><span class="kxed-toggle-off">关</span></span></td>
    <td id="contact-${id}" class="kxed-table-cell"><span id="text-${id}">联系人${id}</span></td>
    <td id="actions-${id}" class="kxed-table-cell" style="width:200px"><div class="kxed-table-row-actions"><button id="edit-${id}" type="button">编辑</button></div></td>
  </tr>`
// 滚动区与服务端输出一样可聚焦：指针点单元格先把焦点落在这里，脚本再聚焦单元格时浏览器才判为指针焦点。
const table = (id: string, rows: string) => `<div class="kxed-table-wrap"><div class="kxed-table-scroll" tabindex="0"><table id="${id}" class="kxed-table" style="width:900px"><tbody class="kxed-table-body">${rows}</tbody></table></div></div>`

// 带控件的格子与展开格，结构照服务端输出：文本输入、点击即执行的开关、有选中行时降级成徽章的状态列、行详情展开键。
const CONTROLS = {
  input: '<input type="text" class="kxed-input" style="width:80px">',
  action: '<div class="kxed-overlay-anchor kxed-action kxed-action-toggle"><button type="button" role="switch" class="kxed-action-toggle-switch"></button><span class="kxed-action-toggle-label">开</span></div>',
  locked: '<div class="kxed-action-select"><span class="kxed-badge kxed-action-select-badge">启用</span></div>',
}
const controls = `<tr class="kxed-table-row">
  <td id="expand" class="kxed-table-cell kxed-table-expand-cell" style="width:100px"><button type="button" class="kxed-table-tree-toggle" aria-expanded="false"></button></td>
  <td class="kxed-table-cell"><a data-kxed-row-link="" href="#detail-4">西方渠道</a></td>
  ${Object.entries(CONTROLS)
    .map(([id, html]) => `<td id="${id}" class="kxed-table-cell" style="width:200px">${html}</td>`)
    .join('')}
</tr>`

const BODY = `
  <button id="outside" type="button">别处</button>
  <div class="kxed-picker-root" style="width:120px" x-data="kxedPicker()" x-on:click.outside="close()">
    <div id="filter" class="kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()">筛选</div>
    <div id="filter-panel" class="kxed-select-dropdown" x-show="open" x-cloak><button type="button" role="option">一</button></div>
  </div>
  ${table('linked', row(1, '<a id="link-1" class="kxed-link" data-kxed-row-link="" href="#detail-1">北方渠道</a>') + row(2, '<button id="link-2" type="button" data-kxed-row-link="" data-opened="0">南方渠道</button>'))}
  ${table('plain', row(3, '没有详情页'))}
  ${table('controls', controls)}`

async function within(run: (page: Page, hash: () => Promise<string>) => Promise<void>) {
  const opened = await openPage(browser, BODY, { head: `<style>[x-cloak]{display:none!important}${STYLE}</style>`, viewport: { width: 1200, height: 800 } })
  try {
    const { page } = opened
    await page.evaluate(() => {
      const action = window.element('#link-2')
      action.addEventListener('click', () => (action.dataset.opened = String(Number(action.dataset.opened) + 1)))
    })
    await run(page, () => page.evaluate(() => location.hash))
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('点行内非交互区域触发标题列的链接或动作一次，控件、带控件的格子、选择格、展开格与操作格不触发', async () => {
  await within(async (page, hash) => {
    for (const target of ['#edit-1', '#check-1', '#switch-1 .kxed-toggle-off', '#action .kxed-action-toggle-label', '#locked .kxed-badge']) {
      await page.click(target)
      expect(await hash(), target).toBe('')
    }
    // 滑块与状态文字之间的空隙，以及各格内容之外的留白。
    const gap = await page.evaluate(() => {
      const wrap = window.element('#switch-1')
      const input = window.element('input', wrap).getBoundingClientRect()
      return { x: input.right - wrap.getBoundingClientRect().left + 2, y: wrap.offsetHeight / 2 }
    })
    await page.click('#switch-1', { position: gap })
    for (const [target, x] of [
      ['#pick-1', 70],
      ['#actions-1', 190],
      ['#toggle-1', 190],
      ['#input', 190],
      ['#action', 190],
      ['#locked', 190],
      ['#expand', 90],
    ] as const) {
      await page.click(target, { position: { x, y: 10 } })
      expect(await hash(), target).toBe('')
    }

    expect(await page.isChecked('#check-1')).toBe(true)
    await page.click('#check-1')
    for (const [target, options] of [
      ['#text-1', {}],
      ['#name-1', { position: { x: 190, y: 10 } }],
      ['#link-1', {}],
    ] as const) {
      await page.evaluate(() => history.replaceState(null, '', location.pathname))
      await page.click(target, options)
      expect(await hash(), target).toBe('#detail-1')
    }
    expect(await page.locator('#contact-1[data-kxed-cell-focused], #name-1[data-kxed-cell-focused]').count()).toBe(0)

    await page.click('#text-2')
    expect(await page.getAttribute('#link-2', 'data-opened')).toBe('1')
  })
})

it('点勾选框旁的留白不画单元格焦点框，键盘移动与 Tab 到勾选框时焦点可见', async () => {
  await within(async (page) => {
    const outline = (selector: string) => page.locator(selector).evaluate((el) => getComputedStyle(el).outlineStyle)
    await page.click('#pick-3', { position: { x: 70, y: 10 } })
    expect(await page.getAttribute('#pick-3', 'data-kxed-cell-focused')).toBe('true')
    expect(await outline('#pick-3')).toBe('none')
    expect(await page.isChecked('#check-3')).toBe(false)

    await page.keyboard.press('ArrowRight')
    expect(await outline('#name-3')).toBe('solid')
    await page.focus('.kxed-table-scroll:has(#plain)')
    await page.keyboard.press('Tab')
    expect(await outline('#check-3')).toBe('solid')
    expect(await outline('#pick-3')).toBe('none')
    expect(await outline('#name-3')).toBe('none')
  })
})

it('拖选文字与点行收起下拉都不触发跳转', async () => {
  await within(async (page, hash) => {
    const box = defined(await page.locator('#text-1').boundingBox(), '文字的边界框')
    await page.mouse.move(box.x + 2, box.y + box.height / 2)
    await page.mouse.down()
    await page.mouse.move(box.x + box.width - 2, box.y + box.height / 2, { steps: 4 })
    await page.mouse.up()
    expect(await page.evaluate(() => window.defined(getSelection()).toString())).not.toBe('')
    expect(await hash()).toBe('')

    await page.click('#outside')
    await page.click('#filter')
    await page.locator('#filter-panel[data-kxed-placement]').waitFor()
    await page.click('#text-1')
    await page.locator('#filter-panel').waitFor({ state: 'hidden' })
    expect(await hash()).toBe('')
    await page.waitForFunction(() => !window.element('#filter-panel').hasAttribute('data-kxed-floating'))
    await page.click('#text-1')
    expect(await hash()).toBe('#detail-1')
  })
})

it('只有可点的行显示手型，没有记录链接的表点单元格仍是聚焦与高亮', async () => {
  await within(async (page, hash) => {
    const expected = { 'contact-1': 'pointer', 'name-2': 'pointer', 'pick-1': 'auto', 'actions-1': 'auto', 'toggle-1': 'auto', input: 'auto', action: 'auto', locked: 'auto', expand: 'auto', 'contact-3': 'auto', 'name-3': 'auto' }
    const cursors = await page.evaluate((ids) => Object.fromEntries(ids.map((id) => [id, getComputedStyle(window.element(`#${id}`)).cursor])), Object.keys(expected))
    expect(cursors).toStrictEqual(expected)

    await page.click('#text-3')
    expect(await hash()).toBe('')
    expect(await page.getAttribute('#contact-3', 'data-kxed-cell-focused')).toBe('true')
    expect(await page.getAttribute('#row-3', 'data-kxed-highlighted')).toBe('true')
  })
})
