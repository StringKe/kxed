import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

const ASSETS = resolve(import.meta.dirname, '../../../assets')
const STYLE = ['tokens.css', 'tokens-components.css', 'motion.css', 'surface.css', 'tables.css', 'table-view.css', 'table-column.css', 'fly-table-ux.css'].map((name) => readFileSync(resolve(ASSETS, name), 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run, options = {}) {
  const head = `<style>${STYLE}</style>${options.head || ''}`
  const opened = await openPage(browser, body, { ...options, head })
  try {
    await run(opened.page)
    return await opened.failures()
  } finally {
    await opened.close()
  }
}

test('wide table enables horizontal scroll, default nowrap cells, [data-wrap="true"] wrapping, and token-based grid styles', async () => {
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
      const scroll = getComputedStyle(document.getElementById('scroll'))
      const nowrap = getComputedStyle(document.getElementById('nowrap-cell'))
      const wrap = getComputedStyle(document.getElementById('wrap-cell'))
      const handle = getComputedStyle(document.getElementById('handle'))
      const sortIdx = getComputedStyle(document.getElementById('sort-idx'))
      const stats = getComputedStyle(document.getElementById('stats'))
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
    assert.equal(metrics.overflowX, 'auto')
    assert.equal(metrics.maxWidth, '100%')
    assert.equal(metrics.nowrapWs, 'nowrap')
    assert.equal(metrics.wrapWs, 'normal')
    assert.equal(metrics.wrapMinW, 192)
    assert.equal(metrics.wrapMaxW, 384)
    assert.equal(metrics.handleCursor, 'col-resize')
    assert.equal(metrics.handleWidth, '6px')
    assert.equal(metrics.sortIdxDisplay, 'inline-flex')
    assert.equal(metrics.statsEmptyDisplay, 'none')
  })
  assert.deepEqual(failures, [])
})

test('multi-column pinning engine computes cumulative --kxed-pin-offset and innermost data-pin-edge across mount and morph', async () => {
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
        const inspect = (id) => {
          const el = document.getElementById(id)
          return {
            width: Math.round(el.getBoundingClientRect().width),
            offset: el.style.getPropertyValue('--kxed-pin-offset').trim(),
            edge: el.getAttribute('data-pin-edge'),
          }
        }
        return { hs1: inspect('h-s1'), hs2: inspect('h-s2'), he1: inspect('h-e1'), he2: inspect('h-e2'), cs1: inspect('c-s1'), cs2: inspect('c-s2'), ce1: inspect('c-e1'), ce2: inspect('c-e2') }
      })
    const initial = await read()
    assert.equal(initial.hs1.offset, '')
    assert.equal(initial.hs1.edge, null)
    assert.equal(initial.hs2.offset, `${initial.hs1.width}px`)
    assert.equal(initial.hs2.edge, 'start')
    assert.equal(initial.cs2.offset, `${initial.cs1.width}px`)
    assert.equal(initial.cs2.edge, 'start')
    assert.equal(initial.he2.offset, '')
    assert.equal(initial.he2.edge, null)
    assert.equal(initial.he1.offset, `${initial.he2.width}px`)
    assert.equal(initial.he1.edge, 'end')
    assert.equal(initial.ce1.offset, `${initial.ce2.width}px`)
    assert.equal(initial.ce1.edge, 'end')

    // 取消第二列固定并触发 morph.updated，第一列在下一帧 rAF 接替成为 start 边界（不于同帧同步强排）。
    const syncEdgeBeforeRaf = await page.evaluate(() => {
      document.getElementById('h-s2').removeAttribute('data-pin')
      document.getElementById('c-s2').removeAttribute('data-pin')
      window.$kxed.hooks.emit('morph.updated', { element: document.getElementById('host') })
      return document.getElementById('h-s1').getAttribute('data-pin-edge')
    })
    assert.equal(syncEdgeBeforeRaf, null)
    await nextFrame(page)
    const afterMorph = await read()
    assert.equal(afterMorph.hs1.edge, 'start')
    assert.equal(afterMorph.hs2.edge, null)
    assert.equal(afterMorph.hs2.offset, '')
    assert.equal(afterMorph.cs1.edge, 'start')
    assert.equal(afterMorph.cs2.edge, null)
  })
  assert.deepEqual(failures, [])
})

