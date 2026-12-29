import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

type ProbeWindow = typeof window & { __submitted: number; __picked: string[]; __events: [string, string][] }

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')
const STYLES = `<style>[x-cloak]{display:none!important}${asset('tokens.css')}${asset('tokens-components.css')}${asset('motion.css')}${asset('actions.css')}${asset('pickers.css')}${asset('datetime.css')}${asset('select-dropdown.css')}${asset('tree.css')}${asset('panel.css')}</style>`

async function within(body: string, run: (page: Page) => Promise<void>, options: OpenPageOptions = {}) {
  const opened = await openPage(browser, body, { head: STYLES, ...options })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('DatePicker 在进场过渡中、过渡结束后与 requestAnimationFrame 停摆时按 Escape 都能关闭', async () => {
  const days = Array.from({ length: 7 }, (_, i) => `<button id="d${i + 1}" type="button" class="kxed-calendar-day" aria-selected="${i === 2}" tabindex="${i === 2 ? 0 : -1}">${i + 1}</button>`).join('')
  const body = `
    <div id="picker" class="kxed-date-picker" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
      <div class="kxed-input-wrap">
        <button id="date-btn" type="button" class="kxed-input kxed-date-input" x-on:click="toggle()"><span class="kxed-date-input-text" data-kxed-date-text>2026-04-03</span></button>
        <input type="text" hidden data-kxed-carrier value="2026-04-03">
      </div>
      <div id="cal" class="kxed-calendar" data-kxed-calendar-view="day" x-show="open" x-cloak x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave">${days}</div>
    </div>`
  await within(body, async (page) => {
    await page.click('#date-btn')
    await expectReached(page, '', 'd3')
    await page.keyboard.press('Escape')
    await expectReached(page, '#cal', false)
    await expectReached(page, '', 'date-btn')

    await page.click('#date-btn')
    await expectReached(page, '', 'd3')
    await page.waitForTimeout(250)
    await page.keyboard.press('Escape')
    await expectReached(page, '#cal', false)
    await expectReached(page, '', 'date-btn')

    // 模拟窗口被遮挡导致 requestAnimationFrame 停摆，开合与 Escape 依然在超时兜底下完成。
    await page.evaluate(() => {
      window.requestAnimationFrame = () => 0
      window.element('#date-btn').click()
    })
    await page.waitForFunction(() => document.activeElement?.id === 'd3', null, { polling: 20 })
    await page.evaluate(() => {
      window.defined(document.activeElement).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    })
    await page.waitForFunction(() => window.element('#cal').getClientRects().length === 0, null, { polling: 20 })
    await page.waitForFunction(() => document.activeElement?.id === 'date-btn', null, { polling: 20 })
  })
})

it('跨过视口断点、弹窗拆除与页面导航后解除滚动锁', async () => {
  const panelBody = `
    <div id="panel" class="kxed-panel" data-kxed-layout="side" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" x-data="kxedSidebar()" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
      <div class="kxed-panel-backdrop" x-cloak x-show="narrow && sidebar" x-on:click="close()"></div>
      <aside id="kxed-panel-sidebar" class="kxed-panel-sidebar" x-ref="sidebar"><a id="nav-link" href="#x">Item</a></aside>
      <div class="kxed-panel-main"><header class="kxed-panel-topbar"><button id="toggle" type="button" class="kxed-panel-toggle" x-ref="toggle" x-on:click="toggle()">Toggle</button></header></div>
    </div>`
  await within(
    panelBody,
    async (page) => {
      await page.waitForFunction(() => window.element('#panel').dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await page.waitForFunction(() => getComputedStyle(document.documentElement).overflowY === 'hidden')
      await page.waitForFunction(() => window.element('#kxed-panel-sidebar').getBoundingClientRect().left >= -1)
      await page.setViewportSize({ width: 1440, height: 900 })
      await page.waitForFunction(() => getComputedStyle(document.documentElement).overflowY !== 'hidden')
    },
    { viewport: { width: 390, height: 844 } },
  )

  const modalBody = `
    <div id="wrap">
      <div id="modal-scope" x-data="kxedDisclosure({open:true, trigger:'mt', panel:'mp'})">
        <button id="mt" type="button" x-ref="mt">open</button>
        <div id="mp" class="kxed-modal" role="dialog" x-ref="mp" x-show="open" x-bind:data-kxed-open="open"><button type="button" x-on:click="close()">ok</button></div>
      </div>
    </div>`
  await within(modalBody, async (page) => {
    await page.waitForFunction(() => getComputedStyle(document.documentElement).overflowY === 'hidden')
    await page.evaluate(() => {
      window.defined(window.Kxed?.patchDomTree)(window.element('#wrap'), '<div id="wrap"><p>navigated</p></div>')
    })
    await expect(page.waitForFunction(() => getComputedStyle(document.documentElement).overflowY !== 'hidden')).resolves.not.toThrow()
  })
})

it('窄屏下靠右边缘的触发键打开时，.kxed-select-dropdown 与 .kxed-tree-select-panel 对齐 inline-end 且不超出视口', async () => {
  const body = `
    <div style="display:flex;justify-content:flex-end;padding-inline:12px">
      <div id="sel" class="kxed-select-panel kxed-picker-root" style="width:72px" x-data="kxedPicker({search:''})">
        <button id="sel-btn" type="button" class="kxed-select-trigger" x-on:click="toggle()">Filter</button>
        <div id="sel-pop" class="kxed-select-dropdown" style="width:220px" x-show="open" x-cloak><button type="button" class="kxed-select-option">Long option text</button></div>
      </div>
      <div id="tree" class="kxed-picker-root kxed-tree-select" style="width:72px;margin-inline-start:8px" x-data="kxedPicker()">
        <div id="tree-btn" class="kxed-input kxed-tree-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()">Tree</div>
        <div id="tree-pop" class="kxed-tree-select-panel" style="width:220px" x-show="open" x-cloak><div class="kxed-tree"><div role="treeitem" tabindex="0">Branch node</div></div></div>
      </div>
    </div>`
  await within(
    body,
    async (page) => {
      await page.click('#sel-btn')
      await page.waitForFunction(() => window.element('#sel-pop').getAttribute('data-kxed-align') === 'end')
      const selRight = await page.evaluate(() => window.element('#sel-pop').getBoundingClientRect().right <= document.documentElement.clientWidth)
      expect(selRight).toBe(true)

      await page.click('#tree-btn')
      await page.waitForFunction(() => window.element('#tree-pop').getAttribute('data-kxed-align') === 'end')
      const treeRight = await page.evaluate(() => window.element('#tree-pop').getBoundingClientRect().right <= document.documentElement.clientWidth)
      expect(treeRight).toBe(true)
    },
    { viewport: { width: 390, height: 844 } },
  )
})

it('在可搜索下拉的 .kxed-options-search 里按 Enter 时被拦下，不提交外层表单', async () => {
  const body = `
    <form id="outer-form">
      <div class="kxed-select-panel" x-data="kxedPicker({search:''})">
        <button id="open-sel" type="button" class="kxed-select-trigger" x-on:click="show()">Select</button>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <input id="opt-search" type="search" class="kxed-options-search" />
          <button id="opt-hidden" type="button" class="kxed-select-option" style="display:none">Hidden</button>
          <button id="opt-1" type="button" class="kxed-select-option">Alpha</button>
          <button id="opt-2" type="button" class="kxed-select-option">Beta</button>
        </div>
      </div>
    </form>`
  await within(body, async (page) => {
    await page.evaluate(() => {
      const probe = window as ProbeWindow
      probe.__submitted = 0
      probe.__picked = []
      window.element('#outer-form').addEventListener('submit', (e) => {
        e.preventDefault()
        probe.__submitted += 1
      })
      for (const id of ['opt-hidden', 'opt-1', 'opt-2']) {
        window.element(`#${id}`).addEventListener('click', () => probe.__picked.push(id))
      }
    })
    await page.click('#open-sel')
    await page.waitForFunction(() => document.activeElement?.id === 'opt-search')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__submitted)).toBe(0)
    expect(await page.evaluate(() => (window as ProbeWindow).__picked)).toStrictEqual(['opt-1'])

    // Even when no options are visible, Enter in search must not submit outer form
    await page.evaluate(() => {
      window.element('#opt-1').style.display = 'none'
      window.element('#opt-2').style.display = 'none'
    })
    await page.focus('#opt-search')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => (window as ProbeWindow).__submitted)).toBe(0)
  })
})

