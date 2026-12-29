import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { launchBrowser, nextFrame, openPage, type OpenPageOptions } from '#tests/real-browser'

type ProbeWindow = typeof window & { __copied: string[] }

const STYLE = ['tokens.css', 'tokens-components.css', 'motion.css', 'surface.css', 'tables.css', 'table-view.css', 'table-column.css', 'fly-table-ux.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>, options: OpenPageOptions = {}) {
  const head = `<style>${STYLE}</style>${options.head ?? ''}`
  const opened = await openPage(browser, body, { ...options, head })
  try {
    await run(opened.page)
    return await opened.failures()
  } finally {
    await opened.close()
  }
}

it('宽表格横向滚动，单元格默认不换行、[data-wrap="true"] 换行，网格样式取自 token', async () => {
  const body = `
    <div style="width: 480px;">
      <div class="kxed-table-wrap">
        <div id="scroll" class="kxed-table-scroll" data-overflow="auto">
          <table class="kxed-table">
            <thead class="kxed-table-head">
              <tr>
                <th class="kxed-table-header-cell">设备号 <span id="sort-idx" class="kxed-sort-index">1</span><span id="handle" class="kxed-col-resize-handle" data-kxed-col-resize="sn"></span></th>
                <th class="kxed-table-header-cell">备注</th>
              </tr>
            </thead>
            <tbody class="kxed-table-body">
              <tr class="kxed-table-row">
                <td id="nowrap-cell" class="kxed-table-cell">SN-2026-0001-ABCD</td>
                <td id="wrap-cell" class="kxed-table-cell" data-wrap="true">这是一段很长的备注文本用于测试自动折行与最小最大宽度限制</td>
              </tr>
            </tbody>
          </table>
        </div>
        <div id="stats" class="kxed-selection-stats" data-kxed-selection-stats></div>
      </div>
    </div>`
  const failures = await within(body, async (page) => {
    const metrics = await page.evaluate(() => {
      const scroll = getComputedStyle(window.element('#scroll'))
      const nowrap = getComputedStyle(window.element('#nowrap-cell'))
      const wrap = getComputedStyle(window.element('#wrap-cell'))
      const handle = getComputedStyle(window.element('#handle'))
      const sortIdx = getComputedStyle(window.element('#sort-idx'))
      const stats = getComputedStyle(window.element('#stats'))
      return {
        overflowX: scroll.overflowX,
        maxWidth: scroll.maxWidth,
        nowrapWs: nowrap.whiteSpace,
        wrapWs: wrap.whiteSpace,
        wrapMinW: Number.parseFloat(wrap.minWidth),
        wrapMaxW: Number.parseFloat(wrap.maxWidth),
        handleCursor: handle.cursor,
        handleWidth: handle.width,
        sortIdxDisplay: sortIdx.display,
        statsEmptyDisplay: stats.display,
      }
    })
    expect(metrics.overflowX).toBe('auto')
    expect(metrics.maxWidth).toBe('100%')
    expect(metrics.nowrapWs).toBe('nowrap')
    expect(metrics.wrapWs).toBe('normal')
    expect(metrics.wrapMinW).toBe(192)
    expect(metrics.wrapMaxW).toBe(384)
    expect(metrics.handleCursor).toBe('col-resize')
    expect(metrics.handleWidth).toBe('6px')
    expect(metrics.sortIdxDisplay).toBe('inline-flex')
    expect(metrics.statsEmptyDisplay).toBe('none')
  })
  expect(failures).toStrictEqual([])
})