test('column resize drag clamps to 72px, double-click auto-fits content, and widths persist in localStorage across morph', async () => {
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
    const checkWidth = async (width) => assert.equal(await handle.getAttribute('aria-valuenow'), String(width))
    const handleBox = await handle.boundingBox()
    await checkWidth(Math.round((await page.locator('#th-code').boundingBox()).width))
    assert.ok(handleBox)
    const startX = handleBox.x + handleBox.width / 2
    const startY = handleBox.y + handleBox.height / 2

    // 向右拖动 60px 增加列宽
    await page.mouse.move(startX, startY)
    await page.mouse.down()
    await page.mouse.move(startX + 60, startY)
    await page.mouse.up()
    const widened = await page.evaluate(() => Number.parseInt(document.getElementById('th-code').style.width, 10))
    await checkWidth(widened)
    assert.ok(widened >= 170, `expected widened >= 170, got ${widened}`)

    // 向左大幅拖动应钳制在最小宽度 72px
    const box2 = await page.locator('#resize-code').boundingBox()
    await page.mouse.move(box2.x + box2.width / 2, box2.y + box2.height / 2)
    await page.mouse.down()
    await page.mouse.move(0, box2.y + box2.height / 2)
    await page.mouse.up()
    const clamped = await page.evaluate(() => Number.parseInt(document.getElementById('th-code').style.width, 10))
    await checkWidth(clamped)
    assert.equal(clamped, 72)

    // 双击自适应列宽，应展开容纳长编码文本并持久化到 localStorage
    await page.locator('#resize-code').dblclick()
    const fitted = await page.evaluate(() => ({
      width: Number.parseInt(document.getElementById('th-code').style.width, 10),
      stored: JSON.parse(localStorage.getItem('kxed:table-col-widths:orders-grid') || '{}'),
    }))
    assert.ok(fitted.width > 160, `expected auto-fit width > 160, got ${fitted.width}`)
    await checkWidth(fitted.width)
    assert.equal(fitted.stored.code, fitted.width)

    // 模拟 morph 重建表格后自动恢复已持久化列宽
    await page.evaluate(() => {
      document.getElementById('th-code').style.width = ''
      document.getElementById('th-code').style.minWidth = ''
      window.$kxed.hooks.emit('morph.updated', { element: document.getElementById('host') })
    })
    const restored = await page.evaluate(() => Number.parseInt(document.getElementById('th-code').style.width, 10))
    await checkWidth(restored)
    assert.equal(restored, fitted.width)
  })
  assert.deepEqual(failures, [])
})

test('cell focus supports Arrow key navigation and Ctrl+C copy without overriding native text selection', async () => {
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
    window.__copied = []
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        writeText: (text) => {
          window.__copied.push(text)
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
      assert.equal(await focusedId(), 'c00')

      await page.keyboard.press('ArrowRight')
      assert.equal(await focusedId(), 'c01')

      await page.keyboard.press('ArrowDown')
      assert.equal(await focusedId(), 'c11')

      await page.keyboard.press('ArrowLeft')
      assert.equal(await focusedId(), 'c10')

      await page.keyboard.press('ArrowUp')
      assert.equal(await focusedId(), 'c00')

      await page.keyboard.press('Control+c')
      await page.waitForFunction(() => window.__copied.length === 1)
      assert.deepEqual(await page.evaluate(() => window.__copied), ['A1-CODE'])
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="success"]'))
      const feedback = await page.evaluate(() => ({
        copiedAttr: document.getElementById('c00')?.getAttribute('data-kxed-copied'),
        toast: document.querySelector('.kxed-notification[data-level="success"]')?.textContent?.trim() || '',
        live: document.querySelector('[data-kxed-copy-live][role="status"][aria-live="polite"]')?.textContent || '',
      }))
      assert.equal(feedback.copiedAttr, 'true')
      assert.match(feedback.toast, /Copied/)
      assert.match(feedback.live, /Copied/)

      // 有文本选区时不劫持原生复制
      await page.evaluate(() => {
        const range = document.createRange()
        range.selectNodeContents(document.getElementById('c01'))
        const sel = window.getSelection()
        sel.removeAllRanges()
        sel.addRange(range)
      })
      await page.keyboard.press('Control+c')
      assert.deepEqual(await page.evaluate(() => window.__copied), ['A1-CODE'])
    },
    { init },
  )
  assert.deepEqual(failures, [])
})

const RING_STYLE = ['livecell.css', 'api-tokens.css', 'infolist.css'].map((name) => readFileSync(resolve(ASSETS, name), 'utf8')).join('\n')

