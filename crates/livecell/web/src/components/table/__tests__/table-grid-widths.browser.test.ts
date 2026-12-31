import { readFileSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { expectReached, type OpenPageOptions } from '#tests/real-browser'
import { useTablePage } from './table-grid-page'

const within = useTablePage()

const COLUMN_TARGET = 'data-livecell-update="field:$table.NAME.cols" data-livecell-update-value=\'["code"]\' data-livecell-optimistic="false"'

// 与服务端输出同形：列显示已是默认时「重置」置灰且不带更新目标，否则带目标。
const columnTable = (name: string, atDefault = true) => `
  <div class="kxed-table-wrap" data-livecell-key="table:${name}">
    <details class="kxed-table-column-toggle"><summary id="${name}-columns">Columns</summary><div>
      <button id="${name}-all" type="button">All</button>
      <button id="${name}-reset" type="button" data-kxed-columns-reset="" ${atDefault ? 'disabled' : COLUMN_TARGET.replace('NAME', name)}>Reset</button>
    </div></details>
    <div class="kxed-table-scroll"><table class="kxed-table">
      <thead class="kxed-table-head"><tr>
        <th id="${name}-code" class="kxed-table-header-cell" style="width: 120px; min-width: 120px;">编码<span id="${name}-code-handle" class="kxed-col-resize-handle" data-kxed-col-resize="code" role="separator" tabindex="0"></span></th>
        <th id="${name}-note" class="kxed-table-header-cell">备注<span id="${name}-note-handle" class="kxed-col-resize-handle" data-kxed-col-resize="note" role="separator" tabindex="0"></span></th>
        ${atDefault ? '' : '<th class="kxed-table-header-cell">状态</th>'}
      </tr></thead>
      <tbody class="kxed-table-body"><tr class="kxed-table-row"><td class="kxed-table-cell">LIC-2026-ABCDEF-9999-LONG-TOKEN</td><td class="kxed-table-cell">Alpha</td>${atDefault ? '' : '<td class="kxed-table-cell">On</td>'}</tr></tbody>
    </table></div>
  </div>`

const columnPage = (inner: string) => `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none"><div id="host">${inner}</div></main>`

async function withColumnTables(inner: string, run: (page: Page, writes: () => number) => Promise<void>, init?: () => void, options: OpenPageOptions = {}) {
  const capabilities = JSON.stringify({ protocol: 1, transport: ['post'] })
  const failures = await within(
    columnPage(inner),
    async (page) => {
      let writes = 0
      // 发出的更新不回应：服务端的结果由用例用局部更新给出。
      await page.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ contentType: 'application/json', body: capabilities })
        writes += 1
        return undefined
      })
      await run(page, () => writes)
    },
    { ...options, init, files: { '/live': { type: 'application/json', body: capabilities } } },
  )
  expect(failures).toStrictEqual([])
}

const columnState = (page: Page, name: string) =>
  page.evaluate((id) => {
    const read = (column: string) => {
      const th = window.element(`#${id}-${column}`)
      const actual = Math.round(th.getBoundingClientRect().width)
      return { width: th.style.width, minWidth: th.style.minWidth, valueMatches: window.element(`#${id}-${column}-handle`).getAttribute('aria-valuenow') === String(actual), actual }
    }
    return { code: read('code'), note: read('note'), disabled: document.querySelector<HTMLButtonElement>(`#${id}-reset`)?.disabled, stored: localStorage.getItem(`kxed:table-col-widths:table:${id}`) }
  }, name)

const morphHost = (page: Page, inner: string) => page.evaluate((next) => window.kxedHooks.morph('p', window.element('#host'), next), `<div id="host">${inner}</div>`)

async function dragColumn(page: Page, handle: string, by: number) {
  const box = defined(await page.locator(handle).boundingBox(), `${handle} 的边界框`)
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width / 2 + by, box.y + box.height / 2)
  await page.mouse.up()
}

// 按到面板外就会收起它，每次先展开再点。
async function resetColumns(page: Page, name: string) {
  await page.click(`#${name}-columns`)
  await page.click(`#${name}-reset`)
}

