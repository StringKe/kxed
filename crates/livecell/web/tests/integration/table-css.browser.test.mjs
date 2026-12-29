import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name) => readFileSync(ASSETS + name + '.css', 'utf8')
const core = ['tokens', 'tokens-components', 'motion', 'livecell', 'input', 'components', 'surface', 'buttons', 'tables', 'table-tools', 'fly-table-ux']
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, extra, run) {
  const head = `<style>${[...core, ...extra].map(css).join('\n')}</style>`
  const opened = await openPage(browser, body, { head })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('基础表格的表头、正文与汇总共用密度，加载 Table 后保留自定义间距', async () => {
  const body = `
    <div class="kxed-table-scroll">
      <table class="kxed-table" data-density="middle">
        <thead><tr><th class="kxed-table-header-cell">客户</th></tr></thead>
        <tbody><tr><td class="kxed-table-cell">张三</td></tr></tbody>
        <tfoot><tr><td class="kxed-table-summary-cell">合计</td></tr></tfoot>
      </table>
    </div>`
  await within(body, [], async (page) => {
    const padding = (density) =>
      page.locator('table').evaluate((table, value) => {
        if (value) table.dataset.density = value
        return [...table.querySelectorAll('th, td')].map((cell) => getComputedStyle(cell).padding)
      }, density)
    assert.deepEqual(await padding(), Array(3).fill('7px 10px'))
    assert.deepEqual(await padding('large'), Array(3).fill('12px 16px'))
    for (const density of ['small', 'compact']) assert.deepEqual(await padding(density), Array(3).fill('4px 8px'))
    await page.addStyleTag({ content: css('table-view') })
    assert.deepEqual(await padding('middle'), Array(3).fill('7px 10px'))
    await page.locator('table').evaluate((table) => {
      table.style.setProperty('--kxed-table-cell-x', '15px')
      table.style.setProperty('--kxed-table-cell-y', '6px')
    })
    assert.deepEqual(await padding(), Array(3).fill('6px 15px'))
  })
})

test('外层容器赋的留白盖过密度档，赋的外框画到表格上', async () => {
  const table = `<div class="kxed-table-wrap"><div class="kxed-table-scroll"><table class="kxed-table" data-density="middle">
      <thead class="kxed-table-head"><tr><th class="kxed-table-header-cell">客户</th></tr></thead>
      <tbody><tr><td class="kxed-table-cell">张三</td></tr></tbody></table></div></div>`
  const body = `
    <div style="--kxed-table-pad-x: 15px; --kxed-table-pad-y: 6px">${table}<ul class="kxed-list kxed-list-bordered" data-density="small"><li class="kxed-list-item">客户</li></ul></div>
    <div style="--kxed-table-border: 2px solid red; --kxed-table-radius: 9px; --kxed-table-inner-radius: 7px; --kxed-table-frame-bg: rgb(1, 2, 3)">${table}</div>`
  await within(body, ['table-view', 'list'], async (page) => {
    const padded = await page.locator('div:nth-of-type(1) > :is(.kxed-table-wrap, ul) :is(th, td, li)').evaluateAll((nodes) => nodes.map((node) => getComputedStyle(node).padding))
    assert.deepEqual(padded, Array(3).fill('6px 15px'))
    const frames = await page.locator('.kxed-table-scroll').evaluateAll((nodes) =>
      nodes.map((node) => {
        const style = getComputedStyle(node)
        return [style.borderTopWidth, style.borderTopLeftRadius, style.backgroundColor, getComputedStyle(node.querySelector('th')).borderTopLeftRadius, getComputedStyle(node.querySelector('td')).borderBottomRightRadius]
      }),
    )
    assert.deepEqual(frames, [
      ['0px', '0px', 'rgba(0, 0, 0, 0)', '0px', '0px'],
      ['2px', '9px', 'rgb(1, 2, 3)', '7px', '7px'],
    ])
  })
})

test('Descriptions 和 List 的显式密度无需加载 Table 就能生效', async () => {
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
      await page.locator('[data-density]').evaluateAll((blocks, values) => blocks.forEach((block, n) => (block.dataset.density = values[n])), selected)
      const padded = await cells.evaluateAll((nodes) => nodes.map((node) => getComputedStyle(node).padding))
      const expected = selected.map((value) => (value === 'large' ? '12px 16px' : value === 'middle' ? '8px 12px' : '4px 8px'))
      assert.deepEqual(padded, [expected[0], expected[1], expected[1], expected[2]], selected.join('/'))
    }
  })
})