it('多列固定在挂载与 morph 后都算出累加的 --kxed-pin-offset，data-pin-edge 标在最内侧的固定列上', async () => {
  const body = `
    <div id="host" style="width: 420px;">
      <div class="kxed-table-scroll">
        <table id="pin-table" class="kxed-table">
          <thead class="kxed-table-head">
            <tr>
              <th id="h-s1" class="kxed-table-header-cell" data-pin="start" style="width: 60px; min-width: 60px;">选择</th>
              <th id="h-s2" class="kxed-table-header-cell" data-pin="start" style="width: 110px; min-width: 110px;">单号</th>
              <th class="kxed-table-header-cell" style="min-width: 240px;">客户名称</th>
              <th id="h-e1" class="kxed-table-header-cell" data-pin="end" style="width: 90px; min-width: 90px;">状态</th>
              <th id="h-e2" class="kxed-table-header-cell" data-pin="end" style="width: 80px; min-width: 80px;">操作</th>
            </tr>
          </thead>
          <tbody class="kxed-table-body">
            <tr class="kxed-table-row">
              <td id="c-s1" class="kxed-table-cell" data-pin="start">1</td>
              <td id="c-s2" class="kxed-table-cell" data-pin="start">ORD-01</td>
              <td class="kxed-table-cell">Acme Corp</td>
              <td id="c-e1" class="kxed-table-cell" data-pin="end">正常</td>
              <td id="c-e2" class="kxed-table-cell" data-pin="end">编辑</td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>`
  const failures = await within(body, async (page) => {
    const read = () =>
      page.evaluate(() => {
        const inspect = (id: string) => {
          const el = window.element(`#${id}`)
          return {
            width: Math.round(el.getBoundingClientRect().width),
            offset: el.style.getPropertyValue('--kxed-pin-offset').trim(),
            edge: el.getAttribute('data-pin-edge'),
          }
        }
        return { hs1: inspect('h-s1'), hs2: inspect('h-s2'), he1: inspect('h-e1'), he2: inspect('h-e2'), cs1: inspect('c-s1'), cs2: inspect('c-s2'), ce1: inspect('c-e1'), ce2: inspect('c-e2') }
      })
    const initial = await read()
    expect(initial.hs1.offset).toBe('')
    expect(initial.hs1.edge).toBe(null)
    expect(initial.hs2.offset).toBe(`${initial.hs1.width}px`)
    expect(initial.hs2.edge).toBe('start')
    expect(initial.cs2.offset).toBe(`${initial.cs1.width}px`)
    expect(initial.cs2.edge).toBe('start')
    expect(initial.he2.offset).toBe('')
    expect(initial.he2.edge).toBe(null)
    expect(initial.he1.offset).toBe(`${initial.he2.width}px`)
    expect(initial.he1.edge).toBe('end')
    expect(initial.ce1.offset).toBe(`${initial.ce2.width}px`)
    expect(initial.ce1.edge).toBe('end')

    // 取消第二列固定并触发 morph.updated，第一列在下一帧 rAF 接替成为 start 边界（不于同帧同步强排）。
    const syncEdgeBeforeRaf = await page.evaluate(() => {
      window.element('#h-s2').removeAttribute('data-pin')
      window.element('#c-s2').removeAttribute('data-pin')
      window.kxedHooks.emit('morph.updated', { element: window.element('#host') })
      return window.element('#h-s1').getAttribute('data-pin-edge')
    })
    expect(syncEdgeBeforeRaf).toBe(null)
    await nextFrame(page)
    const afterMorph = await read()
    expect(afterMorph.hs1.edge).toBe('start')
    expect(afterMorph.hs2.edge).toBe(null)
    expect(afterMorph.hs2.offset).toBe('')
    expect(afterMorph.cs1.edge).toBe('start')
    expect(afterMorph.cs2.edge).toBe(null)
  })
  expect(failures).toStrictEqual([])
})

