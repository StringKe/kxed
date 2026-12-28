import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = resolve(import.meta.dirname, '../../../assets')
const STYLE = ['tokens.css', 'tokens-components.css', 'motion.css', 'surface.css', 'card.css', 'tables.css', 'table-view.css', 'actions.css', 'drawer.css', 'collection.css', 'fly-table-ux.css', 'fly-enhancements.css'].map((name) => readFileSync(resolve(ASSETS, name), 'utf8')).join('\n')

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

test('nested cards inside section/fieldset/tabs/card use secondary thin border and drop shadows in light and dark themes', async () => {
  const kinds = ['section', 'fieldset', 'tabs', 'card']
  const body = kinds
    .map(
      (outer) => `<div data-outer class="kxed-${outer}" data-kxed-surface="card">
    ${kinds.map((inner) => `<div class="kxed-${inner}" data-kxed-surface="card">inner</div><div class="kxed-${inner}" data-kxed-surface="card" data-kxed-surface-force="card">forced</div>`).join('')}
  </div>`,
    )
    .join('')
  const failures = await within(body, async (page) => {
    for (const theme of ['light', 'dark']) {
      await page.evaluate((value) => document.documentElement.setAttribute('data-kxed-theme', value), theme)
      const styles = await page.locator('[data-outer] > div').evaluateAll((nodes) =>
        nodes.map((node) => {
          const outer = getComputedStyle(node.parentElement)
          const inner = getComputedStyle(node)
          return { outer: outer.borderTopWidth, border: inner.borderTopWidth, shadow: inner.boxShadow, sameBg: inner.backgroundColor === outer.backgroundColor }
        }),
      )
      assert.equal(styles.length, kinds.length ** 2 * 2)
      for (const [i, style] of styles.entries()) {
        assert.equal(style.outer, '1px')
        assert.equal(style.border, '1px')
        assert.equal(style.sameBg, i % 2 === 1, JSON.stringify({ theme, i, style }))
        if (i % 2 === 0) assert.equal(style.shadow, 'none')
      }
    }
  })
  assert.deepEqual(failures, [])
})

test('compact theme, tabular-nums, FilterTabs, topbar clock, MoneyInput and scroll-driven table shadow styles apply cleanly', async () => {
  const body = `
    <div id="compact-root" class="kxed-fly kxed-density-compact">
      <div class="kxed-topbar-clock"><span id="clock">12:34:56</span><span class="kxed-topbar-clock-tz">UTC+8</span></div>
      <div class="kxed-table-tabs" role="tablist">
        <a id="tab-all" href="#all" class="kxed-table-tab" role="tab" aria-selected="true" data-kxed-active="true"><span class="kxed-table-tab-label">全部</span> <span class="kxed-table-tab-badge">12</span></a>
        <a id="tab-paid" href="#paid" class="kxed-table-tab" role="tab" aria-selected="false"><span class="kxed-table-tab-label">已支付</span></a>
      </div>
      <input id="money" class="kxed-input kxed-money-input" value="1280.50" />
      <div class="kxed-input-wrap" data-livecell-number-input><input id="number" class="kxed-input" value="1280.50" /></div>
      <div class="kxed-table-scroll" data-overflow="auto">
        <table class="kxed-table">
          <thead class="kxed-table-head">
            <tr><th id="grp" class="kxed-table-header-cell kxed-table-column-group" colspan="2">金额</th></tr>
            <tr><th class="kxed-table-header-cell">实付</th><th class="kxed-table-header-cell">税额</th></tr>
          </thead>
          <tbody class="kxed-table-body">
            <tr class="kxed-table-row"><td id="num-cell" class="kxed-table-cell kxed-table-cell-money">100.00</td><td class="kxed-table-cell">10.00</td></tr>
          </tbody>
        </table>
      </div>
    </div>`
  const failures = await within(body, async (page) => {
    const metrics = await page.evaluate(() => {
      const compact = getComputedStyle(document.getElementById('compact-root'))
      const money = getComputedStyle(document.getElementById('money'))
      const numCell = getComputedStyle(document.getElementById('num-cell'))
      const tabAll = getComputedStyle(document.getElementById('tab-all'))
      const grp = getComputedStyle(document.getElementById('grp'))
      return {
        compactFontSize: compact.fontSize,
        moneyAlign: money.textAlign,
        moneyTabular: money.fontVariantNumeric,
        cellTabular: numCell.fontVariantNumeric,
        tabBorderBottom: tabAll.borderBottomWidth,
        grpAlign: grp.textAlign,
      }
    })
    assert.equal(metrics.compactFontSize, '12px')
    assert.match(metrics.moneyAlign, /start|left/, 'amount inputs read left to right like NumberInput')
    assert.equal(metrics.moneyTabular, 'tabular-nums')
    const alignments = await page.evaluate(() =>
      ['ltr', 'rtl'].map((dir) => {
        const read = (id) => {
          const input = document.getElementById(id)
          input.dir = dir
          return getComputedStyle(input).textAlign
        }
        return [read('money'), read('number')]
      }),
    )
    for (const [money, number] of alignments) assert.equal(money, number)
    assert.equal(metrics.cellTabular, 'tabular-nums')
    assert.equal(metrics.tabBorderBottom, '2px')
    assert.equal(metrics.grpAlign, 'center')
  })
  assert.deepEqual(failures, [])
})

