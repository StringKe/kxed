import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import { defined } from '#tests/defined'
import type { Browser, Locator, Page } from 'playwright-core'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const core = ['tokens', 'tokens-components', 'motion', 'livecell', 'input', 'components', 'surface', 'buttons', 'tables', 'table-tools', 'fly-table-ux']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, extra: string[], run: (page: Page) => Promise<void>) {
  const head = `<style>${[...core, ...extra].map(css).join('\n')}</style>`
  const opened = await openPage(browser, body, { head })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('基础表格的表头、正文与汇总共用密度，加载 Table 后保留自定义间距', async () => {
  const body = `
    <div class="kxed-table-scroll">
      <table class="kxed-table" data-density="middle">
        <thead><tr><th class="kxed-table-header-cell">客户</th></tr></thead>
        <tbody><tr><td class="kxed-table-cell">张三</td></tr></tbody>
        <tfoot><tr><td class="kxed-table-summary-cell">合计</td></tr></tfoot>
      </table>
    </div>`
  await within(body, [], async (page) => {
    const padding = (density?: string) =>
      page.locator('table').evaluate((table: HTMLElement, value) => {
        if (value) table.dataset.density = value
        return [...table.querySelectorAll('th, td')].map((cell) => getComputedStyle(cell).padding)
      }, density)
    expect(await padding()).toStrictEqual(Array(3).fill('7px 10px'))
    expect(await padding('large')).toStrictEqual(Array(3).fill('12px 16px'))
    for (const density of ['small', 'compact']) expect(await padding(density)).toStrictEqual(Array(3).fill('4px 8px'))
    await page.addStyleTag({ content: css('table-view') })
    expect(await padding('middle')).toStrictEqual(Array(3).fill('7px 10px'))
    await page.locator('table').evaluate((table: HTMLElement) => {
      table.style.setProperty('--kxed-table-cell-x', '15px')
      table.style.setProperty('--kxed-table-cell-y', '6px')
    })
    expect(await padding()).toStrictEqual(Array(3).fill('6px 15px'))
  })
})

it('可点行的悬停底色带主色，与灰底区块、选中行、选中且悬停的行两两不同，明暗都成立', async () => {
  const row = (id: string, selected: boolean) => `<tr class="kxed-table-row" id="${id}" aria-selected="${selected}"><td class="kxed-table-cell"><a href="#" data-kxed-row-link>${id}</a></td></tr>`
  const body = `<div id="block" style="background:var(--kxed-block-bg)"><table class="kxed-table"><tbody class="kxed-table-body">${row('plain', false)}${row('chosen', true)}</tbody></table></div>`
  await within(body, [], async (page) => {
    await page.addStyleTag({ content: '.kxed-table-row { transition: none !important }' })
    for (const scheme of ['light', 'dark']) {
      await page.evaluate((value) => document.documentElement.style.setProperty('color-scheme', value), scheme)
      // 画到 canvas 上读像素，各种颜色写法归一成 rgb。
      const color = (id: string) =>
        page.locator(id).evaluate((el) => {
          const context = window.defined(document.createElement('canvas').getContext('2d'))
          context.fillStyle = getComputedStyle(el).backgroundColor
          context.fillRect(0, 0, 1, 1)
          return Array.from(context.getImageData(0, 0, 1, 1).data.subarray(0, 3))
        })
      await page.mouse.move(5, 500)
      const [block, rest, selected] = [await color('#block'), await color('#plain'), await color('#chosen')]
      await page.hover('#plain')
      const hover = await color('#plain')
      await page.hover('#chosen')
      const both = await color('#chosen')
      expect(new Set([block, rest, selected, hover, both].map(String)).size, scheme).toBe(5)
      expect(hover[2] - hover[0], `${scheme} ${hover.join(' ')}`).toBeGreaterThan(20)
    }
  })
})

it('详情里单行取值的上下留白相等，横排竖排都成立', async () => {
  const list = (id: string, look: string) => `<div id="${id}" style="width:600px;padding:16px"><dl class="kxed-infolist ${look}"><div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label">路径</dt><dd class="kxed-infolist-entry-value">承接站</dd></div></dl></div>`
  await within(list('across', 'kxed-infolist-horizontal') + list('down', ''), ['infolist', 'descriptions'], async (page) => {
    const gaps = await page.evaluate(() =>
      ['across', 'down'].map((id) => {
        const outer = window.element(`#${id}`).getBoundingClientRect()
        const text = (selector: string) => {
          const range = document.createRange()
          range.selectNodeContents(window.element(`#${id} ${selector}`))
          return range.getBoundingClientRect()
        }
        return Math.abs(text('dt').top - outer.top - (outer.bottom - text('dd').bottom))
      }),
    )
    for (const gap of gaps) expect(gap).toBeLessThan(1.5)
  })
})

it('外层容器赋的留白盖过密度档，赋的外框画到表格上', async () => {
  const table = `<div class="kxed-table-wrap"><div class="kxed-table-block"><div class="kxed-table-panel"><div class="kxed-table-scroll"><table class="kxed-table" data-density="middle">
      <thead class="kxed-table-head"><tr><th class="kxed-table-header-cell">客户</th></tr></thead>
      <tbody><tr><td class="kxed-table-cell">张三</td></tr></tbody></table></div></div></div></div>`
  const body = `
    <div style="--kxed-table-pad-x: 15px; --kxed-table-pad-y: 6px">${table}<ul class="kxed-list kxed-list-bordered" data-density="small"><li class="kxed-list-item">客户</li></ul></div>
    <div style="--kxed-table-border: 2px solid red; --kxed-table-radius: 9px; --kxed-table-inner-radius: 7px; --kxed-table-frame-bg: rgb(1, 2, 3)">${table}</div>`
  await within(body, ['table-view', 'list'], async (page) => {
    const padded = await page.locator('div:nth-of-type(1) > :is(.kxed-table-wrap, ul) :is(th, td, li)').evaluateAll((nodes) => nodes.map((node) => getComputedStyle(node).padding))
    expect(padded).toStrictEqual(Array(3).fill('6px 15px'))
    const frames = await page.locator('.kxed-table-panel').evaluateAll((nodes) =>
      nodes.map((node) => {
        const style = getComputedStyle(node)
        return [style.borderTopWidth, style.borderTopLeftRadius, style.backgroundColor, getComputedStyle(window.element('th', node)).borderTopLeftRadius, getComputedStyle(window.element('td', node)).borderBottomRightRadius]
      }),
    )
    expect(frames).toStrictEqual([
      ['0px', '0px', 'rgba(0, 0, 0, 0)', '0px', '0px'],
      ['2px', '9px', 'rgb(1, 2, 3)', '7px', '7px'],
    ])
  })
})

it('Descriptions 和 List 的显式密度无需加载 Table 就能生效', async () => {
  const entry = '<div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label">姓名</dt><dd class="kxed-infolist-entry-value">张三</dd></div>'
  const body = `
    <dl class="kxed-infolist" data-kxed-surface="filled" data-density="middle">${entry}</dl>
    <dl class="kxed-infolist kxed-infolist-horizontal" data-kxed-surface="card" data-density="small">${entry}</dl>
    <ul class="kxed-list kxed-list-bordered" data-density="middle"><li class="kxed-list-item">客户</li></ul>`
  await within(body, ['infolist', 'descriptions', 'list'], async (page) => {
    const cells = page.locator('[data-kxed-surface="filled"] > div, [data-kxed-surface="card"] :is(dt, dd), li')
    const densities = ['small', 'compact', 'middle', 'large']
    for (let i = 0; i < densities.length ** 2; i++) {
      const selected = [densities[i % 4], densities[Math.floor(i / 4)], densities[(i + 1) % 4]]
      await page.locator('[data-density]').evaluateAll((blocks: HTMLElement[], values) => blocks.forEach((block, n) => (block.dataset.density = values[n])), selected)
      const padded = await cells.evaluateAll((nodes) => nodes.map((node) => getComputedStyle(node).padding))
      const expected = selected.map((value) => (value === 'large' ? '12px 16px' : value === 'middle' ? '8px 12px' : '4px 8px'))
      expect(padded, selected.join('/')).toStrictEqual([expected[0], expected[1], expected[1], expected[2]])
    }
  })
})

it('详情缺省两列，label 在值上方', async () => {
  const entry = '<div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label">姓名</dt><dd class="kxed-infolist-entry-value">张三</dd></div>'
  await within(`<dl class="kxed-infolist" style="width:600px">${entry}${entry}</dl>`, ['infolist'], async (page) => {
    const boxes = await page.locator('dt, dd').evaluateAll((nodes) => nodes.map((node) => [node.getBoundingClientRect().x, node.getBoundingClientRect().y]))
    const [label, value, nextLabel] = boxes
    expect(value[0]).toBe(label[0])
    expect(value[1] > label[1], '值排在 label 下方').toBeTruthy()
    expect(nextLabel[1]).toBe(label[1])
    expect(nextLabel[0] > label[0], '第二条在同一行的第二列').toBeTruthy()
  })
})

it('横排详情里隐藏 label 的条目，值占满整行', async () => {
  const label = (cls: string) => `<div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label ${cls}">目标</dt><dd class="kxed-infolist-entry-value">值</dd></div>`
  const body = `<dl class="kxed-infolist kxed-infolist-horizontal" style="width:600px">${label('')}${label('kxed-sr-only')}</dl>`
  await within(body, ['infolist', 'descriptions'], async (page) => {
    const widths = await page.locator('dd').evaluateAll((nodes: HTMLElement[]) => nodes.map((node) => [node.offsetWidth, window.defined(node.parentElement).offsetWidth] as const))
    expect(widths[0][0] < widths[0][1], '有 label 时值让出 label 那一列').toBeTruthy()
    expect(widths[1][0]).toBe(widths[1][1])
  })
})

it('搜索框、筛选下拉和普通输入框共用边框色，展开筛选时保留焦点环', async () => {
  const body = `<input type="search" class="kxed-table-search"><div class="kxed-input-wrap"><input class="kxed-input"></div>
    <button class="kxed-light-filter-trigger" aria-expanded="false">等级</button>`
  await within(body, ['filter-layout', 'filter-light'], async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    const border = (selector: string) => page.locator(selector).evaluate((el) => getComputedStyle(el).border)
    const trigger = '.kxed-light-filter-trigger'
    const input = '.kxed-table-search'
    expect(await border(input)).toBe(await border('.kxed-input-wrap'))
    expect(await border(trigger)).toBe(await border(input))
    await page.hover(input)
    const hover = await border(input)
    await page.hover(trigger)
    expect(await border(trigger)).toBe(hover)
    await page.focus(input)
    await page.locator(trigger).evaluate((el) => el.setAttribute('aria-expanded', 'true'))
    expect(await border(trigger)).toBe(await border(input))
  })
})