it('拖动改列宽最窄停在 72px，双击按内容自适应，列宽存进 localStorage 并在 morph 后恢复', async () => {
  const body = `
    <div id="host" style="width: 600px;">
      <div class="kxed-table-scroll">
        <table id="resize-table" class="kxed-table" data-livecell-key="orders-grid">
          <thead class="kxed-table-head">
            <tr>
              <th id="th-code" class="kxed-table-header-cell" style="width: 120px; min-width: 120px;">
                编码
                <span id="resize-code" class="kxed-col-resize-handle" data-kxed-col-resize="code"></span>
              </th>
              <th class="kxed-table-header-cell">名称</th>
            </tr>
          </thead>
          <tbody class="kxed-table-body">
            <tr class="kxed-table-row">
              <td class="kxed-table-cell">LIC-2026-ABCDEF-9999-LONG-TOKEN</td>
              <td class="kxed-table-cell">Alpha</td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>`
  const failures = await within(body, async (page) => {
    const handle = page.locator('#resize-code')
    const expectWidth = async (width: number) => expect(await handle.getAttribute('aria-valuenow')).toBe(String(width))
    const handleBox = defined(await handle.boundingBox(), '拖动手柄的边界框')
    await expectWidth(Math.round(defined(await page.locator('#th-code').boundingBox(), '编码表头的边界框').width))
    expect(handleBox).toBeTruthy()
    const startX = handleBox.x + handleBox.width / 2
    const startY = handleBox.y + handleBox.height / 2

    // 向右拖动 60px 增加列宽
    await page.mouse.move(startX, startY)
    await page.mouse.down()
    await page.mouse.move(startX + 60, startY)
    await page.mouse.up()
    const widened = await page.evaluate(() => Number.parseInt(window.element('#th-code').style.width, 10))
    await expectWidth(widened)
    expect(widened >= 170, `加宽后应 >= 170，实际 ${widened}`).toBeTruthy()

    // 向左大幅拖动应钳制在最小宽度 72px
    const box2 = defined(await page.locator('#resize-code').boundingBox(), '拖动手柄的边界框')
    await page.mouse.move(box2.x + box2.width / 2, box2.y + box2.height / 2)
    await page.mouse.down()
    await page.mouse.move(0, box2.y + box2.height / 2)
    await page.mouse.up()
    const clamped = await page.evaluate(() => Number.parseInt(window.element('#th-code').style.width, 10))
    await expectWidth(clamped)
    expect(clamped).toBe(72)

    // 双击自适应列宽，应展开容纳长编码文本并持久化到 localStorage
    await page.locator('#resize-code').dblclick()
    const fitted = await page.evaluate(() => ({
      width: Number.parseInt(window.element('#th-code').style.width, 10),
      stored: JSON.parse(localStorage.getItem('kxed:table-col-widths:orders-grid') ?? '{}') as Record<string, number>,
    }))
    expect(fitted.width > 160, `自适应列宽应 > 160，实际 ${fitted.width}`).toBeTruthy()
    await expectWidth(fitted.width)
    expect(fitted.stored.code).toBe(fitted.width)

    // 模拟 morph 重建表格后自动恢复已持久化列宽
    await page.evaluate(() => {
      window.element('#th-code').style.width = ''
      window.element('#th-code').style.minWidth = ''
      window.kxedHooks.emit('morph.updated', { element: window.element('#host') })
    })
    const restored = await page.evaluate(() => Number.parseInt(window.element('#th-code').style.width, 10))
    await expectWidth(restored)
    expect(restored).toBe(fitted.width)
  })
  expect(failures).toStrictEqual([])
})

it('单元格焦点支持方向键移动与 Ctrl+C 复制，有文本选区时不劫持原生复制', async () => {
  const body = `
    <table class="kxed-table">
      <tbody class="kxed-table-body">
        <tr class="kxed-table-row">
          <td id="c00" class="kxed-table-cell">A1-CODE</td>
          <td id="c01" class="kxed-table-cell">B1-NAME</td>
        </tr>
        <tr class="kxed-table-row">
          <td id="c10" class="kxed-table-cell">A2-CODE</td>
          <td id="c11" class="kxed-table-cell">B2-NAME</td>
        </tr>
      </tbody>
    </table>`
  const init = () => {
    ;(window as ProbeWindow).__copied = []
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        writeText: (text: string) => {
          ;(window as ProbeWindow).__copied.push(text)
          return Promise.resolve()
        },
      },
    })
  }
  const failures = await within(
    body,
    async (page) => {
      const focusedId = () => page.evaluate(() => document.querySelector('td[data-kxed-cell-focused="true"]')?.id ?? null)
      await page.click('#c00')
      expect(await focusedId()).toBe('c00')

      await page.keyboard.press('ArrowRight')
      expect(await focusedId()).toBe('c01')

      await page.keyboard.press('ArrowDown')
      expect(await focusedId()).toBe('c11')

      await page.keyboard.press('ArrowLeft')
      expect(await focusedId()).toBe('c10')

      await page.keyboard.press('ArrowUp')
      expect(await focusedId()).toBe('c00')

      await page.keyboard.press('Control+c')
      await page.waitForFunction(() => (window as ProbeWindow).__copied.length === 1)
      expect(await page.evaluate(() => (window as ProbeWindow).__copied)).toStrictEqual(['A1-CODE'])
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="success"]'))
      const feedback = await page.evaluate(() => ({
        copiedAttr: document.getElementById('c00')?.getAttribute('data-kxed-copied'),
        toast: document.querySelector('.kxed-notification[data-level="success"]')?.textContent?.trim() ?? '',
        live: document.querySelector('[data-kxed-copy-live][role="status"][aria-live="polite"]')?.textContent ?? '',
      }))
      expect(feedback.copiedAttr).toBe('true')
      expect(feedback.toast).toMatch(/Copied/)
      expect(feedback.live).toMatch(/Copied/)

      // 有文本选区时不劫持原生复制
      await page.evaluate(() => {
        const range = document.createRange()
        range.selectNodeContents(window.element('#c01'))
        const sel = window.defined(window.getSelection())
        sel.removeAllRanges()
        sel.addRange(range)
      })
      await page.keyboard.press('Control+c')
      expect(await page.evaluate(() => (window as ProbeWindow).__copied)).toStrictEqual(['A1-CODE'])
    },
    { init },
  )
  expect(failures).toStrictEqual([])
})