it('改过列宽后「重置」可点，点击后回到声明宽度并删掉存储，不发服务端写入，局部更新后仍是默认', async () => {
  await withColumnTables(columnTable('orders'), async (page, writes) => {
    const initial = await columnState(page, 'orders')
    expect(initial, '列与列宽都是默认时置灰').toMatchObject({ disabled: true, stored: null, code: { width: '120px', minWidth: '120px', valueMatches: true }, note: { width: '', minWidth: '', valueMatches: true } })

    const changes: Array<[string, () => Promise<void>]> = [
      ['拖拽', () => dragColumn(page, '#orders-code-handle', 60)],
      ['键盘', () => page.press('#orders-note-handle', 'ArrowRight')],
      ['双击', () => page.dblclick('#orders-code-handle')],
    ]
    for (const [name, change] of changes) {
      await change()
      expect((await columnState(page, 'orders')).disabled, `${name}调宽后可点`).toBe(false)
      await morphHost(page, columnTable('orders'))
      const kept = await columnState(page, 'orders')
      expect(kept.disabled, `${name}调宽后局部更新不把按钮盖回置灰`).toBe(false)
      expect(kept.stored).not.toBe(null)

      await resetColumns(page, 'orders')
      expect(await columnState(page, 'orders'), `${name}调宽后重置`).toStrictEqual(initial)
      await morphHost(page, columnTable('orders'))
      expect(await columnState(page, 'orders'), `${name}重置后局部更新`).toStrictEqual(initial)
      await page.click('#orders-columns')
    }

    await page.press('#orders-note-handle', 'ArrowRight')
    await page.click('#orders-columns')
    await page.press('#orders-reset', 'Enter')
    expect(await columnState(page, 'orders')).toStrictEqual(initial)
    // 按钮随即置灰，焦点交给旁边的按钮，不落到 body。
    await expectReached(page, '', 'orders-all')
    expect(writes(), '列显示没变，不写服务端').toBe(0)
  })
})

it('列显示不是默认又存有列宽时，一次「重置」两样都恢复', async () => {
  await withColumnTables(
    columnTable('orders', false),
    async (page, writes) => {
      expect(await columnState(page, 'orders')).toMatchObject({ disabled: false, code: { width: '260px' }, note: { width: '90px' } })
      await resetColumns(page, 'orders')
      await expect.poll(writes).toBe(1)
      expect(await columnState(page, 'orders')).toMatchObject({ stored: null, code: { width: '120px', minWidth: '120px' }, note: { width: '', minWidth: '' } })
      await morphHost(page, columnTable('orders'))
      expect(await columnState(page, 'orders')).toMatchObject({ disabled: true, stored: null, code: { width: '120px', minWidth: '120px', valueMatches: true }, note: { width: '', minWidth: '' } })
    },
    storeOldWidths,
  )
})

it('同页两张表各自「重置」，存储不可用时也能恢复列宽', async () => {
  const both = columnTable('orders') + columnTable('users')
  const check = async (page: Page) => {
    await dragColumn(page, '#orders-code-handle', 40)
    expect((await columnState(page, 'users')).disabled, '另一张表不受影响').toBe(true)
    await dragColumn(page, '#users-code-handle', 70)
    await page.press('#users-note-handle', 'ArrowRight')
    const users = await columnState(page, 'users')
    await resetColumns(page, 'orders')
    expect(await columnState(page, 'orders')).toMatchObject({ disabled: true, stored: null, code: { width: '120px', minWidth: '120px' } })
    expect(await columnState(page, 'users')).toStrictEqual(users)
    expect(users.disabled).toBe(false)
    await morphHost(page, both)
    expect(await columnState(page, 'orders')).toMatchObject({ disabled: true, code: { width: '120px' } })
    expect(await columnState(page, 'users')).toStrictEqual(users)
  }
  await withColumnTables(both, check)
  await withColumnTables(both, check, () => {
    const deny = () => {
      throw new DOMException('denied', 'SecurityError')
    }
    Object.assign(Storage.prototype, { setItem: deny, removeItem: deny })
  })
})