test('详情缺省两列，label 在值上方', async () => {
  const entry = '<div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label">姓名</dt><dd class="kxed-infolist-entry-value">张三</dd></div>'
  await within(`<dl class="kxed-infolist" style="width:600px">${entry}${entry}</dl>`, ['infolist'], async (page) => {
    const boxes = await page.locator('dt, dd').evaluateAll((nodes) => nodes.map((node) => [node.getBoundingClientRect().x, node.getBoundingClientRect().y]))
    const [label, value, nextLabel] = boxes
    assert.equal(value[0], label[0])
    assert.ok(value[1] > label[1], '值排在 label 下方')
    assert.equal(nextLabel[1], label[1])
    assert.ok(nextLabel[0] > label[0], '第二条在同一行的第二列')
  })
})

test('横排详情里隐藏 label 的条目，值占满整行', async () => {
  const label = (cls) => `<div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label ${cls}">目标</dt><dd class="kxed-infolist-entry-value">值</dd></div>`
  const body = `<dl class="kxed-infolist kxed-infolist-horizontal" style="width:600px">${label('')}${label('kxed-sr-only')}</dl>`
  await within(body, ['infolist', 'descriptions'], async (page) => {
    const widths = await page.locator('dd').evaluateAll((nodes) => nodes.map((node) => [node.offsetWidth, node.parentElement.offsetWidth]))
    assert.ok(widths[0][0] < widths[0][1], '有 label 时值让出 label 那一列')
    assert.equal(widths[1][0], widths[1][1])
  })
})

test('搜索框、筛选下拉和普通输入框共用边框色，展开筛选时保留焦点环', async () => {
  const body = `<input type="search" class="kxed-table-search"><div class="kxed-input-wrap"><input class="kxed-input"></div>
    <button class="kxed-light-filter-trigger" aria-expanded="false">等级</button>`
  await within(body, ['filter-layout', 'filter-light'], async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    const border = (selector) => page.locator(selector).evaluate((el) => getComputedStyle(el).border)
    const trigger = '.kxed-light-filter-trigger'
    const input = '.kxed-table-search'
    assert.equal(await border(input), await border('.kxed-input-wrap'))
    assert.equal(await border(trigger), await border(input))
    await page.hover(input)
    const hover = await border(input)
    await page.hover(trigger)
    assert.equal(await border(trigger), hover)
    await page.focus(input)
    await page.locator(trigger).evaluate((el) => el.setAttribute('aria-expanded', 'true'))
    assert.equal(await border(trigger), await border(input))
  })
})

test('同一张表的表头全选框与行勾选框在亮暗两套主题的各状态下外观一致', async () => {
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
    const look = (control) =>
      control.evaluate((el) => {
        for (const animation of el.getAnimations({ subtree: true })) animation.finish()
        const box = getComputedStyle(el)
        const mark = getComputedStyle(el, '::before')
        // outline 为 none 时 outlineColor 跟随各自的文字色，不可见，不参与比较。
        return [
          box.outlineStyle === 'none' ? 'none' : `${box.outlineStyle} ${box.outlineColor} ${box.outlineOffset}`,
          ...['width', 'height', 'borderRadius', 'borderWidth', 'borderColor', 'backgroundColor', 'cursor'].map((key) => box[key]),
          ...['width', 'height', 'borderColor', 'borderWidth', 'rotate', 'scale'].map((key) => mark[key]),
        ]
      })
    for (const theme of ['light', 'dark']) {
      await page.evaluate((theme) => document.documentElement.setAttribute('data-kxed-theme', theme), theme)
      for (const state of ['false', 'true', 'mixed']) {
        for (const disabled of [false, true]) {
          await head.evaluate((el, [state, disabled]) => Object.assign(el, { ariaChecked: state, disabled }), [state, disabled])
          await row.evaluate((el, [state, disabled]) => Object.assign(el, { checked: state === 'true', indeterminate: state === 'mixed', disabled }), [state, disabled])
          const label = `${theme} ${state} disabled=${disabled}`
          await page.mouse.move(500, 500)
          assert.deepEqual(await look(head), await look(row), label)
          await head.hover()
          const hovered = await look(head)
          await row.hover()
          assert.deepEqual(hovered, await look(row), `${label} hover`)
        }
      }
      await head.evaluate((el) => (el.disabled = false))
      await row.evaluate((el) => (el.disabled = false))
      await page.mouse.move(500, 500)
      await head.focus()
      await page.keyboard.press('Shift')
      const focused = await look(head)
      await row.focus()
      assert.deepEqual(focused, await look(row), `${theme} focus-visible`)
      assert.match(focused[0], /^solid /)
      await row.blur()
    }
  })
})