it('同一张表的表头全选框与行勾选框在亮暗两套主题的各状态下外观一致', async () => {
  const body = `
    <table class="kxed-table">
      <thead><tr><th class="kxed-table-header-cell"><button type="button" role="checkbox" class="kxed-table-select-all"></button></th></tr></thead>
      <tbody><tr><td class="kxed-table-cell"><input type="checkbox" class="kxed-checkbox"></td></tr></tbody>
    </table>`
  // color.css 提供 data-kxed-theme 切换 color-scheme。
  await within(body, ['color', 'table-view'], async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    const head = page.locator('button')
    const row = page.locator('input')
    const look = (control: Locator) =>
      control.evaluate((el) => {
        for (const animation of el.getAnimations({ subtree: true })) animation.finish()
        const box = getComputedStyle(el)
        const mark = getComputedStyle(el, '::before')
        // outline 为 none 时 outlineColor 跟随各自的文字色，不可见，不参与比较。
        return [
          box.outlineStyle === 'none' ? 'none' : `${box.outlineStyle} ${box.outlineColor} ${box.outlineOffset}`,
          ...(['width', 'height', 'borderRadius', 'borderWidth', 'borderColor', 'backgroundColor', 'cursor'] as const).map((key) => box[key]),
          ...(['width', 'height', 'borderColor', 'borderWidth', 'rotate', 'scale'] as const).map((key) => mark[key]),
        ]
      })
    for (const theme of ['light', 'dark']) {
      await page.evaluate((theme) => document.documentElement.setAttribute('data-kxed-theme', theme), theme)
      for (const state of ['false', 'true', 'mixed']) {
        for (const disabled of [false, true]) {
          await head.evaluate((el, [state, disabled]) => Object.assign(el, { ariaChecked: state, disabled }), [state, disabled] as const)
          await row.evaluate((el, [state, disabled]) => Object.assign(el, { checked: state === 'true', indeterminate: state === 'mixed', disabled }), [state, disabled] as const)
          const label = `${theme} ${state} disabled=${disabled}`
          await page.mouse.move(500, 500)
          expect(await look(head), label).toStrictEqual(await look(row))
          await head.hover()
          const hovered = await look(head)
          await row.hover()
          expect(hovered, `${label} hover`).toStrictEqual(await look(row))
        }
      }
      await head.evaluate((el: HTMLButtonElement) => (el.disabled = false))
      await row.evaluate((el: HTMLInputElement) => (el.disabled = false))
      await page.mouse.move(500, 500)
      await head.focus()
      await page.keyboard.press('Shift')
      const focused = await look(head)
      await row.focus()
      expect(focused, `${theme} focus-visible`).toStrictEqual(await look(row))
      expect(focused[0]).toMatch(/^solid /)
      await row.blur()
    }
  })
})