const storeOldWidths = () => localStorage.setItem('kxed:table-col-widths:table:orders', JSON.stringify({ code: 260, note: 90 }))

const withoutPanel = columnTable('orders').replace(/<details[\s\S]*<\/details>/, '')

it('没有列设置面板的表调宽后不写存储，局部更新后宽度保持，刷新后回到声明宽度', async () => {
  await withColumnTables(withoutPanel, async (page) => {
    const initial = await columnState(page, 'orders')
    const changes: Array<[string, () => Promise<void>]> = [
      ['拖拽', () => dragColumn(page, '#orders-code-handle', 60)],
      ['键盘', () => page.press('#orders-note-handle', 'ArrowRight')],
      ['双击', () => page.dblclick('#orders-code-handle')],
    ]
    let previous = initial
    for (const [name, change] of changes) {
      await change()
      const changed = await columnState(page, 'orders')
      expect([changed.code.width, changed.note.width], `${name}当场生效`).not.toStrictEqual([previous.code.width, previous.note.width])
      expect(changed.stored, `${name}不写存储`).toBe(null)
      await morphHost(page, withoutPanel)
      expect(await columnState(page, 'orders'), `${name}后局部更新`).toStrictEqual(changed)
      previous = changed
    }
    await page.reload()
    await page.waitForFunction(() => document.querySelector('#orders-code-handle')?.hasAttribute('aria-valuenow'))
    expect(await columnState(page, 'orders')).toStrictEqual(initial)
  })
})

it('没有列设置面板的表不套用存储里遗留的旧列宽', async () => {
  const declared = { code: { width: '120px', minWidth: '120px' }, note: { width: '', minWidth: '' } }
  await withColumnTables(
    withoutPanel,
    async (page) => {
      expect(await columnState(page, 'orders')).toMatchObject(declared)
      await morphHost(page, withoutPanel)
      expect(await columnState(page, 'orders')).toMatchObject(declared)
    },
    storeOldWidths,
  )
})

// 空白 iframe 与页面同源、共用 localStorage，它的写入会让页面收到浏览器真实派发的 storage 事件，等同另一个标签页。
const addOtherTab = (page: Page) =>
  page.evaluate(() => {
    const frame = document.createElement('iframe')
    frame.id = 'other-tab'
    document.body.append(frame)
  })

// 另一个标签页先写存储，本页在收到事件之前紧接着按键调宽；pressed 为空时只写存储。
const otherTabWrites = (page: Page, next: Record<string, number> | null, pressed = '') =>
  page.evaluate(
    ([value, handle]) => {
      const key = 'kxed:table-col-widths:table:orders'
      const storage = window.defined(window.element<HTMLIFrameElement>('#other-tab').contentWindow).localStorage
      if (value) storage.setItem(key, JSON.stringify(value))
      else storage.removeItem(key)
      if (handle) window.element(handle).dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
      return JSON.parse(localStorage.getItem(key) ?? 'null') as Record<string, number> | null
    },
    [next, pressed] as const,
  )

it('调宽只改自己这一列，不把另一个标签页刚做的重置或调宽写回旧值', async () => {
  await withColumnTables(
    columnTable('orders'),
    async (page) => {
      await addOtherTab(page)
      const widened = defined(await otherTabWrites(page, { code: 200, note: 90 }, '#orders-note-handle'), '合并后的列宽')
      expect(widened, '另一页改过的列保留新值').toStrictEqual({ code: 200, note: expect.any(Number) })
      expect(widened.note).toBeGreaterThan(90)
      expect(Object.keys(defined(await otherTabWrites(page, null, '#orders-note-handle'), '重置后的列宽')), '另一页重置掉的列不写回').toStrictEqual(['note'])
      await expect.poll(async () => (await columnState(page, 'orders')).code.width, { message: '重置掉的列回到声明宽度' }).toBe('120px')
    },
    storeOldWidths,
  )
})