const RING_STYLE = ['livecell.css', 'api-tokens.css', 'infolist.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

it.each([
  ['表格', '<div id="scroll" class="kxed-table-scroll" role="region" tabindex="0" style="width: 300px"><table class="kxed-table"><tbody class="kxed-table-body"><tr class="kxed-table-row"><td id="cell" class="kxed-table-cell">ORDER-0001</td></tr></tbody></table></div>'],
  ['API token 列表', '<div id="scroll" class="kxed-fly-pat-table-wrap" tabindex="0" style="width: 300px"><table class="kxed-fly-pat-table"><tbody><tr><td id="cell">ORDER-0001</td></tr></tbody></table></div>'],
  ['代码条目', '<pre id="scroll" class="kxed-infolist-code" tabindex="0" style="width: 300px"><code id="cell">ORDER-0001</code></pre>'],
])('从%s里拖选文字到外面后按键不画焦点环，用 Tab 聚焦时仍画', async (_name, region) => {
  const body = `
    <button id="before" type="button">before</button>
    ${region}
    <p id="outside" style="margin-top: 80px">outside</p>`
  const run = async (page: Page) => {
    const ring = () => page.evaluate(() => ({ focused: window.defined(document.activeElement).id, visible: window.defined(document.activeElement).matches(':focus-visible'), outline: getComputedStyle(window.element('#scroll')).outlineStyle }))
    const cell = defined(await page.locator('#cell').boundingBox(), '单元格的边界框')
    const outside = defined(await page.locator('#outside').boundingBox(), '外部段落的边界框')
    await page.mouse.move(cell.x + 20, cell.y + cell.height / 2)
    await page.mouse.down()
    await page.mouse.move(outside.x + 40, outside.y + 5, { steps: 4 })
    await page.mouse.up()
    expect(await page.evaluate(() => String(window.getSelection())), '拖动仍能选中文字').not.toBe('')
    await page.keyboard.press('Shift')
    expect(await ring()).toStrictEqual({ focused: 'scroll', visible: true, outline: 'none' })

    await page.focus('#before')
    await page.keyboard.press('Tab')
    expect(await ring()).toStrictEqual({ focused: 'scroll', visible: true, outline: 'solid' })
  }
  expect(await within(body, run, { head: `<style>${RING_STYLE}</style>` })).toStrictEqual([])
})

it('勾选行时统计条更新选中行数，并实时汇总 .kxed-table-number 列', async () => {
  const body = `
    <div class="kxed-table-wrap">
      <div class="kxed-table-scroll">
        <table class="kxed-table">
          <thead class="kxed-table-head">
            <tr>
              <th class="kxed-table-header-cell">选择</th>
              <th class="kxed-table-header-cell">订单</th>
              <th class="kxed-table-header-cell">金额</th>
              <th class="kxed-table-header-cell">数量</th>
              <th class="kxed-table-header-cell">排序</th>
            </tr>
          </thead>
          <tbody class="kxed-table-body">
            <tr class="kxed-table-row">
              <td class="kxed-table-cell"><input id="chk-1" type="checkbox" data-kxed-row-select /></td>
              <td class="kxed-table-cell">ORD-1<input type="checkbox" role="switch" checked /></td>
              <td class="kxed-table-cell kxed-table-number">¥1,200.50</td>
              <td class="kxed-table-cell kxed-table-number">3</td>
              <td class="kxed-table-cell kxed-table-number" data-numeric="false">10</td>
            </tr>
            <tr class="kxed-table-row">
              <td class="kxed-table-cell"><input id="chk-2" type="checkbox" data-kxed-row-select /></td>
              <td class="kxed-table-cell">ORD-2<input type="checkbox" role="switch" checked /></td>
              <td class="kxed-table-cell kxed-table-number">¥300.25</td>
              <td class="kxed-table-cell kxed-table-number">2</td>
              <td class="kxed-table-cell kxed-table-number" data-numeric="false">20</td>
            </tr>
          </tbody>
        </table>
      </div>
      <div id="stats" class="kxed-selection-stats" data-kxed-selection-stats aria-live="polite"></div>
    </div>`
  const failures = await within(body, async (page) => {
    await page.evaluate(() => {
      document.documentElement.lang = 'zh-CN'
    })
    expect(await page.textContent('#stats')).toBe('')

    await page.check('#chk-1')
    await page.check('#chk-2')
    const state = await page.evaluate(() => {
      const el = window.element('#stats')
      return { count: el.getAttribute('data-selected-count'), text: el.textContent }
    })
    expect(state.count).toBe('2')
    expect(state.text).not.toMatch(/已选/)
    expect(state.text).toMatch(/1,500\.75/)
    expect(state.text).toMatch(/5/)
    expect(state.text).not.toMatch(/排序/)

    await page.uncheck('#chk-1')
    await page.uncheck('#chk-2')
    // 开关列仍是打开的，不算选中。
    expect(await page.textContent('#stats')).toBe('')
    expect(await page.getAttribute('#stats', 'data-selected-count')).toBe(null)
  })
  expect(failures).toStrictEqual([])
})

it('morph.updated 复用缓存的列宽、不写未变化的 DOM，没有选中行时也不逐行扫描', async () => {
  const body = `
    <div id="host" class="kxed-table-wrap" style="width: 560px;">
      <div class="kxed-table-scroll">
        <table id="cache-table" class="kxed-table" data-livecell-key="cache-grid">
          <thead class="kxed-table-head">
            <tr>
              <th id="th-code" class="kxed-table-header-cell" data-pin="start" style="width: 140px; min-width: 140px;">
                编码
                <span id="resize-code" class="kxed-col-resize-handle" data-kxed-col-resize="code"></span>
              </th>
              <th class="kxed-table-header-cell">金额</th>
            </tr>
          </thead>
          <tbody class="kxed-table-body">
            <tr id="row-1" class="kxed-table-row">
              <td class="kxed-table-cell" data-pin="start">ORD-1</td>
              <td class="kxed-table-cell kxed-table-number">100</td>
            </tr>
            <tr id="row-2" class="kxed-table-row">
              <td class="kxed-table-cell" data-pin="start">ORD-2</td>
              <td class="kxed-table-cell kxed-table-number">200</td>
            </tr>
          </tbody>
        </table>
      </div>
      <div id="stats" class="kxed-selection-stats" data-kxed-selection-stats></div>
    </div>`
  const init = () => {
    localStorage.setItem('kxed:table-col-widths:cache-grid', JSON.stringify({ code: 188 }))
  }
  const failures = await within(
    body,
    async (page) => {
      const metrics = await page.evaluate(async () => {
        const th = window.element('#th-code')
        const host = window.element('#host')
        const row1 = window.element('#row-1')
        const row2 = window.element('#row-2')
        let storageReads = 0
        let rowQueries = 0
        let syncGcrDuringMorph = 0
        let inMorph = false
        const origGetItem = Reflect.get(Storage.prototype, 'getItem')
        Storage.prototype.getItem = function (k) {
          if (k === 'kxed:table-col-widths:cache-grid') storageReads += 1
          return origGetItem.call(this, k)
        }
        for (const row of [row1, row2]) {
          const origQs = row.querySelector.bind(row)
          row.querySelector = (sel: string) => {
            rowQueries += 1
            return origQs(sel)
          }
        }
        const origGcr = Reflect.get(Element.prototype, 'getBoundingClientRect')
        Element.prototype.getBoundingClientRect = function () {
          if (inMorph) syncGcrDuringMorph += 1
          return origGcr.call(this)
        }
        let styleMutations = 0
        const observer = new MutationObserver((records) => {
          for (const rec of records) if (rec.attributeName === 'style') styleMutations += 1
        })
        observer.observe(th, { attributes: true, attributeFilter: ['style'] })

        const initialWidth = th.style.width
        inMorph = true
        window.kxedHooks.emit('morph.updated', { element: host })
        window.kxedHooks.emit('morph.updated', { element: host })
        inMorph = false
        await Promise.resolve()
        observer.disconnect()
        return { initialWidth, storageReads, rowQueries, syncGcrDuringMorph, styleMutations }
      })
      expect(metrics.initialWidth).toBe('188px')
      expect(metrics.storageReads, '重复的 morph.updated 应复用缓存的列宽，不读 localStorage').toBe(0)
      expect(metrics.styleMutations, 'th.style.width 没变时不应重复写 DOM 样式').toBe(0)
      expect(metrics.syncGcrDuringMorph, 'morph.updated 应把固定列测量推迟到 rAF').toBe(0)
      expect(metrics.rowQueries, '没有选中行时 updateSelectionStats 不应逐行查询').toBe(0)
    },
    { init },
  )
  expect(failures).toStrictEqual([])
})
