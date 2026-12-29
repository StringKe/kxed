import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/wire'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'

type ProbeWindow = typeof window & { __clicks: string[]; __defaultPrevented: boolean[]; __submits: number; __picked: number; __first: Record<string, string> }

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')
const STYLES = `<style>[x-cloak]{display:none!important}${css('tokens.css', 'tokens-components.css', 'motion.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'buttons.css', 'collections.css', 'filter-layout.css', 'filter-advanced.css', 'select-dropdown.css', 'datetime.css')}</style>`

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>, options: OpenPageOptions = {}) {
  const opened = await openPage(browser, body, { head: STYLES, ...options })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('filterFormPlugin 在文本/数字输入框按 Enter 时优先点击可见提交按钮并跳过隐藏、禁用与非文本控件', async () => {
  const body = `
    <div id="outside-wrap"><input id="outside-input" type="text"></div>
    <div id="form-a" class="kxed-query-filter" data-kxed-filter-form>
      <div class="kxed-query-filter-fields">
        <div class="kxed-field"><div class="kxed-input-wrap"><input id="kw" type="text" class="kxed-input"></div></div>
        <div class="kxed-field"><div class="kxed-filter-number-range"><div class="kxed-filter-number-range-inputs"><div class="kxed-input-wrap"><input id="min-price" type="number" class="kxed-input"></div><span class="kxed-number-range-separator">~</span><div class="kxed-input-wrap"><input id="max-price" type="number" class="kxed-input"></div></div></div></div>
        <input id="chk" type="checkbox" class="kxed-checkbox">
        <input id="rad" type="radio" class="kxed-radio">
        <input id="btn-in" type="button" value="Btn">
        <input id="sub-in" type="submit" value="NativeSub">
        <textarea id="ta" class="kxed-textarea"></textarea>
      </div>
      <div class="kxed-query-filter-actions">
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
      const probe = window as ProbeWindow
      probe.__clicks = []
      probe.__defaultPrevented = []
      for (const id of ['submit-hidden', 'submit-disabled', 'submit-visible', 'submit-b']) {
        window.element('#' + id).addEventListener('click', () => probe.__clicks.push(id))
      }
      document.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') probe.__defaultPrevented.push(e.defaultPrevented)
      })
    })

    await page.focus('#kw')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__clicks)).toStrictEqual(['submit-visible'])
    expect(await page.evaluate(() => (window as ProbeWindow).__defaultPrevented)).toStrictEqual([true])

    await page.focus('#min-price')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__clicks)).toStrictEqual(['submit-visible', 'submit-visible'])

    // 通过 data-livecell-filter-form 指令绑定同样生效。
    await page.focus('#dir-input')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__clicks)).toStrictEqual(['submit-visible', 'submit-visible', 'submit-b'])

    // 排除的控件类型、textarea 与表单外输入框不触发提交。
    for (const selector of ['#chk', '#rad', '#btn-in', '#sub-in', '#ta', '#outside-input']) {
      await page.focus(selector)
      await page.keyboard.press('Enter')
    }
    expect(await page.evaluate(() => (window as ProbeWindow).__clicks)).toStrictEqual(['submit-visible', 'submit-visible', 'submit-b'])
  })
})

it('filterFormPlugin 放行输入法组合、修饰键与展开中的 combobox/listbox', async () => {
  const body = `
    <div id="form" data-kxed-filter-form>
      <input id="plain" type="text">
      <input id="combo-open" type="text" role="combobox" aria-expanded="true">
      <div class="kxed-select-open"><input id="sel-open-input" type="text"></div>
      <div class="kxed-select-panel" x-data="kxedPicker({search:''})">
        <button id="open-sel" type="button" class="kxed-select-trigger" aria-expanded="false" x-bind:aria-expanded="open ? 'true' : 'false'" x-on:click="show()">选状态</button>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <input id="opt-search" type="search" class="kxed-options-search" role="combobox" x-bind:aria-expanded="open ? 'true' : 'false'" data-livecell-combobox="opt-list">
          <div id="opt-list" role="listbox"><button id="opt-1" type="button" role="option" tabindex="-1" class="kxed-select-option">启用</button></div>
        </div>
      </div>
      <button id="submit" type="button" data-kxed-filter-submit>查询</button>
    </div>`
  await within(body, async (page) => {
    await page.evaluate(() => {
      const probe = window as ProbeWindow
      probe.__submits = 0
      probe.__picked = 0
      window.element('#submit').addEventListener('click', () => (probe.__submits += 1))
      window.element('#opt-1').addEventListener('click', () => (probe.__picked += 1))
    })

    // 修饰键与输入法组合态放行。
    await page.focus('#plain')
    await page.keyboard.press('Control+Enter')
    await page.keyboard.press('Shift+Enter')
    await page.keyboard.press('Alt+Enter')
    await page.evaluate(() => {
      const input = window.element('#plain')
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true }))
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true, cancelable: true }))
    })
    expect(await page.evaluate(() => (window as ProbeWindow).__submits)).toBe(0)

    // 展开的 combobox / .kxed-select-open 放行。
    await page.focus('#combo-open')
    await page.keyboard.press('Enter')
    await page.focus('#sel-open-input')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__submits)).toBe(0)

    // 展开 searchable select 后在搜索框按 Enter 不选中也不提交表单；ArrowDown 移到选项上再按 Enter 才选中。
    await page.click('#open-sel')
    await page.waitForFunction(() => document.activeElement?.id === 'opt-search')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__picked)).toBe(0)
    expect(await page.evaluate(() => (window as ProbeWindow).__submits)).toBe(0)
    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__picked)).toBe(1)
    expect(await page.evaluate(() => (window as ProbeWindow).__submits)).toBe(0)
  })
})

it('filterFormPlugin 在按 Enter 提交前自动 flush Livecell 防抖草稿并发送 $filters 查询', async () => {
  const body = `
    <main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
      <div class="kxed-query-filter" data-kxed-filter-form>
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
    const requests: WireMessage[] = []
    await page.route('**/live', (route) => {
      if (route.request().method() === 'GET') return route.fulfill({ json: { protocol: 1, transport: ['post'] } })
      const payload: WireMessage = route.request().postDataJSON()
      requests.push(payload)
      return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + requests.length, event_id: payload.event_id, returns: [], assets: [], effects: [] } })
    })

    await page.fill('#q', 'alice')
    // 5s 防抖尚未到期，直接按 Enter 必须立即 flush 草稿并触发 $filters submit。
    await page.keyboard.press('Enter')
    await page.locator('[data-livecell-revision="2"]').waitFor()
    expect(requests.length).toBe(1)
    expect(requests[0].updates).toStrictEqual([{ path: 'field:t.draft_name', value: 'alice' }])
    expect(requests[0].calls.map(({ method, params }) => ({ method, params }))).toStrictEqual([{ method: 't.$filters', params: ['submit'] }])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('即时排布的多选在下拉收起时提交一次，数值区间在焦点离开整组时两端一次提交', async () => {
  const picker = `x-data="kxedPicker()" x-on:click.outside="close()"`
  const trigger = 'class="kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()"'
  const body = `
    <main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
      <div class="kxed-picker-root" ${picker}>
        <div id="status" ${trigger}>状态</div>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <div class="kxed-select-checklist" data-kxed-commit-on-close="field:t.status"><input id="a" type="checkbox" role="option" value="a"><input id="b" type="checkbox" role="option" value="b"></div>
        </div>
      </div>
      <div class="kxed-select-panel kxed-picker-root" ${picker}>
        <input type="hidden" data-livecell-bind="field:t.tag" data-livecell-value="array" data-kxed-commit-on-close="field:t.tag" value="">
        <div id="tag" ${trigger}><span class="kxed-select-trigger-text">标签</span></div>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <button id="vip" type="button" role="option" aria-selected="false" data-kxed-value="vip" data-livecell-click="$field.toggle" data-livecell-params='["t.tag","vip"]'>VIP</button>
        </div>
      </div>
      <div data-livecell-number-range><input id="min" type="number" data-livecell-bind="field:t.min"><input id="max" type="number" data-livecell-bind="field:t.max"></div>
      <button id="elsewhere" type="button" style="position:fixed;inset:auto 0 0 auto">别处</button>
    </main>`
  const opened = await openPage(browser, body, {
    head: STYLES,
    files: { '/live': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['post'] }) } },
  })
  try {
    const { page } = opened
    const requests: WireMessage[] = []
    await page.route('**/live', (route) => {
      if (route.request().method() === 'GET') return route.fulfill({ json: { protocol: 1, transport: ['post'] } })
      const payload: WireMessage = route.request().postDataJSON()
      requests.push(payload)
      return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + requests.length, event_id: payload.event_id, returns: [], assets: [], effects: [] } })
    })
    const settled = (revision: number) => page.locator(`[data-livecell-revision="${revision}"]`).waitFor()

    await page.click('#status')
    await page.check('#a')
    await page.check('#b')
    expect(requests.length).toBe(0)
    await page.click('#elsewhere')
    await settled(2)
    expect(requests[0].updates).toStrictEqual([{ path: 'field:t.status', value: ['a', 'b'] }])

    await page.click('#tag')
    await page.click('#vip')
    expect(await page.getAttribute('#vip', 'aria-selected')).toBe('true')
    expect(requests.length).toBe(1)
    await page.click('#elsewhere')
    await settled(3)
    expect(requests[1].updates).toStrictEqual([{ path: 'field:t.tag', value: ['vip'] }])

    await page.fill('#min', '100')
    await page.press('#min', 'Tab')
    await page.fill('#max', '500')
    expect(requests.length).toBe(2)
    await page.click('#elsewhere')
    await settled(4)
    expect(requests[2].updates).toStrictEqual([
      { path: 'field:t.min', value: '100' },
      { path: 'field:t.max', value: '500' },
    ])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('多选下拉点选项文字或行内空白都是勾选，焦点落到可聚焦的祖先时下拉不收起', async () => {
  const option = (id: string) => `<label id="${id}-row" class="kxed-select-check" style="display:block;width:200px"><input id="${id}" type="checkbox" role="option" value="${id}"><span id="${id}-text">${id}</span></label>`
  const body = `
    <main id="lc-p" tabindex="-1" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
      <div class="kxed-picker-root" x-data="kxedPicker()" x-on:click.outside="close()">
        <div id="cycle" class="kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()">结算周期</div>
        <div id="panel" class="kxed-select-dropdown" x-show="open" x-cloak>
          <div class="kxed-select-checklist" data-kxed-commit-on-close="field:t.cycle">${option('weekly')}${option('monthly')}</div>
        </div>
      </div>
      <button id="elsewhere" type="button">别处</button>
    </main>`
  const opened = await openPage(browser, body, {
    head: STYLES,
    files: { '/live': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['post'] }) } },
  })
  try {
    const { page } = opened
    const requests: WireMessage[] = []
    await page.route('**/live', (route) => {
      if (route.request().method() === 'GET') return route.fulfill({ json: { protocol: 1, transport: ['post'] } })
      const payload: WireMessage = route.request().postDataJSON()
      requests.push(payload)
      return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + requests.length, event_id: payload.event_id, returns: [], assets: [], effects: [] } })
    })
    await page.click('#cycle')
    await page.waitForFunction(() => document.activeElement?.id === 'weekly')
    await page.click('#weekly-text')
    await page.click('#monthly-row', { position: { x: 190, y: 5 } })
    expect(await page.evaluate(() => [...document.querySelectorAll<HTMLInputElement>('#panel input')].map((input) => input.checked))).toStrictEqual([true, true])
    expect(await page.isVisible('#panel')).toBe(true)
    expect(requests.length).toBe(0)

    await page.focus('#monthly')
    await page.keyboard.press('Tab')
    await page.locator('[data-livecell-revision="2"]').waitFor()
    expect(requests[0].updates).toStrictEqual([{ path: 'field:t.cycle', value: ['weekly', 'monthly'] }])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('高级搜索弹窗从全透明淡入到不透明', async () => {
  const shown = 'x-show="kxedOpen()" x-cloak x-transition:enter="kxed-filter-modal-enter" x-transition:enter-start="kxed-filter-modal-enter-start" x-transition:leave="kxed-filter-modal-leave" x-transition:leave-end="kxed-filter-modal-leave-end"'
  const body = `
    <div class="kxed-filter-modal-scope" x-data='kxedDrawer({"path":"$drawer.users-advanced-filters","open":false})' x-effect="kxedSync()">
      <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.users-advanced-filters">
      <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">高级搜索</button>
      <div id="backdrop" class="kxed-filter-modal-backdrop" x-on:click="kxedSet(false)" ${shown}></div>
      <div id="modal" class="kxed-filter-modal" tabindex="-1" role="dialog" aria-modal="true" x-ref="kxedDrawerPanel" ${shown}><div class="kxed-filter-modal-body"><input class="kxed-input"></div></div>
    </div>`
  await within(body, async (page) => {
    await page.evaluate(() => {
      const probe = window as ProbeWindow
      probe.__first = {}
      for (const id of ['backdrop', 'modal']) {
        const element = window.element('#' + id)
        // Alpine 在同一帧里挂起点类并解除 display: none，下一帧才撤类，这里读到的就是进场首帧。
        new MutationObserver(() => {
          const style = getComputedStyle(element)
          if (style.display !== 'none') probe.__first[id] ??= style.opacity
        }).observe(element, { attributes: true })
      }
    })
    await page.click('#open')
    await page.waitForFunction(() => ['backdrop', 'modal'].every((id) => getComputedStyle(window.element('#' + id)).opacity === '1' && !window.element('#' + id).className.includes('enter')))
    expect(await page.evaluate(() => (window as ProbeWindow).__first)).toStrictEqual({ backdrop: '0', modal: '0' })
  })
})