it('树表父行在半选时显示表头同款横杠，切换后恢复勾号和空框', async () => {
  const body = '<button class="kxed-table-select-all" aria-checked="mixed"></button><input type="checkbox" class="kxed-checkbox">'
  // 穿梭框的全选也有半选，那种页面不加载 table-view。
  await within(body, [], async (page) => {
    for (const size of ['xs', 'sm', 'md', 'lg']) {
      const states = await page.evaluate((size) => {
        const row = window.element<HTMLInputElement>('input')
        const head = window.element('button')
        row.dataset.kxedSize = size
        head.style.setProperty('--kxed-check-size', getComputedStyle(row).getPropertyValue('--kxed-check-size'))
        const mark = (el: Element) => {
          const style = getComputedStyle(el, '::before')
          return [getComputedStyle(el).backgroundColor, style.width, style.height, style.borderBottomWidth, style.rotate, style.scale]
        }
        return [false, 'mixed', true, 'mixed', false]
          .map((state) => {
            row.checked = state === true
            row.indeterminate = state === 'mixed'
            for (const animation of row.getAnimations({ subtree: true })) animation.finish()
            return mark(row)
          })
          .concat([mark(head)])
      }, size)
      const [empty, mixed, checked, again, reset, header] = states
      expect(mixed).toStrictEqual(header)
      expect(mixed[4], '横杠是水平的').toBe('none')
      expect(mixed).toStrictEqual(again)
      expect(empty).toStrictEqual(reset)
      expect(empty).not.toStrictEqual(mixed)
      expect(checked).not.toStrictEqual(mixed)
    }
  })
})