it('另一个标签页调宽或重置后，本页的列宽与「重置」按钮跟着更新', async () => {
  await withColumnTables(columnTable('orders') + columnTable('users'), async (page) => {
    const initial = await columnState(page, 'orders')
    await dragColumn(page, '#users-code-handle', 70)
    const users = await columnState(page, 'users')
    await addOtherTab(page)
    await otherTabWrites(page, { code: 260, note: 90 })
    await expect.poll(() => columnState(page, 'orders')).toMatchObject({ disabled: false, code: { width: '260px' }, note: { width: '90px' } })
    await otherTabWrites(page, { code: 300 })
    await expect.poll(() => columnState(page, 'orders')).toMatchObject({ disabled: false, code: { width: '300px' }, note: { width: '', valueMatches: true } })
    await otherTabWrites(page, null)
    await expect.poll(() => columnState(page, 'orders')).toStrictEqual(initial)
    expect(await columnState(page, 'users'), '别的表不受影响').toStrictEqual(users)
  })
})

it('点筛选区的「重置」只清筛选，列宽与存储保持不变', async () => {
  const filters = `<button id="filter-reset" type="button" data-livecell-click="$table.orders.$filters" data-livecell-params='["reset"]'>Reset</button>`
  const inner = columnTable('orders').replace(/(<div class="kxed-table-wrap"[^>]*>)/, (wrap) => wrap + filters)
  await withColumnTables(inner, async (page, writes) => {
    await dragColumn(page, '#orders-code-handle', 60)
    const dragged = await columnState(page, 'orders')
    expect(dragged.stored).not.toBe(null)
    await page.click('#filter-reset')
    await expect.poll(writes).toBe(1)
    expect(await columnState(page, 'orders'), '点击后').toStrictEqual(dragged)
    await morphHost(page, inner)
    expect(await columnState(page, 'orders'), '局部更新后').toStrictEqual(dragged)
  })
})

// 与服务端输出同形：code 列声明 22rem 且截断，表头与每行都读同一个宽度变量；展开行里嵌一张有同名列的表。
const DECLARED = 'style="width:var(--kxed-col-code, 22rem)"'
const truncated = (text: string) => `<td class="kxed-table-cell" data-cell ${DECLARED}><span class="kxed-table-truncate"><span class="kxed-table-truncate-text">${text}</span></span></td>`
const declaredTable = (rows: string[], columnFirst = false) => {
  const note = '<th id="orders-note" class="kxed-table-header-cell">备注<span id="orders-note-handle" class="kxed-col-resize-handle" data-kxed-col-resize="note" role="separator" tabindex="0"></span></th>'
  const code = `<th id="orders-code" class="kxed-table-header-cell" ${DECLARED}>编码<span id="orders-code-handle" class="kxed-col-resize-handle" data-kxed-col-resize="code" role="separator" tabindex="0"></span></th>`
  const body = rows.map((text) => `<tr class="kxed-table-row">${columnFirst ? truncated(text) + '<td class="kxed-table-cell">Alpha</td>' : '<td class="kxed-table-cell">Alpha</td>' + truncated(text)}</tr>`).join('')
  const nested = `<tr class="kxed-table-expanded-row"><td colspan="2"><div style="width: 600px"><table class="kxed-table" style="--kxed-col-code:initial"><tbody><tr class="kxed-table-row"><td id="nested" class="kxed-table-cell" ${DECLARED}>x</td><td class="kxed-table-cell">y</td></tr></tbody></table></div></td></tr>`
  return `
  <div class="kxed-table-wrap" data-livecell-key="table:orders" style="width: 1200px;">
    <details class="kxed-table-column-toggle"><summary id="orders-columns">Columns</summary><div><button id="orders-reset" type="button" data-kxed-columns-reset="" disabled>Reset</button></div></details>
    <div class="kxed-table-scroll"><table class="kxed-table" style="--kxed-col-code:initial">
      <thead class="kxed-table-head"><tr>${columnFirst ? code + note : note + code}</tr></thead>
      <tbody class="kxed-table-body">${body}${nested}</tbody>
    </table></div>
  </div>`
}
const LONG_TEXT = 'https://links.example.com/landing/very-long-campaign-path/abcdefghijklmnop?source=spring-sale'

