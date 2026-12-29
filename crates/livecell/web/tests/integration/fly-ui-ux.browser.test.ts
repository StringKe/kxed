import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'

type ProbeWindow = typeof window & { __blocked: string[]; __copied: string[] }

const STYLE = ['tokens.css', 'tokens-components.css', 'motion.css', 'input.css', 'surface.css', 'card.css', 'tables.css', 'table-view.css', 'actions.css', 'drawer.css', 'collection.css', 'slots.css', 'fly-table-ux.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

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

it('section、fieldset、tabs、card 内嵌套的卡片在明暗主题下用次级细边框，去掉阴影', async () => {
  const kinds = ['section', 'fieldset', 'tabs', 'card']
  const body = kinds
    .map(
      (outer) => `<div data-outer class="kxed-${outer}" data-kxed-surface="card">
    ${kinds.map((inner) => `<div class="kxed-${inner}" data-kxed-surface="card">inner</div>`).join('')}
  </div>`,
    )
    .join('')
  const failures = await within(body, async (page) => {
    for (const theme of ['light', 'dark']) {
      await page.evaluate((value) => document.documentElement.setAttribute('data-kxed-theme', value), theme)
      const styles = await page.locator('[data-outer] > div').evaluateAll((nodes) =>
        nodes.map((node) => {
          const outer = getComputedStyle(window.defined(node.parentElement))
          const inner = getComputedStyle(node)
          return { outer: outer.borderTopWidth, border: inner.borderTopWidth, shadow: inner.boxShadow, sameBg: inner.backgroundColor === outer.backgroundColor }
        }),
      )
      expect(styles.length).toBe(kinds.length ** 2)
      for (const [i, style] of styles.entries()) {
        expect(style.outer).toBe('1px')
        expect(style.border).toBe('1px')
        expect(style.sameBg, JSON.stringify({ theme, i, style })).toBe(false)
        expect(style.shadow).toBe('none')
      }
    }
  })
  expect(failures).toStrictEqual([])
})

it('表格页签、MoneyInput 的 tabular-nums 与多级表头样式生效', async () => {
  const body = `
    <div class="kxed-fly">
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
            <tr class="kxed-table-row"><td class="kxed-table-cell">100.00</td><td class="kxed-table-cell">10.00</td></tr>
          </tbody>
        </table>
      </div>
    </div>`
  const failures = await within(body, async (page) => {
    const metrics = await page.evaluate(() => {
      const money = getComputedStyle(window.element('#money'))
      const tabAll = getComputedStyle(window.element('#tab-all'))
      const grp = getComputedStyle(window.element('#grp'))
      return {
        moneyAlign: money.textAlign,
        moneyTabular: money.fontVariantNumeric,
        tabBorderBottom: tabAll.borderBottomWidth,
        grpAlign: grp.textAlign,
      }
    })
    expect(metrics.moneyAlign, '金额输入与 NumberInput 一样从左向右读').toMatch(/start|left/)
    expect(metrics.moneyTabular).toBe('tabular-nums')
    const alignments = await page.evaluate(() =>
      ['ltr', 'rtl'].map((dir) => {
        const read = (id: string) => {
          const input = window.element(`#${id}`)
          input.dir = dir
          return getComputedStyle(input).textAlign
        }
        return [read('money'), read('number')]
      }),
    )
    for (const [money, number] of alignments) expect(money).toBe(number)
    expect(metrics.tabBorderBottom).toBe('2px')
    expect(metrics.grpAlign).toBe('center')
  })
  expect(failures).toStrictEqual([])
})

it('点击表格行时高亮且忽略交互控件，morph 后按 data-row-key 保留高亮，按 Escape 清除', async () => {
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
    const highlighted = () => page.evaluate(() => [...document.querySelectorAll<HTMLElement>('tr[data-kxed-highlighted="true"]')].map((row) => row.dataset.rowKey))
    await page.click('#r1-btn')
    await page.click('#r1-link')
    await page.click('#r1-chk')
    expect(await highlighted()).toStrictEqual([])

    await page.click('#r1-cell')
    expect(await highlighted()).toStrictEqual(['order-1'])

    await page.click('#r2-cell')
    expect(await highlighted()).toStrictEqual(['order-2'])

    // 模拟 Livecell/Alpine DOM morph 重建 tbody 后通过 morph.updated 恢复高亮。
    await page.evaluate(() => {
      const host = window.element('#host')
      host.innerHTML = `
        <table id="ledger" class="kxed-table">
          <tbody class="kxed-table-body">
            <tr class="kxed-table-row" data-row-key="order-1"><td class="kxed-table-cell">Order 1</td></tr>
            <tr class="kxed-table-row" data-row-key="order-2"><td class="kxed-table-cell">Order 2 updated</td></tr>
          </tbody>
        </table>`
      window.kxedHooks.emit('morph.updated', { element: host })
    })
    expect(await highlighted()).toStrictEqual(['order-2'])

    await page.keyboard.press('Escape')
    expect(await highlighted()).toStrictEqual([])
  })
  expect(failures).toStrictEqual([])
})