async function expectIcon(icon: Locator, container: Awaited<ReturnType<Locator['boundingBox']>>, width: number) {
  const box = defined(await icon.boundingBox(), '图标的布局盒')
  const outer = defined(container, '容器的布局盒')
  expect(box.width).toBe(width)
  const offset = box.x + box.width / 2 - outer.x - outer.width / 2
  expect(Math.abs(offset) < 1, `图标水平偏移 ${offset}px`).toBeTruthy()
}

it('独立 EmptyState 的默认和紧凑图标保持各自尺寸并居中', async () => {
  const icon = '<div class="kxed-empty-icon" aria-hidden="true"><svg viewBox="0 0 64 48"></svg></div>'
  const body = `<div class="kxed-empty">${icon}</div><div class="kxed-empty kxed-empty-simple">${icon}</div>`
  await within(body, ['feedback'], async (page) => {
    const states = page.locator('.kxed-empty')
    await expectIcon(states.first().locator('svg'), await states.first().boundingBox(), 48)
    await expectIcon(states.last().locator('svg'), await states.last().boundingBox(), 40)
  })
})

it('无数据和筛选无结果时，图标均在整行居中，不依赖其他反馈组件', async () => {
  const body = `
    <div class="kxed-table-scroll" style="max-width:1092px">
      <table class="kxed-table" data-stack="narrow">
        <thead class="kxed-table-head"><tr><th>客户</th><th>电话</th></tr></thead>
        <tbody class="kxed-table-body">
          <tr class="kxed-table-row" data-state="empty"><td class="kxed-table-empty" colspan="2">
            <div class="kxed-empty-icon" aria-hidden="true"><svg viewBox="0 0 64 48"></svg></div>
            <p class="kxed-label">暂无客户</p>
          </td></tr>
          <tr class="kxed-table-row" data-state="empty"><td class="kxed-table-empty" colspan="2">
            <div class="kxed-empty-icon" aria-hidden="true"><svg viewBox="0 0 24 24" width="1em" height="1em"></svg></div>
            <p class="kxed-label">没有匹配结果</p>
            <div class="kxed-table-state-actions"><a class="kxed-button" href="/">清除筛选</a></div>
          </td></tr>
          <tr class="kxed-table-row" data-state="error"><td class="kxed-table-error" colspan="2"><div role="alert">读取失败</div></td></tr>
          <tr class="kxed-table-row" data-state="forbidden"><td class="kxed-table-forbidden" colspan="2"><p class="kxed-label">无权查看</p></td></tr>
        </tbody>
      </table>
    </div>`
  await within(body, ['table-view', 'table-stack'], async (page) => {
    const expectCentered = async () => {
      const table = defined(await page.locator('table').boundingBox(), '表格的布局盒')
      const icons = await page.locator('.kxed-empty-icon').all()
      expect(icons.length).toBe(2)
      for (const icon of icons) await expectIcon(icon, table, 48)
      const cells = await page.locator('.kxed-table-error, .kxed-table-forbidden').all()
      expect(cells.length).toBe(2)
      for (const cell of cells) {
        const box = defined(await cell.boundingBox(), '单元格的布局盒')
        expect(Math.abs(box.x + box.width / 2 - table.x - table.width / 2) < 1).toBeTruthy()
      }
    }
    await expectCentered()
    await page.addStyleTag({ content: css('feedback') })
    await expectCentered()
    await page.setViewportSize({ width: 390, height: 844 })
    await expectCentered()
  })
})