test('树表父行在半选时显示表头同款横杠，切换后恢复勾号和空框', async () => {
  const body = '<button class="kxed-table-select-all" aria-checked="mixed"></button><input type="checkbox" class="kxed-checkbox">'
  // 穿梭框的全选也有半选，那种页面不加载 table-view。
  await within(body, [], async (page) => {
    for (const size of ['xs', 'sm', 'md', 'lg']) {
      const states = await page.evaluate((size) => {
        const row = document.querySelector('input')
        const head = document.querySelector('button')
        row.dataset.kxedSize = size
        head.style.setProperty('--kxed-check-size', getComputedStyle(row).getPropertyValue('--kxed-check-size'))
        const mark = (el) => {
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
      assert.deepEqual(mixed, header)
      assert.equal(mixed[4], 'none', '横杠是水平的')
      assert.deepEqual(mixed, again)
      assert.deepEqual(empty, reset)
      assert.notDeepEqual(empty, mixed)
      assert.notDeepEqual(checked, mixed)
    }
  })
})

async function checkIcon(icon, container, width) {
  const box = await icon.boundingBox()
  assert.equal(box.width, width)
  const offset = box.x + box.width / 2 - container.x - container.width / 2
  assert.ok(Math.abs(offset) < 1, `图标水平偏移 ${offset}px`)
}

test('独立 EmptyState 的默认和紧凑图标保持各自尺寸并居中', async () => {
  const icon = '<div class="kxed-empty-icon" aria-hidden="true"><svg viewBox="0 0 64 48"></svg></div>'
  const body = `<div class="kxed-empty">${icon}</div><div class="kxed-empty kxed-empty-simple">${icon}</div>`
  await within(body, ['feedback'], async (page) => {
    const states = page.locator('.kxed-empty')
    await checkIcon(states.first().locator('svg'), await states.first().boundingBox(), 48)
    await checkIcon(states.last().locator('svg'), await states.last().boundingBox(), 40)
  })
})

test('无数据和筛选无结果时，图标均在整行居中，不依赖其他反馈组件', async () => {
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
    const check = async () => {
      const table = await page.locator('table').boundingBox()
      const icons = await page.locator('.kxed-empty-icon').all()
      assert.equal(icons.length, 2)
      for (const icon of icons) await checkIcon(icon, table, 48)
      const cells = await page.locator('.kxed-table-error, .kxed-table-forbidden').all()
      assert.equal(cells.length, 2)
      for (const cell of cells) {
        const box = await cell.boundingBox()
        assert.ok(Math.abs(box.x + box.width / 2 - table.x - table.width / 2) < 1)
      }
    }
    await check()
    await page.addStyleTag({ content: css('feedback') })
    await check()
    await page.setViewportSize({ width: 390, height: 844 })
    await check()
  })
})

for (const dir of ['ltr', 'rtl']) {
  test(`${dir} 末列拖拽区可命中 6px，窄屏隐藏列后只为超宽内容滚动`, async () => {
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
      const check = async (last) => {
        assert.equal(await scroll.evaluate((el) => el.scrollWidth - el.clientWidth), 0)
        const handle = page.locator(`[data-kxed-col-resize="${last}"]`)
        const box = await handle.boundingBox()
        assert.equal(box.width, 6)
        for (const x of [box.x + 0.5, box.x + 5.5]) {
          await page.mouse.move(x, box.y + box.height / 2)
          assert.ok(await handle.evaluate((el) => el.matches(':hover')))
        }
        return box
      }
      const handle = await check('tel')
      const last = page.locator('th').last()
      const before = await last.boundingBox()
      const x = handle.x + handle.width / 2
      const y = handle.y + handle.height / 2
      await page.mouse.move(x, y)
      await page.mouse.down()
      await page.mouse.move(x + (dir === 'rtl' ? 40 : -40), y)
      await page.mouse.up()
      assert.ok(Math.abs((await last.boundingBox()).width - (before.width - 40)) < 1)
      await page.setViewportSize({ width: 390, height: 844 })
      await check('name')
      await page.locator('table').evaluate((table) => (table.style.minWidth = '700px'))
      await scroll.hover()
      await page.mouse.wheel(dir === 'rtl' ? -100 : 100, 0)
      await page.waitForFunction(() => Math.abs(document.querySelector('.kxed-table-scroll').scrollLeft) > 0)
      assert.equal(await scroll.evaluate((el) => el.scrollWidth), 700)
    })
  })
}

const rows = (count) => Array.from({ length: count }, (_, i) => `<tr class="kxed-table-row"><td class="kxed-table-cell">行 ${i}</td><td class="kxed-table-cell">数据 ${i}</td></tr>`).join('')
const head = `<thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell">${'很长的表头'.repeat(12)}</th><th class="kxed-table-header-cell" style="min-width:60rem">第二列</th></tr></thead>`

