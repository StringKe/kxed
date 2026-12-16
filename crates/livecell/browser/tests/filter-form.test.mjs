import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')
const STYLES = `<style>[x-cloak]{display:none!important}${css('tokens.css', 'motion.css', 'livecell.css', 'field-shell.css', 'components.css', 'buttons.css', 'filter-layout.css', 'filter-advanced.css', 'select-dropdown.css', 'datetime.css')}</style>`

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run, options = {}) {
  const opened = await openPage(browser, body, { head: STYLES, ...options })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('filterFormPlugin 在文本/数字输入框按 Enter 时优先点击可见提交按钮并跳过隐藏、禁用与非文本控件', async () => {
  const body = `
    <div id="outside-wrap"><input id="outside-input" type="text"></div>
    <div id="form-a" class="kxed-bar-filter" data-kxed-filter-form>
      <div class="kxed-bar-filter-fields">
        <div class="kxed-field"><div class="kxed-input-wrap"><input id="kw" type="text" class="kxed-input"></div></div>
        <div class="kxed-field"><div class="kxed-filter-number-range"><div class="kxed-filter-number-range-inputs"><div class="kxed-input-wrap"><input id="min-price" type="number" class="kxed-input"></div><span class="kxed-number-range-separator">~</span><div class="kxed-input-wrap"><input id="max-price" type="number" class="kxed-input"></div></div></div></div>
        <input id="chk" type="checkbox" class="kxed-checkbox">
        <input id="rad" type="radio" class="kxed-radio">
        <input id="btn-in" type="button" value="Btn">
        <input id="sub-in" type="submit" value="NativeSub">
        <textarea id="ta" class="kxed-textarea"></textarea>
      </div>
      <div class="kxed-bar-filter-actions">
        <button id="submit-hidden" type="button" hidden data-kxed-filter-submit>隐藏提交</button>
        <button id="submit-disabled" type="button" disabled data-kxed-filter-submit>禁用提交</button>
        <button id="submit-visible" type="button" class="kxed-button" data-kxed-filter-submit>查询</button>
      </div>
    </div>
    <div id="form-b" data-livecell-filter-form>
      <input id="dir-input" type="search">
      <button id="submit-b" type="button" data-kxed-filter-submit>提交B</button>
    </div>`
  await within(body, async (page) => {
    await page.evaluate(() => {
      window.__clicks = []
      window.__defaultPrevented = []
      for (const id of ['submit-hidden', 'submit-disabled', 'submit-visible', 'submit-b']) {
        document.getElementById(id).addEventListener('click', () => window.__clicks.push(id))
      }
      document.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') window.__defaultPrevented.push(e.defaultPrevented)
      })
    })

    await page.focus('#kw')
    await page.keyboard.press('Enter')
    assert.deepEqual(await page.evaluate(() => window.__clicks), ['submit-visible'])
    assert.deepEqual(await page.evaluate(() => window.__defaultPrevented), [true])

    await page.focus('#min-price')
    await page.keyboard.press('Enter')
    assert.deepEqual(await page.evaluate(() => window.__clicks), ['submit-visible', 'submit-visible'])

    // 通过 data-livecell-filter-form 指令绑定同样生效。
    await page.focus('#dir-input')
    await page.keyboard.press('Enter')
    assert.deepEqual(await page.evaluate(() => window.__clicks), ['submit-visible', 'submit-visible', 'submit-b'])

    // 排除的控件类型、textarea 与表单外输入框不触发提交。
    for (const selector of ['#chk', '#rad', '#btn-in', '#sub-in', '#ta', '#outside-input']) {
      await page.focus(selector)
      await page.keyboard.press('Enter')
    }
    assert.deepEqual(await page.evaluate(() => window.__clicks), ['submit-visible', 'submit-visible', 'submit-b'])
  })
})

test('filterFormPlugin 放行输入法组合、修饰键与展开中的 combobox/listbox', async () => {
  const body = `
    <div id="form" data-kxed-filter-form>
      <input id="plain" type="text">
      <input id="combo-open" type="text" role="combobox" aria-expanded="true">
      <div class="kxed-select-open"><input id="sel-open-input" type="text"></div>
      <div class="kxed-select-panel" x-data="kxedPicker({search:''})">
        <button id="open-sel" type="button" class="kxed-select-trigger" aria-expanded="false" x-bind:aria-expanded="open ? 'true' : 'false'" x-on:click="open = true">选状态</button>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <input id="opt-search" type="search" class="kxed-options-search">
          <button id="opt-1" type="button" class="kxed-select-option">启用</button>
        </div>
      </div>
      <button id="submit" type="button" data-kxed-filter-submit>查询</button>
    </div>`
  await within(body, async (page) => {
    await page.evaluate(() => {
      window.__submits = 0
      window.__picked = 0
      document.getElementById('submit').addEventListener('click', () => (window.__submits += 1))
      document.getElementById('opt-1').addEventListener('click', () => (window.__picked += 1))
    })

    // 修饰键与输入法组合态放行。
    await page.focus('#plain')
    await page.keyboard.press('Control+Enter')
    await page.keyboard.press('Shift+Enter')
    await page.keyboard.press('Alt+Enter')
    await page.evaluate(() => {
      const input = document.getElementById('plain')
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true }))
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true, cancelable: true }))
    })
    assert.equal(await page.evaluate(() => window.__submits), 0)

    // 展开的 combobox / .kxed-select-open 放行。
    await page.focus('#combo-open')
    await page.keyboard.press('Enter')
    await page.focus('#sel-open-input')
    await page.keyboard.press('Enter')
    assert.equal(await page.evaluate(() => window.__submits), 0)

    // 展开 searchable select 后在搜索框按 Enter 只选中选项，不触发表单提交。
    await page.click('#open-sel')
    await page.waitForFunction(() => document.activeElement?.id === 'opt-search')
    await page.keyboard.press('Enter')
    assert.equal(await page.evaluate(() => window.__picked), 1)
    assert.equal(await page.evaluate(() => window.__submits), 0)
  })
})