it('日历里按 PageUp、PageDown 翻月，方向键可跨月移动', async () => {
  const body = `
    <div id="rp" class="kxed-date-picker kxed-range-picker" data-livecell-date-range data-kxed-range-month="2026-04" data-kxed-range-months='["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"]' data-kxed-first-day="1" x-data="kxedPicker()">
      <div class="kxed-input-wrap">
        <button id="rp-open" type="button" class="kxed-input kxed-date-input" x-on:click="toggle()"><span class="kxed-date-input-text kxed-date-range"><span data-kxed-range-text="start">Start</span> to <span data-kxed-range-text="end">End</span></span></button>
        <input type="text" hidden data-kxed-range-part="start" />
        <input type="text" hidden data-kxed-range-part="end" />
      </div>
      <input type="text" hidden data-kxed-carrier />
      <div id="rp-cal" class="kxed-calendar kxed-range-calendar" data-kxed-calendar-view="day" x-show="open" x-cloak>
        <div class="kxed-calendar-header">
          <button id="nav-prev" type="button" class="kxed-calendar-nav" data-kxed-range-nav="-1">Prev</button>
          <span id="rp-title" class="kxed-calendar-title" data-kxed-range-title>Apr 2026</span>
          <button id="nav-next" type="button" class="kxed-calendar-nav" data-kxed-range-nav="1">Next</button>
        </div>
        <table class="kxed-calendar-grid"><tbody data-kxed-range-body></tbody></table>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.click('#rp-open')
    // Populate April 2026 cells via next then prev
    await page.click('#nav-next')
    await page.click('#nav-prev')
    await page.waitForFunction(() => document.querySelector('button[data-kxed-range-date="2026-04-30"]') !== null)

    // ArrowRight on last day of April crosses into May 1
    await page.focus('button[data-kxed-range-date="2026-04-30"]')
    await page.keyboard.press('ArrowRight')
    expect(await page.textContent('#rp-title')).toBe('May 2026')
    expect(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date'))).toBe('2026-05-01')

    // ArrowLeft on May 1 crosses back to April 30
    await page.keyboard.press('ArrowLeft')
    expect(await page.textContent('#rp-title')).toBe('Apr 2026')
    expect(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date'))).toBe('2026-04-30')

    // PageDown jumps to May preserving day index (clamped)
    await page.keyboard.press('PageDown')
    expect(await page.textContent('#rp-title')).toBe('May 2026')
    expect(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date'))).toBe('2026-05-30')

    // PageUp jumps back to April
    await page.keyboard.press('PageUp')
    expect(await page.textContent('#rp-title')).toBe('Apr 2026')
    expect(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date'))).toBe('2026-04-30')
  })
})

it('窄屏侧栏抽屉接入 modalStack：Escape 先关嵌套弹窗，再关侧栏', async () => {
  const body = `
    <div id="panel" class="kxed-panel" data-kxed-layout="side" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
      <div class="kxed-panel-backdrop" x-cloak x-show="narrow && sidebar" x-on:click="close()"></div>
      <aside id="kxed-panel-sidebar" class="kxed-panel-sidebar" x-ref="sidebar">
        <a id="nav-link" href="#x">Item</a>
        <div id="nested-modal" x-data="kxedDisclosure({open:false, trigger:'open-modal', panel:'modal-panel'})" x-on:keydown.escape.window="escape($event)">
          <button id="open-modal" type="button" x-ref="open-modal" x-on:click="open = true">Open Modal</button>
          <div id="modal-panel" class="kxed-modal" role="dialog" aria-modal="true" x-ref="modal-panel" x-show="open" x-cloak>
            <button id="modal-ok" type="button" x-on:click="close()">OK</button>
          </div>
        </div>
      </aside>
      <div class="kxed-panel-main"><header class="kxed-panel-topbar"><button id="toggle" type="button" class="kxed-panel-toggle" x-ref="toggle" x-on:click="toggle()">Toggle</button></header></div>
    </div>`
  await within(
    body,
    async (page) => {
      await page.waitForFunction(() => window.element('#panel').dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await page.waitForFunction(() => window.element('#panel').dataset.kxedDrawer === 'open')

      // Open nested modal from inside narrow sidebar
      await page.click('#open-modal')
      await page.waitForFunction(() => window.element('#modal-panel').getClientRects().length > 0)

      // First Escape closes only the nested modal, sidebar remains open
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => window.element('#modal-panel').getClientRects().length === 0)
      expect(await page.evaluate(() => window.element('#panel').dataset.kxedDrawer)).toBe('open')

      // Second Escape closes the sidebar drawer
      await page.focus('#nav-link')
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => window.element('#panel').dataset.kxedDrawer === 'closed')
    },
    { viewport: { width: 390, height: 844 } },
  )
})

it('外部用 Alpine $set() 改值时，单选与多选的自定义 Select 都更新触发键文字与选项的 aria-selected', async () => {
  const body = `
    <div id="lc-page" data-livecell-page="page-1" data-livecell-detached>
      <button id="set-admin" type="button" x-data x-on:click="$set('role', 'admin')">Set Admin</button>
      <button id="clear-role" type="button" x-data x-on:click="$set('role', '')">Clear Role</button>
      <button id="set-tags" type="button" x-data x-on:click="$set('tags', ['b', 'c'])">Set Tags</button>
      <button id="set-all" type="button" x-data x-on:click="$set('tags', ['a', 'b', 'c'])">Set All</button>
      <button id="clear-tags" type="button" x-data x-on:click="$set('tags', [])">Clear Tags</button>

      <div id="single-sel" class="kxed-select-panel kxed-picker-root" x-data="kxedPicker()">
        <input id="role-hidden" type="hidden" data-livecell-bind="field:role" value="member" />
        <div class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()">
          <span id="role-label" data-livecell-selected-label="role">Member</span>
        </div>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <button id="role-empty" type="button" class="kxed-select-option kxed-select-option-empty" role="option" data-kxed-value="" data-livecell-label="Choose role" aria-selected="false">Choose role</button>
          <button id="role-member" type="button" class="kxed-select-option" role="option" data-kxed-value="member" data-livecell-label="Member" aria-selected="true">Member</button>
          <button id="role-admin" type="button" class="kxed-select-option" role="option" data-kxed-value="admin" data-livecell-label="Administrator" aria-selected="false">Administrator</button>
        </div>
      </div>

      <div id="multi-sel" class="kxed-select-panel kxed-picker-root" x-data="kxedPicker()">
        <input id="tags-hidden" type="hidden" data-livecell-bind="field:tags" data-livecell-value="array" value="a" />
        <div class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()">
          <span id="tags-label" class="kxed-select-trigger-text">Alpha</span>
        </div>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <button id="tag-a" type="button" class="kxed-select-option" role="option" data-kxed-value="a" data-livecell-label="Alpha" aria-selected="true">Alpha</button>
          <button id="tag-b" type="button" class="kxed-select-option" role="option" data-kxed-value="b" data-livecell-label="Beta" aria-selected="false">Beta</button>
          <button id="tag-c" type="button" class="kxed-select-option" role="option" data-kxed-value="c" data-livecell-label="Charlie" aria-selected="false">Charlie</button>
        </div>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.click('#set-admin')
    expect(await page.textContent('#role-label')).toBe('Administrator')
    expect(await page.getAttribute('#role-admin', 'aria-selected')).toBe('true')
    expect(await page.getAttribute('#role-member', 'aria-selected')).toBe('false')
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#role-hidden').value)).toBe('admin')

    await page.click('#clear-role')
    expect(await page.textContent('#role-label')).toBe('Choose role')
    expect(await page.getAttribute('#role-admin', 'aria-selected')).toBe('false')
    expect(await page.getAttribute('#role-empty', 'aria-selected')).toBe('true')

    const labels: Record<string, string> = { a: 'Alpha', b: 'Beta', c: 'Charlie' }
    const steps: [string, string[]][] = [
      ['set-tags', ['b', 'c']],
      ['clear-tags', []],
      ['set-all', ['a', 'b', 'c']],
      ['set-tags', ['b', 'c']],
    ]
    for (const [action, tags] of steps) {
      await page.click('#' + action)
      expect(await page.textContent('#tags-label')).toBe(tags.map((key) => labels[key]).join(', '))
      for (const key of Object.keys(labels)) expect(await page.getAttribute('#tag-' + key, 'aria-selected')).toBe(String(tags.includes(key)))
    }
  })
})