test.each([
  ['the table', '<div id="scroll" class="kxed-table-scroll" role="region" tabindex="0" style="width: 300px"><table class="kxed-table"><tbody class="kxed-table-body"><tr class="kxed-table-row"><td id="cell" class="kxed-table-cell">ORDER-0001</td></tr></tbody></table></div>'],
  ['the API token list', '<div id="scroll" class="kxed-fly-pat-table-wrap" tabindex="0" style="width: 300px"><table class="kxed-fly-pat-table"><tbody><tr><td id="cell">ORDER-0001</td></tr></tbody></table></div>'],
  ['a code entry', '<pre id="scroll" class="kxed-infolist-code" tabindex="0" style="width: 300px"><code id="cell">ORDER-0001</code></pre>'],
])('dragging text out of %s then pressing a key draws no ring around it, while Tab still does', async (_name, region) => {
  const body = `
    <button id="before" type="button">before</button>
    ${region}
    <p id="outside" style="margin-top: 80px">outside</p>`
  const run = async (page) => {
    const ring = () => page.evaluate(() => ({ focused: document.activeElement.id, visible: document.activeElement.matches(':focus-visible'), outline: getComputedStyle(document.getElementById('scroll')).outlineStyle }))
    const cell = await page.locator('#cell').boundingBox()
    const outside = await page.locator('#outside').boundingBox()
    await page.mouse.move(cell.x + 20, cell.y + cell.height / 2)
    await page.mouse.down()
    await page.mouse.move(outside.x + 40, outside.y + 5, { steps: 4 })
    await page.mouse.up()
    assert.notEqual(await page.evaluate(() => String(window.getSelection())), '', 'dragging still selects text')
    await page.keyboard.press('Shift')
    assert.deepEqual(await ring(), { focused: 'scroll', visible: true, outline: 'none' })

    await page.focus('#before')
    await page.keyboard.press('Tab')
    assert.deepEqual(await ring(), { focused: 'scroll', visible: true, outline: 'solid' })
  }
  assert.deepEqual(await within(body, run, { head: `<style>${RING_STYLE}</style>` }), [])
})

test('selection stats bar updates selected row count and live sums of .kxed-table-number columns', async () => {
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
    assert.equal(await page.textContent('#stats'), '')

    await page.check('#chk-1')
    await page.check('#chk-2')
    const state = await page.evaluate(() => {
      const el = document.getElementById('stats')
      return { count: el.getAttribute('data-selected-count'), text: el.textContent }
    })
    assert.equal(state.count, '2')
    assert.doesNotMatch(state.text, /已选/)
    assert.match(state.text, /1,500\.75/)
    assert.match(state.text, /5/)
    assert.doesNotMatch(state.text, /排序/)

    await page.uncheck('#chk-1')
    await page.uncheck('#chk-2')
    // 开关列仍是打开的，不算选中。
    assert.equal(await page.textContent('#stats'), '')
    assert.equal(await page.getAttribute('#stats', 'data-selected-count'), null)
  })
  assert.deepEqual(failures, [])
})

test('morph.updated caches table column widths, skips unchanged DOM writes, and avoids row scans when nothing is selected', async () => {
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
        const th = document.getElementById('th-code')
        const host = document.getElementById('host')
        const row1 = document.getElementById('row-1')
        const row2 = document.getElementById('row-2')
        let storageReads = 0
        let rowQueries = 0
        let syncGcrDuringMorph = 0
        let inMorph = false
        const origGetItem = Storage.prototype.getItem
        Storage.prototype.getItem = function (k) {
          if (k === 'kxed:table-col-widths:cache-grid') storageReads += 1
          return origGetItem.call(this, k)
        }
        for (const row of [row1, row2]) {
          const origQs = row.querySelector.bind(row)
          row.querySelector = (sel) => {
            rowQueries += 1
            return origQs(sel)
          }
        }
        const origGcr = Element.prototype.getBoundingClientRect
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
        window.$kxed.hooks.emit('morph.updated', { element: host })
        window.$kxed.hooks.emit('morph.updated', { element: host })
        inMorph = false
        await Promise.resolve()
        observer.disconnect()
        return { initialWidth, storageReads, rowQueries, syncGcrDuringMorph, styleMutations }
      })
      assert.equal(metrics.initialWidth, '188px')
      assert.equal(metrics.storageReads, 0, 'repeated morph.updated should reuse cached widths without reading localStorage')
      assert.equal(metrics.styleMutations, 0, 'unchanged th.style.width should not trigger redundant DOM style writes')
      assert.equal(metrics.syncGcrDuringMorph, 0, 'morph.updated should defer pinned column measurement to rAF')
      assert.equal(metrics.rowQueries, 0, 'updateSelectionStats should skip per-row queries when no row is selected')
    },
    { init },
  )
  assert.deepEqual(failures, [])
})