const declaredWidthsOnScreen = (page: Page) =>
  page.evaluate(() => {
    const width = (element: Element) => Math.round(element.getBoundingClientRect().width)
    return { header: width(window.element('#orders-code')), cells: Array.from(document.querySelectorAll('[data-cell]'), width), nested: width(window.element('#nested')) }
  })

// 产品页面的 box-sizing 是 border-box，声明的 22rem 含内边距。
const wideViewport = { viewport: { width: 1400, height: 800 }, head: '<style>*{box-sizing:border-box}</style>' }

it.each([
  ['有列设置面板', (html: string) => html],
  ['没有列设置面板', (html: string) => html.replace(/<details[\s\S]*<\/details>/, '')],
])('声明了宽度的截断列能拖窄也能拖宽，表头与每行同宽，局部更新后不错位：%s', async (_name, shape) => {
  await withColumnTables(
    shape(declaredTable([LONG_TEXT, 'short'])),
    async (page) => {
      expect(await declaredWidthsOnScreen(page)).toStrictEqual({ header: 352, cells: [352, 352], nested: 352 })
      await dragColumn(page, '#orders-code-handle', -72)
      expect(await declaredWidthsOnScreen(page), '往窄拖').toStrictEqual({ header: 280, cells: [280, 280], nested: 352 })
      await morphHost(page, shape(declaredTable(['new row', LONG_TEXT, 'more'])))
      expect(await declaredWidthsOnScreen(page), '换了行').toStrictEqual({ header: 280, cells: [280, 280, 280], nested: 352 })
      await morphHost(page, shape(declaredTable([LONG_TEXT], true)))
      expect(await declaredWidthsOnScreen(page), '换了列顺序').toStrictEqual({ header: 280, cells: [280], nested: 352 })
      await dragColumn(page, '#orders-code-handle', 200)
      expect(await declaredWidthsOnScreen(page), '往宽拖').toStrictEqual({ header: 480, cells: [480], nested: 352 })
      await dragColumn(page, '#orders-code-handle', -460)
      expect(await declaredWidthsOnScreen(page), '截断列停在 8rem').toStrictEqual({ header: 128, cells: [128], nested: 352 })
    },
    undefined,
    wideViewport,
  )
})

// 屏幕上的宽度、手柄报出的值与存储的值，三者应当一致。
const codeWidths = async (page: Page) => {
  const { code, stored } = await columnState(page, 'orders')
  return { onScreen: code.actual, valueMatches: code.valueMatches, stored: (JSON.parse(stored ?? '{}') as Record<string, number>).code }
}