test('filterFormPlugin 在按 Enter 提交前自动 flush Livecell 防抖草稿并发送 $filters 查询', async () => {
  const body = `
    <main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
      <div class="kxed-bar-filter" data-kxed-filter-form>
        <input id="q" type="text" data-livecell-model="field:t.draft_name" data-livecell-debounce="5000">
        <button id="go" type="button" data-kxed-filter-submit data-livecell-click="t.$filters" data-livecell-params='["submit"]'>查询</button>
      </div>
    </main>`
  const opened = await openPage(browser, body, {
    head: STYLES,
    files: { '/live': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['post'] }) } },
  })
  try {
    const { page } = opened
    const requests = []
    await page.route('**/live', (route) => {
      if (route.request().method() === 'GET') return route.fulfill({ json: { protocol: 1, transport: ['post'] } })
      const payload = route.request().postDataJSON()
      requests.push(payload)
      return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + requests.length, event_id: payload.event_id, returns: [], assets: [], effects: [] } })
    })

    await page.fill('#q', 'alice')
    // 5s 防抖尚未到期，直接按 Enter 必须立即 flush 草稿并触发 $filters submit。
    await page.keyboard.press('Enter')
    await page.locator('[data-livecell-revision="2"]').waitFor()
    assert.equal(requests.length, 1)
    assert.deepEqual(requests[0].updates, [{ path: 'field:t.draft_name', value: 'alice' }])
    assert.deepEqual(
      requests[0].calls.map(({ method, params }) => ({ method, params })),
      [{ method: 't.$filters', params: ['submit'] }],
    )
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('filter-advanced.css 在桌面端与窄屏及暗色主题下无重叠、无裁切并符合几何约定', async () => {
  const body = `
    <div id="root" class="kxed-bar-filter-scope" data-kxed-theme="dark">
      <div id="qf" class="kxed-query-filter" data-kxed-expanded="false">
        <div class="kxed-query-filter-main">
          <div id="qf-fields" class="kxed-query-filter-fields">
            <div class="kxed-query-filter-cell"><span class="kxed-query-filter-label">关键词</span><div class="kxed-query-filter-control"><div class="kxed-input-wrap"><input class="kxed-input" value="test"></div></div></div>
            <div class="kxed-query-filter-cell kxed-query-filter-cell-composite">
              <div class="kxed-query-filter-control">
                <div class="kxed-filter-composite">
                  <div class="kxed-filter-composite-dim"><div class="kxed-select-panel kxed-select-compact"><button type="button" class="kxed-select-trigger">订单号</button></div></div>
                  <div class="kxed-filter-composite-control"><div class="kxed-input-wrap"><input class="kxed-input" value="ORD"></div></div>
                </div>
              </div>
            </div>
            <div class="kxed-query-filter-cell">
              <span class="kxed-query-filter-label">金额</span>
              <div class="kxed-query-filter-control">
                <div class="kxed-filter-number-range">
                  <div class="kxed-filter-number-range-inputs">
                    <div class="kxed-input-wrap kxed-filter-number-box"><input class="kxed-input" value="10"><span class="kxed-filter-number-affix">元</span></div>
                    <span class="kxed-number-range-separator">至</span>
                    <div class="kxed-input-wrap kxed-filter-number-box"><input class="kxed-input" value="99"><span class="kxed-filter-number-affix">元</span></div>
                  </div>
                </div>
              </div>
            </div>
          </div>
          <div class="kxed-query-filter-actions">
            <button type="button" class="kxed-button kxed-color-primary" data-kxed-filter-submit>查询</button>
            <button type="button" class="kxed-button kxed-button-default">重置</button>
          </div>
        </div>
        <div class="kxed-query-filter-toggle-wrap"><button type="button" class="kxed-query-filter-toggle">展开</button></div>
      </div>
      <div id="bar" class="kxed-bar-filter" data-kxed-filter-form>
        <div class="kxed-bar-filter-fields">
          <div class="kxed-field"><span class="kxed-label">关键词</span><div class="kxed-input-wrap"><input class="kxed-input" value="test"></div></div>
        </div>
        <div class="kxed-bar-filter-actions">
          <button type="button" class="kxed-button kxed-color-primary" data-kxed-filter-submit>查询</button>
          <button type="button" class="kxed-button kxed-button-default kxed-bar-filter-advanced-trigger" data-kxed-active="true">
            高级筛选 <span class="kxed-query-filter-hidden-count">2</span>
          </button>
        </div>
      </div>
      <div class="kxed-filter-chips">
        <span class="kxed-filter-chip"><span class="kxed-filter-chip-label">状态</span><span class="kxed-filter-chip-value">已启用</span><a class="kxed-filter-chip-clear" href="#x">×</a></span>
        <a class="kxed-filter-chips-clear" href="#all">清空</a>
      </div>
      <div id="backdrop" class="kxed-bar-filter-backdrop"></div>
      <aside id="drawer" class="kxed-bar-filter-drawer" role="dialog">
        <div class="kxed-bar-filter-drawer-head"><h2 class="kxed-bar-filter-drawer-title">筛选条件</h2><button type="button" class="kxed-close-button">×</button></div>
        <div class="kxed-bar-filter-drawer-body">
          <div class="kxed-filter-builder">
            <div class="kxed-filter-builder-match">匹配：<span>全部</span></div>
            <div class="kxed-filter-builder-rows">
              <div id="row" class="kxed-filter-builder-row">
                <select class="kxed-select"><option>金额</option></select>
                <select class="kxed-select"><option>区间</option></select>
                <div class="kxed-filter-builder-range"><div class="kxed-input-wrap"><input class="kxed-input"></div><span>~</span><div class="kxed-input-wrap"><input class="kxed-input"></div></div>
                <button type="button" class="kxed-filter-builder-remove">×</button>
              </div>
            </div>
            <p class="kxed-filter-builder-empty">暂无条件</p>
            <div class="kxed-filter-builder-footer"><button type="button" class="kxed-button">添加条件</button></div>
          </div>
        </div>
        <div class="kxed-bar-filter-drawer-footer"><button type="button" class="kxed-button kxed-color-primary">应用</button></div>
      </aside>
    </div>`
  await within(
    body,
    async (page) => {
      const desktop = await page.evaluate(() => {
        const drawer = document.getElementById('drawer').getBoundingClientRect()
        const backdrop = getComputedStyle(document.getElementById('backdrop'))
        const row = getComputedStyle(document.getElementById('row')).gridTemplateColumns.split(' ')
        const qfFields = getComputedStyle(document.getElementById('qf-fields')).gridTemplateColumns.split(' ')
        const qfMain = document.querySelector('.kxed-query-filter-main').getBoundingClientRect()
        const bar = document.getElementById('bar')
        return {
          drawerWidth: Math.round(drawer.width),
          drawerHeight: Math.round(drawer.height),
          drawerRight: Math.round(drawer.right),
          zIndex: backdrop.zIndex,
          cols: row.length,
          qfCols: qfFields.length,
          qfMainHeight: Math.round(qfMain.height),
          barOverflow: bar.scrollWidth > bar.clientWidth,
        }
      })
      assert.equal(desktop.drawerWidth, 544)
      assert.equal(desktop.drawerHeight, 800)
      assert.equal(desktop.drawerRight, 1280)
      assert.equal(desktop.zIndex, '1000')
      assert.equal(desktop.cols, 4)
      assert.equal(desktop.qfCols, 3)
      assert.ok(desktop.qfMainHeight <= 72, `collapsed QueryFilter height ${desktop.qfMainHeight}`)
      assert.equal(desktop.barOverflow, false)

      await page.setViewportSize({ width: 390, height: 844 })
      const narrow = await page.evaluate(() => {
        const drawerEl = document.getElementById('drawer')
        const drawer = drawerEl.getBoundingClientRect()
        const style = getComputedStyle(drawerEl)
        const rowCols = getComputedStyle(document.getElementById('row')).gridTemplateColumns.split(' ')
        const bar = document.getElementById('bar')
        return {
          drawerWidth: Math.round(drawer.width),
          drawerBottom: Math.round(drawer.bottom),
          maxHeight: style.maxHeight,
          topRadius: parseFloat(style.borderTopLeftRadius),
          cols: rowCols.length,
          barOverflow: bar.scrollWidth > bar.clientWidth,
          drawerOverflow: drawerEl.scrollWidth > drawerEl.clientWidth,
        }
      })
      assert.equal(narrow.drawerWidth, 390)
      assert.equal(narrow.drawerBottom, 844)
      assert.ok(Math.abs(parseFloat(narrow.maxHeight) - 844 * 0.85) < 1)
      assert.ok(narrow.topRadius > 0)
      assert.equal(narrow.cols, 1)
      assert.equal(narrow.barOverflow, false)
      assert.equal(narrow.drawerOverflow, false)
    },
    { viewport: { width: 1280, height: 800 } },
  )
})