test('table row click highlights, ignores interactive controls, survives morph by data-row-key, and clears on Escape', async () => {
  const body = `
    <div id="host">
      <table id="ledger" class="kxed-table">
        <tbody class="kxed-table-body">
          <tr id="r1" class="kxed-table-row" data-row-key="order-1">
            <td id="r1-cell" class="kxed-table-cell">Order 1</td>
            <td class="kxed-table-cell">
              <button id="r1-btn" type="button">Edit</button>
              <a id="r1-link" href="#detail">Detail</a>
              <input id="r1-chk" type="checkbox" />
            </td>
          </tr>
          <tr id="r2" class="kxed-table-row" data-row-key="order-2">
            <td id="r2-cell" class="kxed-table-cell">Order 2</td>
            <td class="kxed-table-cell"><span>Done</span></td>
          </tr>
        </tbody>
      </table>
    </div>`
  const failures = await within(body, async (page) => {
    const highlighted = () => page.evaluate(() => [...document.querySelectorAll('tr[data-kxed-highlighted="true"]')].map((row) => row.dataset.rowKey))
    await page.click('#r1-btn')
    await page.click('#r1-link')
    await page.click('#r1-chk')
    assert.deepEqual(await highlighted(), [])

    await page.click('#r1-cell')
    assert.deepEqual(await highlighted(), ['order-1'])

    await page.click('#r2-cell')
    assert.deepEqual(await highlighted(), ['order-2'])

    // 模拟 Livecell/Alpine DOM morph 重建 tbody 后通过 morph.updated 恢复高亮。
    await page.evaluate(() => {
      const host = document.getElementById('host')
      host.innerHTML = `
        <table id="ledger" class="kxed-table">
          <tbody class="kxed-table-body">
            <tr class="kxed-table-row" data-row-key="order-1"><td class="kxed-table-cell">Order 1</td></tr>
            <tr class="kxed-table-row" data-row-key="order-2"><td class="kxed-table-cell">Order 2 updated</td></tr>
          </tbody>
        </table>`
      window.$kxed.hooks.emit('morph.updated', { element: host })
    })
    assert.deepEqual(await highlighted(), ['order-2'])

    await page.keyboard.press('Escape')
    assert.deepEqual(await highlighted(), [])
  })
  assert.deepEqual(failures, [])
})

test('backdrop guard blocks closing modals/drawers marked backdrop-close=false or with dirty form controls, while allowing clean confirm dialogs', async () => {
  const body = `
    <div id="guard-modal" class="kxed-modal" data-kxed-backdrop-close="false" x-data="{ open: true }" x-show="open">
      <div id="guard-backdrop" class="kxed-modal-backdrop" x-on:click="open = false"></div>
      <div class="kxed-modal-panel" role="dialog" aria-modal="true"><p>Locked form</p></div>
    </div>
    <div id="dirty-modal" class="kxed-modal" x-data="{ open: true }" x-show="open">
      <div id="dirty-backdrop" class="kxed-modal-backdrop" x-on:click="open = false"></div>
      <div class="kxed-modal-panel" role="dialog" aria-modal="true">
        <input id="dirty-input" type="text" value="" />
      </div>
    </div>
    <div id="confirm-modal" class="kxed-modal" x-data="{ open: true }" x-show="open">
      <div id="confirm-backdrop" class="kxed-modal-backdrop" x-on:click="open = false"></div>
      <div class="kxed-modal-panel" role="dialog" aria-modal="true"><p>Readonly confirm</p></div>
    </div>`
  const failures = await within(body, async (page) => {
    await page.evaluate(() => {
      window.__blocked = []
      document.addEventListener('kxed:backdrop-blocked', (event) => window.__blocked.push(event.target.id))
    })

    // 显式禁止点遮罩关闭
    await page.evaluate(() => document.getElementById('guard-backdrop').click())
    assert.equal(await page.evaluate(() => getComputedStyle(document.getElementById('guard-modal')).display !== 'none'), true)
    assert.equal(await page.evaluate(() => document.getElementById('guard-modal').getAttribute('data-kxed-backdrop-blocked')), 'true')

    // 填过表单的弹窗阻止误触关闭
    await page.fill('#dirty-input', 'draft note')
    await page.evaluate(() => document.getElementById('dirty-backdrop').click())
    assert.equal(await page.evaluate(() => getComputedStyle(document.getElementById('dirty-modal')).display !== 'none'), true)
    assert.deepEqual(await page.evaluate(() => window.__blocked), ['guard-modal', 'dirty-modal'])

    // 纯确认/只读弹窗保持点击遮罩可关闭
    await page.evaluate(() => document.getElementById('confirm-backdrop').click())
    await page.waitForFunction(() => getComputedStyle(document.getElementById('confirm-modal')).display === 'none')
  })
  assert.deepEqual(failures, [])
})