it.each([
  ['截断列', 128, (html: string) => html],
  ['声明了 min_width 的列', 200, (html: string) => html.replaceAll(DECLARED, DECLARED.replace(/"$/, ';min-width:200px"'))],
])('%s拖到最窄、再按键调窄，存下的都是屏幕上的宽度，刷新后不变', async (_name, floor, shape) => {
  await withColumnTables(
    shape(declaredTable([LONG_TEXT, 'short'])),
    async (page) => {
      const narrowest = { onScreen: floor, valueMatches: true, stored: floor }
      await dragColumn(page, '#orders-code-handle', -340)
      expect(await codeWidths(page), '拖拽').toStrictEqual(narrowest)
      await page.press('#orders-code-handle', 'ArrowLeft')
      expect(await codeWidths(page), '按键').toStrictEqual(narrowest)
      await page.reload()
      await page.waitForFunction(() => document.querySelector('#orders-code-handle')?.hasAttribute('aria-valuenow'))
      expect(await codeWidths(page), '刷新后').toStrictEqual(narrowest)
      await page.press('#orders-code-handle', 'ArrowRight')
      expect(await codeWidths(page), '往宽调一格').toStrictEqual({ onScreen: floor + 16, valueMatches: true, stored: floor + 16 })
    },
    undefined,
    wideViewport,
  )
})

it('存储里比最小宽度还窄的旧值，按最小宽度恢复，下次调宽时一并更正；数据行后到时也一样', async () => {
  await withColumnTables(
    declaredTable([]),
    async (page) => {
      await morphHost(page, declaredTable([LONG_TEXT, 'short']))
      expect(await codeWidths(page), '数据行到达').toMatchObject({ onScreen: 128, valueMatches: true })
      await page.press('#orders-note-handle', 'ArrowRight')
      expect(await codeWidths(page), '调别的列').toStrictEqual({ onScreen: 128, valueMatches: true, stored: 128 })
      await addOtherTab(page)
      await otherTabWrites(page, { code: 300 })
      await expect.poll(async () => (await codeWidths(page)).onScreen).toBe(300)
      await otherTabWrites(page, { code: 72 })
      await expect.poll(async () => (await columnState(page, 'orders')).code, { message: '别的标签页写来的窄值' }).toMatchObject({ actual: 128, valueMatches: true, minWidth: '128px' })
    },
    () => localStorage.setItem('kxed:table-col-widths:table:orders', JSON.stringify({ code: 72 })),
    wideViewport,
  )
})

it('占满剩余宽度的列（grow）也能拖窄，让出的宽度给别的列', async () => {
  await withColumnTables(
    declaredTable([LONG_TEXT, 'short']).replaceAll('22rem', '100%'),
    async (page) => {
      const before = await declaredWidthsOnScreen(page)
      await dragColumn(page, '#orders-code-handle', -300)
      expect(await declaredWidthsOnScreen(page)).toStrictEqual({ ...before, header: before.header - 300, cells: before.cells.map((width) => width - 300) })
    },
    undefined,
    wideViewport,
  )
})

it('声明了宽度的列用键盘调窄，刷新后已存的更窄宽度生效，「重置」回到声明宽度', async () => {
  await withColumnTables(
    declaredTable([LONG_TEXT, 'short']),
    async (page) => {
      for (let i = 0; i < 3; i += 1) await page.press('#orders-code-handle', 'ArrowLeft')
      expect(await declaredWidthsOnScreen(page)).toStrictEqual({ header: 304, cells: [304, 304], nested: 352 })
      await page.reload()
      await page.waitForFunction(() => document.querySelector('#orders-code-handle')?.hasAttribute('aria-valuenow'))
      expect(await declaredWidthsOnScreen(page), '刷新后').toStrictEqual({ header: 304, cells: [304, 304], nested: 352 })
      await resetColumns(page, 'orders')
      expect(await declaredWidthsOnScreen(page), '重置后').toStrictEqual({ header: 352, cells: [352, 352], nested: 352 })
      await morphHost(page, declaredTable([LONG_TEXT]))
      expect(await declaredWidthsOnScreen(page)).toStrictEqual({ header: 352, cells: [352], nested: 352 })
      expect(await page.evaluate(() => localStorage.length)).toBe(0)

      await page.click('#orders-columns')
      await page.dblclick('#orders-code-handle')
      const fitted = await declaredWidthsOnScreen(page)
      expect(fitted.cells, '双击自适应后表头与单元格同宽').toStrictEqual([fitted.header])
      expect(fitted.header).toBeGreaterThan(352)
    },
    undefined,
    wideViewport,
  )
})

it('窄屏卡片藏起列设置时，仍按有面板的表保留已存列宽', async () => {
  const stacked = columnTable('orders')
    .replace('<details', '<div class="kxed-table-block"><div class="kxed-table-toolbar"><div class="kxed-table-toolbar-options"><details')
    .replace('</details>', '</details></div></div>')
    .replace('<div class="kxed-table-scroll"><table class="kxed-table"', '<div class="kxed-table-panel"><div class="kxed-table-scroll"><table class="kxed-table" data-stack="narrow"')
    .concat('</div></div>')
  await withColumnTables(
    stacked,
    async (page) => {
      expect(await page.isVisible('#orders-columns')).toBe(false)
      await morphHost(page, stacked)
      const state = await columnState(page, 'orders')
      expect(state).toMatchObject({ disabled: false, code: { width: '260px' }, note: { width: '90px' } })
      expect(state.stored).toBe(JSON.stringify({ code: 260, note: 90 }))
    },
    storeOldWidths,
    { viewport: { width: 390, height: 800 }, head: `<style>${readFileSync(ASSETS + 'table-stack.css', 'utf8')}</style>` },
  )
})