it('标了 backdrop-close=false 或表单已改的弹窗点击遮罩不关闭，干净的确认弹窗仍可关闭', async () => {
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
      ;(window as ProbeWindow).__blocked = []
      document.addEventListener('kxed:backdrop-blocked', (event) => (window as ProbeWindow).__blocked.push((event.target as Element).id))
    })

    // 显式禁止点遮罩关闭
    await page.evaluate(() => window.element('#guard-backdrop').click())
    expect(await page.evaluate(() => getComputedStyle(window.element('#guard-modal')).display !== 'none')).toBe(true)
    expect(await page.evaluate(() => window.element('#guard-modal').getAttribute('data-kxed-backdrop-blocked'))).toBe('true')

    // 填过表单的弹窗阻止误触关闭
    await page.fill('#dirty-input', 'draft note')
    await page.evaluate(() => window.element('#dirty-backdrop').click())
    expect(await page.evaluate(() => getComputedStyle(window.element('#dirty-modal')).display !== 'none')).toBe(true)
    expect(await page.evaluate(() => (window as ProbeWindow).__blocked)).toStrictEqual(['guard-modal', 'dirty-modal'])

    // 纯确认/只读弹窗保持点击遮罩可关闭
    await page.evaluate(() => window.element('#confirm-backdrop').click())
    await page.waitForFunction(() => getComputedStyle(window.element('#confirm-modal')).display === 'none')
  })
  expect(failures).toStrictEqual([])
})

it('点击委托处理的 [data-kxed-copy] 时复制文本、切换已复制状态并经 polite 实时区域播报', async () => {
  const body = `
    <button id="copy-btn" type="button" data-kxed-copy="INV-2026-0001" data-kxed-copy-done="已复制">复制单号</button>
    <button id="copy-fail" type="button" data-kxed-copy="SECRET">复制失败</button>`
  const init = () => {
    ;(window as ProbeWindow).__copied = []
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        writeText: (text: string) => {
          if (text === 'SECRET') return Promise.reject(new Error('denied'))
          ;(window as ProbeWindow).__copied.push(text)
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
      expect(await page.evaluate(() => (window as ProbeWindow).__copied)).toStrictEqual(['INV-2026-0001'])
      expect(await page.textContent('#copy-btn')).toBe('已复制')
      expect(await page.evaluate(() => document.querySelector('[data-kxed-copy-live][role="status"][aria-live="polite"]')?.textContent)).toBe('Copied')

      await page.click('#copy-fail')
      await page.waitForFunction(() => document.getElementById('copy-fail')?.getAttribute('data-kxed-copied') === 'false')
      expect(await page.evaluate(() => document.querySelector('[data-kxed-copy-live]')?.textContent ?? '')).toMatch(/Could not copy/)
    },
    { init },
  )
  expect(failures).toStrictEqual([])
})

it('固定列表格内容放得下时不出现浮起阴影与内部纵向滚动条，仅横向溢出时显示阴影', async () => {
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
        shadow: getComputedStyle(window.element('th[data-pin]', scroll), '::after').boxShadow !== 'none',
        overflow: getComputedStyle(scroll).overflowY,
        vertical: scroll.scrollHeight > scroll.clientHeight,
      })),
    )
    expect(states.length).toBe(widths.length)
    for (const [index, state] of states.entries()) {
      const [available, required] = widths[index]
      const clipped = required > available
      expect(state, String(widths[index])).toStrictEqual({ start: false, end: clipped, shadow: clipped, overflow: 'clip', vertical: false })
    }
  })
  expect(failures).toStrictEqual([])
})