for (const dir of ['ltr', 'rtl']) {
  it(`${dir} 末列拖拽区可命中 6px，窄屏隐藏列后只为超宽内容滚动`, async () => {
    const body = `
      <div class="kxed-table-scroll" dir="${dir}" style="max-width:640px">
        <table class="kxed-table" data-density="middle">
          <thead class="kxed-table-head"><tr>
            <th class="kxed-table-header-cell"><span class="kxed-col-resize-handle" data-kxed-col-resize="name"></span>客户</th>
            <th class="kxed-table-header-cell kxed-col-narrow-hidden"><span class="kxed-col-resize-handle" data-kxed-col-resize="tel"></span>电话</th>
          </tr></thead>
        </table>
      </div>`
    await within(body, ['table-view'], async (page) => {
      const scroll = page.locator('.kxed-table-scroll')
      const expectHandle = async (last: string) => {
        expect(await scroll.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0)
        const handle = page.locator(`[data-kxed-col-resize="${last}"]`)
        const box = defined(await handle.boundingBox(), '拖拽区的布局盒')
        expect(box.width).toBe(6)
        for (const x of [box.x + 0.5, box.x + 5.5]) {
          await page.mouse.move(x, box.y + box.height / 2)
          expect(await handle.evaluate((el) => el.matches(':hover'))).toBeTruthy()
        }
        return box
      }
      const handle = await expectHandle('tel')
      const last = page.locator('th').last()
      const before = defined(await last.boundingBox(), '末列的布局盒')
      const x = handle.x + handle.width / 2
      const y = handle.y + handle.height / 2
      await page.mouse.move(x, y)
      await page.mouse.down()
      await page.mouse.move(x + (dir === 'rtl' ? 40 : -40), y)
      await page.mouse.up()
      expect(Math.abs(defined(await last.boundingBox(), '末列的布局盒').width - (before.width - 40)) < 1).toBeTruthy()
      await page.setViewportSize({ width: 390, height: 844 })
      await expectHandle('name')
      await page.locator('table').evaluate((table: HTMLElement) => (table.style.minWidth = '700px'))
      await scroll.hover()
      await page.mouse.wheel(dir === 'rtl' ? -100 : 100, 0)
      await page.waitForFunction(() => Math.abs(window.element('.kxed-table-scroll').scrollLeft) > 0)
      expect(await scroll.evaluate((el) => el.scrollWidth)).toBe(700)
    })
  })
}