it('Select::multiple 的标签胶囊支持点移除键与按 Backspace 移除，并与 $set() 保持同步', async () => {
  const body = `
    <div id="lc-page" data-livecell-page="page-2" data-livecell-detached>
      <button id="set-labels" type="button" x-data x-on:click="$set('labels', ['gamma', 'alpha'])">Set Labels</button>
      <div id="tag-sel" class="kxed-select-panel kxed-picker-root" data-kxed-placeholder="Pick labels" x-data="kxedPicker()">
        <input id="labels-hidden" type="hidden" data-livecell-bind="field:labels" data-livecell-value="array" value="alpha,beta" />
        <div id="tag-trigger" class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()">
          <span class="kxed-select-tags">
            <span class="kxed-tag" data-kxed-select-tag="alpha">Alpha<button id="rm-alpha" type="button" class="kxed-tag-close" data-kxed-select-remove-tag="alpha" aria-label="Remove Alpha">×</button></span>
            <span class="kxed-tag" data-kxed-select-tag="beta">Beta<button id="rm-beta" type="button" class="kxed-tag-close" data-kxed-select-remove-tag="beta" aria-label="Remove Beta">×</button></span>
          </span>
        </div>
        <div id="tag-pop" class="kxed-select-dropdown" x-show="open" x-cloak>
          <button id="lbl-alpha" type="button" class="kxed-select-option" role="option" data-kxed-value="alpha" data-livecell-label="Alpha" aria-selected="true">Alpha</button>
          <button id="lbl-beta" type="button" class="kxed-select-option" role="option" data-kxed-value="beta" data-livecell-label="Beta" aria-selected="true">Beta</button>
          <button id="lbl-gamma" type="button" class="kxed-select-option" role="option" data-kxed-value="gamma" data-livecell-label="Gamma" aria-selected="false">Gamma</button>
        </div>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.evaluate(() => {
      const probe = window as ProbeWindow
      probe.__events = []
      const input = window.element<HTMLInputElement>('#labels-hidden')
      input.addEventListener('input', () => probe.__events.push(['input', input.value]))
      input.addEventListener('change', () => probe.__events.push(['change', input.value]))
    })

    // Clicking tag close removes single value, dispatches input/change, and does not open dropdown
    await page.click('#rm-alpha')
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#labels-hidden').value)).toBe('beta')
    expect(await page.evaluate(() => (window as ProbeWindow).__events)).toStrictEqual([
      ['input', 'beta'],
      ['change', 'beta'],
    ])
    expect(await page.getAttribute('#lbl-alpha', 'aria-selected')).toBe('false')
    expect(await page.getAttribute('#lbl-beta', 'aria-selected')).toBe('true')
    expect(await page.evaluate(() => window.element('#tag-pop').getClientRects().length)).toBe(0)

    // Pressing Backspace on trigger removes last remaining tag and restores placeholder
    await page.focus('#tag-trigger')
    await page.keyboard.press('Backspace')
    expect(await page.evaluate(() => window.element<HTMLInputElement>('#labels-hidden').value)).toBe('')
    expect(await page.getAttribute('#lbl-beta', 'aria-selected')).toBe('false')
    expect(await page.evaluate(() => document.querySelector('#tag-sel .kxed-tree-select-placeholder')?.textContent)).toBe('Pick labels')

    // External $set() re-populates tag capsules and option aria-selected cleanly
    await page.click('#set-labels')
    expect(await page.evaluate(() => Array.from(document.querySelectorAll<HTMLElement>('#tag-sel [data-kxed-select-remove-tag]')).map((el) => el.dataset.kxedSelectRemoveTag))).toStrictEqual(['gamma', 'alpha'])
    // 重建的移除键与服务端渲染的同一结构：关闭键 class、透明变体，照 Mantine Pill 不进 Tab 序。
    expect(await page.evaluate(() => Array.from(document.querySelectorAll<HTMLElement>('#tag-sel [data-kxed-select-remove-tag]')).map((el) => [el.className, el.dataset.variant, el.tabIndex, el.getAttribute('aria-hidden'), Boolean(el.querySelector('.kxed-close-icon > svg'))]))).toStrictEqual([
      ['kxed-close-button kxed-tag-close', 'transparent', -1, 'true', true],
      ['kxed-close-button kxed-tag-close', 'transparent', -1, 'true', true],
    ])
    expect(await page.getAttribute('#lbl-gamma', 'aria-selected')).toBe('true')
    expect(await page.getAttribute('#lbl-alpha', 'aria-selected')).toBe('true')
    expect(await page.getAttribute('#lbl-beta', 'aria-selected')).toBe('false')
  })
})

it('多选筛选打开时聚焦已选项，方向键只移动焦点，空格只切换当前复选框', async () => {
  const options = ['Alpha', 'Beta', 'Gamma'].map((label, i) => `<label class="kxed-select-check"><input id="option${i}" type="checkbox" role="option" value="${i}" ${i === 1 ? 'checked' : ''}>${label}</label>`).join('')
  const body = `
    <div class="kxed-picker-root" x-data="kxedPicker()" x-on:keydown.escape="escape($event)">
      <div id="trigger" class="kxed-select-trigger" role="combobox" tabindex="0" aria-label="Status"
        aria-controls="statuses" aria-haspopup="listbox" x-bind:aria-expanded="open" x-on:keydown.arrow-down.prevent="show()">Beta</div>
      <div id="statuses" class="kxed-select-dropdown" role="listbox" aria-multiselectable="true" aria-label="Status" x-show="open" x-cloak>${options}</div>
    </div>`
  await within(body, async (page) => {
    await page.focus('#trigger')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'option1')
    const moves: [string, number][] = [
      ['ArrowDown', 2],
      ['ArrowDown', 0],
      ['ArrowUp', 2],
      ['Home', 0],
      ['End', 2],
    ]
    for (const [key, index] of moves) {
      await page.keyboard.press(key)
      await expectReached(page, '', `option${index}`)
    }
    await page.keyboard.press('Space')
    expect(await page.evaluate(() => Array.from(document.querySelectorAll<HTMLInputElement>('#statuses :checked'), (item) => item.value))).toStrictEqual(['1', '2'])
    await page.keyboard.press('Escape')
    await expectReached(page, '#statuses', false)
    await expectReached(page, '', 'trigger')
  })
})
