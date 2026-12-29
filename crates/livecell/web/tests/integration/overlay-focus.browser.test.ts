import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

// 窄屏筛选抽屉、高级筛选弹窗、主导航侧栏抽屉与顶栏下拉的焦点与 Escape 合同，标记照服务端渲染的属性写。
const css = (...names: string[]) => `<style>[x-cloak]{display:none!important}${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>, options?: OpenPageOptions) {
  const opened = await openPage(browser, body, options)
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const expectFocused = (page: Page, id: string) => expectReached(page, '', id)
const expectShown = (page: Page, selector: string, visible: boolean) => expectReached(page, selector, visible)
const press = (page: Page, key: string) => page.keyboard.press(key)
const loseFocus = (page: Page) => page.evaluate(() => window.defined(document.activeElement as HTMLElement | null).blur())
const open = (page: Page, path: string) => page.evaluate((name) => window.$kxed.fields.get(name), path)

const SHEET = `
  <button id="before" type="button">before</button>
  <div id="scope" class="kxed-query-filter-scope" x-data="kxedDrawer({path:'$drawer.qf', open:false, live:false, media:'(width < 36rem)'})" x-effect="kxedSync()">
    <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.qf">
    <button id="trigger" type="button" class="kxed-button kxed-query-filter-trigger" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)" x-bind:aria-expanded="kxedOpen() ? 'true' : 'false'">filter</button>
    <div id="backdrop" class="kxed-query-filter-backdrop" x-show="kxedOpen()" x-cloak x-on:click="kxedSet(false)"></div>
    <div id="sheet" class="kxed-query-filter" role="search" tabindex="-1" x-show="kxedOpen()" x-cloak x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)" x-on:keydown.tab.window="kxedTrap($event)">
      <div class="kxed-query-filter-head"><span>filter</span><button id="close" type="button" class="kxed-close-button" x-on:click="kxedSet(false)">x</button></div>
      <div class="kxed-query-filter-main">
        <div class="kxed-query-filter-fields"><div class="kxed-query-filter-cell"><input id="kw" class="kxed-input"></div></div>
        <div class="kxed-query-filter-actions"><button id="submit" type="button" class="kxed-button">go</button></div>
      </div>
    </div>
  </div>
  <button id="after" type="button">after</button>`
const SHEET_CSS = css('tokens.css', 'tokens-components.css', 'motion.css', 'buttons.css', 'filter-layout.css')

it('窄屏筛选抽屉打开后聚焦首个输入框并把 Tab 留在里面，焦点丢失后 Escape 仍能关闭，关闭后焦点回到触发键', async () => {
  await within(
    SHEET,
    async (page) => {
      await page.click('#trigger')
      await expectFocused(page, 'kw')
      expect(await page.getAttribute('#trigger', 'aria-expanded')).toBe('true')
      const order = ['close', 'kw', 'submit']
      let current = order.indexOf('kw')
      for (let i = 0; i < 15; i++) {
        const backwards = i % 5 >= 3
        await press(page, backwards ? 'Shift+Tab' : 'Tab')
        current = (current + (backwards ? -1 : 1) + order.length) % order.length
        await expectFocused(page, order[current])
      }

      await press(page, 'Escape')
      await expectShown(page, '#sheet', false)
      await expectFocused(page, 'trigger')
      expect(await page.getAttribute('#trigger', 'aria-expanded')).toBe('false')

      await page.click('#trigger')
      await expectFocused(page, 'kw')
      await loseFocus(page)
      await press(page, 'Tab')
      await expectFocused(page, 'close')
      await loseFocus(page)
      await press(page, 'Escape')
      await expectShown(page, '#sheet', false)
      await expectFocused(page, 'trigger')
    },
    { head: SHEET_CSS, viewport: { width: 390, height: 844 } },
  )
})

it('宽屏下筛选表单仍是普通表单：不拦截 Escape 与 Tab', async () => {
  await within(
    SHEET,
    async (page) => {
      await page.evaluate(() => window.$kxed.fields.set('$drawer.qf', true))
      await page.focus('#submit')
      await press(page, 'Tab')
      await expectFocused(page, 'after')
      await press(page, 'Escape')
      expect(await open(page, '$drawer.qf')).toBe(true)
    },
    { head: SHEET_CSS, viewport: { width: 1280, height: 800 } },
  )
})

const MODAL = `
  <button id="before" type="button">before</button>
  <div id="scope" x-data="kxedDrawer({path:'$drawer.adv', open:false, live:false})" x-effect="kxedSync()">
    <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.adv">
    <button id="trigger" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)" x-bind:aria-expanded="kxedOpen() ? 'true' : 'false'">advanced</button>
    <div id="panel" role="dialog" aria-modal="true" tabindex="-1" x-show="kxedOpen()" x-cloak x-ref="kxedDrawerPanel" data-kxed-filter-form x-on:keydown.escape.window="kxedEscape($event)" x-on:keydown.tab.window="kxedTrap($event)">
      <button id="close" type="button" class="kxed-close-button" x-on:click="kxedSet(false)">x</button>
      <div class="kxed-advanced-search" data-livecell-key="advanced-search:t">
        <div class="kxed-advanced-search-grid">
          <div class="kxed-advanced-search-item"><input id="v0"></div>
          <div class="kxed-advanced-search-item"><input id="v1"></div>
        </div>
        <div class="kxed-tabs" data-livecell-tabs="" x-data="kxedTabs({active: 0})">
          <div role="tablist" class="kxed-tabs-list">
            <button id="tab0" type="button" role="tab" x-bind:aria-selected="active === 0 ? 'true' : 'false'" x-on:click="activate(0)">基本</button>
            <button id="tab1" type="button" role="tab" x-bind:aria-selected="active === 1 ? 'true' : 'false'" x-on:click="activate(1)">财务</button>
          </div>
          <div role="tabpanel" x-show="active === 0"><input id="tab-input-0"></div>
          <div role="tabpanel" x-show="active === 1" x-cloak><input id="tab-input-1"></div>
        </div>
        <div class="kxed-filter-modal-footer"><button id="submit" type="button" data-kxed-filter-submit>搜索</button></div>
      </div>
    </div>
  </div>
  <button id="after" type="button">after</button>`

it('高级搜索弹窗把 Tab 留在里面，切换客户端页签保留草稿，焦点在 body 上时 Escape 仍能关闭', async () => {
  await within(MODAL, async (page) => {
    await page.click('#trigger')
    await expectFocused(page, 'v0')
    await press(page, 'Shift+Tab')
    await expectFocused(page, 'close')
    await press(page, 'Shift+Tab')
    await expectFocused(page, 'submit')
    await press(page, 'Tab')
    await expectFocused(page, 'close')

    // 切换表单内页签时不丢失已有草稿输入。
    await page.fill('#tab-input-0', 'alice')
    await page.click('#tab1')
    await page.fill('#tab-input-1', '500')
    await page.click('#tab0')
    expect(await page.inputValue('#tab-input-0')).toBe('alice')
    await page.click('#tab1')
    expect(await page.inputValue('#tab-input-1')).toBe('500')

    await loseFocus(page)
    await press(page, 'Tab')
    await expectFocused(page, 'close')
    await loseFocus(page)
    await press(page, 'Escape')
    await expectShown(page, '#panel', false)
    await expectFocused(page, 'trigger')
    expect(await page.getAttribute('#trigger', 'aria-expanded')).toBe('false')
  })
})

it('打开对话框时跳过首个控件前的帮助标记，Tab 仍能到达它', async () => {
  const body = MODAL.replace('<input id="v0">', '<button id="help" type="button" class="kxed-field-tooltip">?</button><input id="v0">')
  await within(body, async (page) => {
    await page.click('#trigger')
    await expectFocused(page, 'v0')
    await press(page, 'Shift+Tab')
    await expectFocused(page, 'help')
  })
})

const SIDEBAR = `
  <div id="layout" class="kxed-panel" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-on:keydown.tab.window="trap($event)" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
    <button id="toggle" type="button" x-ref="toggle" x-on:click="toggle()">menu</button>
    <aside id="kxed-panel-sidebar" class="kxed-panel-sidebar" x-ref="sidebar" x-on:click="closeOnLink($event)">
      <button id="desktop-only" type="button" style="display:none">fold</button>
      <p id="note">note</p>
      <a id="first" href="#a">a</a><a id="last" href="#b">b</a>
    </aside>
  </div>`

it('窄屏侧栏抽屉打开后聚焦首个可见控件，焦点掉到 body 后 Escape 与 Tab 仍然有效', async () => {
  await within(
    SIDEBAR,
    async (page) => {
      await page.waitForFunction(() => window.element('#layout').dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await expectFocused(page, 'first')
      await page.click('#note')
      await expectFocused(page, '')
      await press(page, 'Tab')
      await expectFocused(page, 'first')
      await page.click('#note')
      await press(page, 'Escape')
      await expectFocused(page, 'toggle')
      expect(await page.getAttribute('#layout', 'data-kxed-drawer')).toBe('closed')
    },
    { head: css('tokens.css', 'tokens-components.css', 'panel.css'), viewport: { width: 375, height: 700 } },
  )
})

const TOPBAR = `
  <div class="kxed-fly">
    <div id="switcher" class="kxed-fly-app-switcher" data-kxed-switcher-mode="panel" x-data="kxedAppSwitcher()" x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
      <button id="sw-trigger" type="button" x-ref="trigger" x-on:click="toggle()">apps</button>
      <div id="sw-panel" class="kxed-fly-app-switcher-panel" role="dialog" tabindex="-1" x-ref="panel" x-show="open" x-cloak x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave">
        <a id="app" class="kxed-fly-app-item" href="/hub" data-kxed-app-item="">Hub</a>
      </div>
    </div>
    <div id="menu" class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger:'kxedMenuTrigger', panel:'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
      <button id="menu-trigger" type="button" x-ref="kxedMenuTrigger" x-on:click="toggle()">user</button>
      <div id="menu-panel" class="kxed-menu-panel" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave">
        <button role="menuitem" type="button" class="kxed-menu-item">item</button>
      </div>
    </div>
  </div>`

// 点击与读数放在同一个 evaluate 里：离场过渡有 1 秒，被顶掉的面板若没有立即隐藏，此刻仍有布局盒。
const clickThenRects = (page: Page, clicked: string, other: string) =>
  page.evaluate(
    async ([button, panel]) => {
      window.element(`#${button}`).click()
      await new Promise((resolve) => setTimeout(resolve, 0))
      return window.element(`#${panel}`).getClientRects().length
    },
    [clicked, other] as const,
  )