const rows = (count: number) => Array.from({ length: count }, (_, i) => `<tr class="kxed-table-row"><td class="kxed-table-cell">行 ${i}</td><td class="kxed-table-cell">数据 ${i}</td></tr>`).join('')
const head = `<thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell">${'很长的表头'.repeat(12)}</th><th class="kxed-table-header-cell" style="min-width:60rem">第二列</th></tr></thead>`

it('表格每一行高度相同，只有整行可点的行悬停有底色', async () => {
  const body = `<div style="width:600px"><div class="kxed-table-scroll"><table class="kxed-table">${head}<tbody class="kxed-table-body">${rows(3)}</tbody></table></div></div>`
  await within(body, [], async (page) => {
    const table = page.locator('table')
    for (let count = 2; count <= 9; count++) {
      const heights = await table.evaluate(
        (table: HTMLTableElement, { html, density }) => {
          table.tBodies[0].innerHTML = html
          table.dataset.density = density
          return Array.from(table.tBodies[0].rows, (row) => row.getBoundingClientRect().height)
        },
        { html: rows(count), density: ['small', 'middle', 'large'][count % 3] },
      )
      expect(heights.length).toBe(count)
      expect(heights[0] > 0 && new Set(heights).size === 1, String(heights)).toBeTruthy()
    }
    const row = page.locator('tbody tr').nth(1)
    const idle = await row.evaluate((tr) => getComputedStyle(tr).backgroundColor)
    await row.hover()
    expect(await row.evaluate((tr) => getComputedStyle(tr).backgroundColor)).toBe(idle)
    await row.evaluate((tr: HTMLTableRowElement) => tr.cells[0].insertAdjacentHTML('beforeend', '<a href="#row" data-kxed-row-link></a>'))
    await page.waitForFunction((idle) => getComputedStyle(document.querySelectorAll('tbody tr')[1]).backgroundColor !== idle, idle)
  })
})