test('delegated [data-kxed-copy] copies text, toggles copied state and announces via polite live region without inline scripts', async () => {
  const body = `
    <button id="copy-btn" type="button" data-kxed-copy="INV-2026-0001" data-kxed-copy-done="已复制">复制单号</button>
    <button id="copy-fail" type="button" data-kxed-copy="SECRET">复制失败</button>`
  const init = () => {
    window.__copied = []
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        writeText: (text) => {
          if (text === 'SECRET') return Promise.reject(new Error('denied'))
          window.__copied.push(text)
          return Promise.resolve()
        },
      },
    })
  }
  const failures = await within(
    body,
    async (page) => {
      await page.click('#copy-btn')
      await page.waitForFunction(() => document.getElementById('copy-btn')?.getAttribute('data-kxed-copied') === 'true')
      assert.deepEqual(await page.evaluate(() => window.__copied), ['INV-2026-0001'])
      assert.equal(await page.textContent('#copy-btn'), '已复制')
      assert.equal(await page.evaluate(() => document.querySelector('[data-kxed-copy-live][role="status"][aria-live="polite"]')?.textContent), 'Copied')

      await page.click('#copy-fail')
      await page.waitForFunction(() => document.getElementById('copy-fail')?.getAttribute('data-kxed-copied') === 'false')
      assert.match(await page.evaluate(() => document.querySelector('[data-kxed-copy-live]')?.textContent || ''), /Could not copy/)
    },
    { init },
  )
  assert.deepEqual(failures, [])
})

test('pinned table shows no floating shadow or inner vertical scrollbar when content fits, and enables shadow only on horizontal overflow', async () => {
  const widths = Array.from({ length: 12 }, (_, i) => [360 + i * 17, 360 + i * 17 + ((i % 3) - 1) * 40])
  const body = widths
    .map(
      ([available, required]) => `<div style="width:${available}px">
    <div class="kxed-table-scroll" data-overflow="auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-on:resize.window="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end">
      <table class="kxed-table" style="min-width:${required}px;width:100%">
        <thead class="kxed-table-head"><tr>
          <th class="kxed-table-header-cell">商品</th>
          <th class="kxed-table-header-cell kxed-table-fixed-end kxed-table-fixed-end-edge" data-pin="end">操作</th>
        </tr></thead>
        <tbody class="kxed-table-body"><tr class="kxed-table-row">
          <td class="kxed-table-cell">手表</td>
          <td class="kxed-table-cell kxed-table-fixed-end kxed-table-fixed-end-edge" data-pin="end">编辑</td>
        </tr></tbody>
      </table>
    </div></div>`,
    )
    .join('')
  const failures = await within(body, async (page) => {
    await page.waitForFunction(() => document.querySelector('.kxed-table-scroll[data-shadow-end="true"]'))
    const states = await page.locator('.kxed-table-scroll').evaluateAll((scrolls) =>
      scrolls.map((scroll) => ({
        start: scroll.hasAttribute('data-shadow-start'),
        end: scroll.getAttribute('data-shadow-end') === 'true',
        shadow: getComputedStyle(scroll.querySelector('th[data-pin]'), '::after').boxShadow !== 'none',
        overflow: getComputedStyle(scroll).overflowY,
        vertical: scroll.scrollHeight > scroll.clientHeight,
      })),
    )
    assert.equal(states.length, widths.length)
    for (const [index, state] of states.entries()) {
      const [available, required] = widths[index]
      const clipped = required > available
      assert.deepEqual(state, { start: false, end: clipped, shadow: clipped, overflow: 'clip', vertical: false }, String(widths[index]))
    }
  })
  assert.deepEqual(failures, [])
})