it('打开一个顶栏下拉时另一个（应用切换器或用户菜单）立即隐藏，两者的离场时长相同', async () => {
  const slow = '<style>:root{--kxed-duration-fast:1s;--kxed-duration-mid:2s}</style>'
  await within(
    TOPBAR,
    async (page) => {
      await page.click('#sw-trigger')
      await expectShown(page, '#sw-panel', true)
      expect(await clickThenRects(page, 'menu-trigger', 'sw-panel')).toBe(0)
      await expectShown(page, '#menu-panel', true)
      expect(await clickThenRects(page, 'sw-trigger', 'menu-panel')).toBe(0)
      await expectShown(page, '#sw-panel', true)

      const leave = await page.evaluate(async () => {
        const durations = []
        for (const [button, panel] of [
          ['sw-trigger', 'sw-panel'],
          ['menu-trigger', 'menu-panel'],
        ]) {
          if (!window.element(`#${panel}`).getClientRects().length) window.element(`#${button}`).click()
          await new Promise((resolve) => setTimeout(resolve, 50))
          window.element(`#${button}`).click()
          await new Promise((resolve) => setTimeout(resolve, 0))
          durations.push(
            window
              .element(`#${panel}`)
              .getAnimations()
              .map((animation) => window.defined(animation.effect).getTiming().duration),
          )
        }
        return durations
      })
      expect(leave[0]).toStrictEqual(leave[1])
      expect(leave[0].length > 0 && Number(leave[0][0]) > 0).toBeTruthy()
    },
    { head: css('tokens.css', 'tokens-components.css', 'motion.css', 'menu.css', 'app-switcher.css') + slow },
  )
})