it('宽表格没有记录时空态落在可见区域正中，不出现横向滚动', async () => {
  const empty = '<tr class="kxed-table-row" data-state="empty"><td class="kxed-table-empty" colspan="2"><p>没有记录</p></td></tr>'
  const body = `<div style="width:600px"><div class="kxed-table-scroll"><table class="kxed-table">${head}<tbody class="kxed-table-body">${empty}</tbody></table></div></div>`
  await within(body, ['table-view'], async (page) => {
    const scroll = page.locator('.kxed-table-scroll')
    expect(await scroll.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
    const box = defined(await page.locator('.kxed-table-empty p').boundingBox(), '空态文字的布局盒')
    expect(Math.abs(box.x + box.width / 2 - 300) < 4, `空态偏离中心：${box.x}`).toBeTruthy()
  })
})

it.each(['', 'kxed-fly'])('排序链接与全选框不撑高表头：基础表格表头与数据行等高，后台外壳里按密度取固定行高（%s）', async (shell) => {
  const body = `<div class="${shell}"><table class="kxed-table">
    <thead class="kxed-table-head"><tr class="kxed-table-row"></tr></thead>
    <tbody class="kxed-table-body"><tr class="kxed-table-row"><td class="kxed-table-cell">张三</td></tr></tbody>
  </table></div>`
  const th = (inner: string, attrs = '') => `<th class="kxed-table-header-cell" ${attrs}>${inner}</th>`
  const sort = '<a href="#s" class="kxed-table-sort">客户 Name</a>'
  const heads = {
    plain: th('客户 Name'),
    sort: th(sort),
    sorted: th(sort, 'aria-sort="ascending"'),
    end: th(sort, 'aria-sort="descending" data-align="end"'),
    all: th('<button type="button" role="checkbox" class="kxed-table-select-all"></button>') + th(sort),
  }
  await within(body, ['table-view', 'block', 'table'], async (page) => {
    for (const density of ['middle', 'large', 'small']) {
      const got = await page.locator('table').evaluate(
        (table: HTMLTableElement, [value, cases]) => {
          table.dataset.density = value
          return Object.entries(cases).map(([label, html]) => {
            window.defined(table.tHead).rows[0].innerHTML = html
            return [label, table.rows[0].getBoundingClientRect().height, table.rows[1].getBoundingClientRect().height] as const
          })
        },
        [density, heads] as const,
      )
      // 只看内边距时，表头与数据行等高。
      const equal = [got[0][2], got[0][2]]
      const fixed: Record<string, number[]> = shell ? { middle: [40, 48], large: [48, 56] } : {}
      const expected = fixed[density] ?? equal
      for (const [label, head, row] of got) {
        const dump = `${density} ${label}: ${head} / ${row}`
        expect(Math.abs(head - expected[0]) <= 0.5 && Math.abs(row - expected[1]) <= 0.5, dump).toBeTruthy()
      }
    }
  })
})

it('窄屏副本的菜单触发键宽屏隐藏、卡片里显示，列设置入口只在宽屏出现', async () => {
  const body = `<div class="kxed-table-wrap"><div class="kxed-table-block">
    <div class="kxed-table-toolbar"><div class="kxed-table-toolbar-options"><details class="kxed-table-column-toggle"><summary>列</summary></details></div></div>
    <div class="kxed-table-panel"><div class="kxed-table-scroll"><table class="kxed-table" data-stack="narrow"><tbody><tr class="kxed-table-row"><td class="kxed-table-cell">
      <div class="kxed-menu"><button type="button" class="kxed-menu-trigger kxed-action-icon kxed-row-narrow-only" aria-label="更多">…</button></div>
    </td></tr></tbody></table></div></div></div></div>`
  await within(body, ['table-stack', 'menu'], async (page) => {
    const shown = () => page.locator('.kxed-menu-trigger, details').evaluateAll((nodes) => nodes.map((node) => node.checkVisibility()))
    expect(await shown()).toStrictEqual([true, false])
    await page.setViewportSize({ width: 390, height: 844 })
    expect(await shown()).toStrictEqual([false, true])
  })
})