test('表格每一行高度相同，只有整行可点的行悬停有底色', async () => {
  const body = `<div style="width:600px"><div class="kxed-table-scroll"><table class="kxed-table">${head}<tbody class="kxed-table-body">${rows(3)}</tbody></table></div></div>`
  await within(body, [], async (page) => {
    const table = page.locator('table')
    for (let count = 2; count <= 9; count++) {
      const heights = await table.evaluate(
        (table, { html, density }) => {
          table.tBodies[0].innerHTML = html
          table.dataset.density = density
          return Array.from(table.tBodies[0].rows, (row) => row.getBoundingClientRect().height)
        },
        { html: rows(count), density: ['small', 'middle', 'large'][count % 3] },
      )
      assert.equal(heights.length, count)
      assert.ok(heights[0] > 0 && new Set(heights).size === 1, String(heights))
    }
    const row = page.locator('tbody tr').nth(1)
    const idle = await row.evaluate((tr) => getComputedStyle(tr).backgroundColor)
    await row.hover()
    assert.equal(await row.evaluate((tr) => getComputedStyle(tr).backgroundColor), idle)
    await row.evaluate((tr) => tr.cells[0].insertAdjacentHTML('beforeend', '<a href="#row" data-kxed-row-link></a>'))
    await page.waitForFunction((idle) => getComputedStyle(document.querySelectorAll('tbody tr')[1]).backgroundColor !== idle, idle)
  })
})

test('宽表格没有记录时空态落在可见区域正中，不出现横向滚动', async () => {
  const empty = '<tr class="kxed-table-row" data-state="empty"><td class="kxed-table-empty" colspan="2"><p>没有记录</p></td></tr>'
  const body = `<div style="width:600px"><div class="kxed-table-scroll"><table class="kxed-table">${head}<tbody class="kxed-table-body">${empty}</tbody></table></div></div>`
  await within(body, ['table-view'], async (page) => {
    const scroll = page.locator('.kxed-table-scroll')
    assert.equal(await scroll.evaluate((el) => el.scrollWidth <= el.clientWidth), true)
    const box = await page.locator('.kxed-table-empty p').boundingBox()
    assert.ok(Math.abs(box.x + box.width / 2 - 300) < 4, `空态偏离中心：${box.x}`)
  })
})

test('排序链接与全选框不撑高表头行，和同密度数据行等高', async () => {
  const body = `<div><table class="kxed-table">
    <thead class="kxed-table-head"><tr class="kxed-table-row"></tr></thead>
    <tbody class="kxed-table-body"><tr class="kxed-table-row"><td class="kxed-table-cell">张三</td></tr></tbody>
  </table></div>`
  const th = (inner, attrs = '') => `<th class="kxed-table-header-cell" ${attrs}>${inner}</th>`
  const sort = '<a href="#s" class="kxed-table-sort">客户 Name</a>'
  const heads = {
    plain: th('客户 Name'),
    sort: th(sort),
    sorted: th(sort, 'aria-sort="ascending"'),
    end: th(sort, 'aria-sort="descending" data-align="end"'),
    all: th('<button type="button" role="checkbox" class="kxed-table-select-all"></button>') + th(sort),
  }
  await within(body, ['table-view'], async (page) => {
    for (const density of ['middle', 'large', 'small']) {
      const got = await page.locator('table').evaluate(
        (table, [value, cases]) => {
          table.dataset.density = value
          return Object.entries(cases).map(([label, html]) => {
            table.tHead.rows[0].innerHTML = html
            return [label, table.rows[0].getBoundingClientRect().height, table.rows[1].getBoundingClientRect().height]
          })
        },
        [density, heads],
      )
      for (const [label, head, row] of got) assert.ok(Math.abs(head - row) <= 0.5, `${density} ${label}: ${head} / ${row}`)
    }
  })
})

test('窄屏副本的菜单触发键宽屏隐藏、卡片里显示，列设置入口只在宽屏出现', async () => {
  const body = `<div class="kxed-table-wrap">
    <div class="kxed-table-toolbar"><div class="kxed-table-toolbar-options"><details class="kxed-table-column-toggle"><summary>列</summary></details></div></div>
    <div class="kxed-table-scroll"><table class="kxed-table" data-stack="narrow"><tbody><tr class="kxed-table-row"><td class="kxed-table-cell">
      <div class="kxed-menu"><button type="button" class="kxed-menu-trigger kxed-action-icon kxed-row-narrow-only" aria-label="更多">…</button></div>
    </td></tr></tbody></table></div></div>`
  await within(body, ['table-stack', 'menu'], async (page) => {
    const shown = () => page.locator('.kxed-menu-trigger, details').evaluateAll((nodes) => nodes.map((node) => node.checkVisibility()))
    assert.deepEqual(await shown(), [true, false])
    await page.setViewportSize({ width: 390, height: 844 })
    assert.deepEqual(await shown(), [false, true])
  })
})