it('filter-advanced.css 在桌面端与窄屏及暗色主题下无重叠、无裁切并符合几何约定', async () => {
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
      <div id="bar" class="kxed-bar-filter">
        <div class="kxed-bar-filter-fields">
          <div class="kxed-field"><span class="kxed-label">关键词</span><div class="kxed-input-wrap"><input class="kxed-input" value="test"></div></div>
        </div>
        <div class="kxed-bar-filter-actions">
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
          <div class="kxed-advanced-search">
            <section class="kxed-advanced-search-section">
              <div class="kxed-advanced-search-section-head"><h3 class="kxed-advanced-search-section-title">基本信息</h3></div>
              <div id="grid" class="kxed-advanced-search-grid" style="--kxed-search-columns: 2">
                <div class="kxed-advanced-search-item"><div class="kxed-input-wrap"><input class="kxed-input" value="Alice"></div></div>
                <div class="kxed-advanced-search-item"><div class="kxed-input-wrap"><input class="kxed-input" value="VIP"></div></div>
              </div>
            </section>
          </div>
        </div>
        <div class="kxed-bar-filter-drawer-footer"><button type="button" class="kxed-button kxed-color-primary">应用</button></div>
      </aside>
    </div>`
  await within(
    body,
    async (page) => {
      const desktop = await page.evaluate(() => {
        const drawer = window.element('#drawer').getBoundingClientRect()
        const backdrop = getComputedStyle(window.element('#backdrop'))
        const grid = getComputedStyle(window.element('#grid')).gridTemplateColumns.split(' ')
        const qfFields = new Set([...window.element('#qf-fields').children].map((cell) => Math.round(cell.getBoundingClientRect().left)))
        const qfMain = window.element('.kxed-query-filter-main').getBoundingClientRect()
        const bar = window.element('#bar')
        return {
          drawerWidth: Math.round(drawer.width),
          drawerHeight: Math.round(drawer.height),
          drawerRight: Math.round(drawer.right),
          zIndex: backdrop.zIndex,
          cols: grid.length,
          qfCols: qfFields.size,
          qfMainHeight: Math.round(qfMain.height),
          barOverflow: bar.scrollWidth > bar.clientWidth,
        }
      })
      expect(desktop.drawerWidth).toBe(544)
      expect(desktop.drawerHeight).toBe(800)
      expect(desktop.drawerRight).toBe(1280)
      expect(desktop.zIndex).toBe('1000')
      expect(desktop.cols).toBe(2)
      expect(desktop.qfCols).toBe(3)
      expect(desktop.qfMainHeight <= 72, `折叠的 QueryFilter 高度 ${desktop.qfMainHeight}`).toBeTruthy()
      expect(desktop.barOverflow).toBe(false)

      await page.setViewportSize({ width: 390, height: 844 })
      const narrow = await page.evaluate(() => {
        const drawerEl = window.element('#drawer')
        const drawer = drawerEl.getBoundingClientRect()
        const style = getComputedStyle(drawerEl)
        const gridCols = getComputedStyle(window.element('#grid')).gridTemplateColumns.split(' ')
        const bar = window.element('#bar')
        return {
          drawerWidth: Math.round(drawer.width),
          drawerBottom: Math.round(drawer.bottom),
          maxHeight: style.maxHeight,
          topRadius: parseFloat(style.borderTopLeftRadius),
          cols: gridCols.length,
          barOverflow: bar.scrollWidth > bar.clientWidth,
          drawerOverflow: drawerEl.scrollWidth > drawerEl.clientWidth,
        }
      })
      expect(narrow.drawerWidth).toBe(390)
      expect(narrow.drawerBottom).toBe(844)
      expect(Math.abs(parseFloat(narrow.maxHeight) - 844 * 0.85) < 1).toBeTruthy()
      expect(narrow.topRadius > 0).toBeTruthy()
      expect(narrow.cols).toBe(1)
      expect(narrow.barOverflow).toBe(false)
      expect(narrow.drawerOverflow).toBe(false)
    },
    { viewport: { width: 1280, height: 800 } },
  )
})
