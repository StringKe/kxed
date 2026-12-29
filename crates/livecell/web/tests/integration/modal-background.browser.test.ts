import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

type ProbeWindow = typeof window & { __cancelled: number }

interface Kind {
  width?: number
  server?: boolean
  body: (open: boolean) => string
}

// 弹窗打开时背景不能聚焦、不能点、不能滚动，关闭后原样恢复。标记照服务端渲染的属性写，morph 走 runtime 的补丁入口。
let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const STYLES = ['tokens.css', 'tokens-components.css', 'motion.css', 'livecell.css', 'buttons.css', 'filter-layout.css', 'filter-advanced.css', 'drawer.css', 'actions.css', 'panel.css']
const HEAD = `<style>${STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style><style>:root{--kxed-duration-fast:1ms;--kxed-duration-mid:1ms;--kxed-duration-slow:1ms;--kxed-duration-drawer:1ms}</style>`

// 每种弹窗里都再放一个弹窗，用来核对 Escape 只关最上一层。
const INNER = `
  <button id="first" type="button">first</button>
  <div x-data="kxedDisclosure()">
    <button id="inner-open" type="button" x-ref="trigger" x-on:click="show('first')">inner</button>
    <div id="inner" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open" x-on:keydown.escape.window="escape($event)">
      <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel"><button id="inner-ok" type="button">ok</button></div>
    </div>
  </div>`

const shown = (open: boolean) => `x-show="kxedOpen()"${open ? '' : ' x-cloak'}`
const marked = (open: boolean) => `x-bind:data-kxed-open="kxedOpen()"${open ? ' data-kxed-open="true"' : ''}`
const drawerScope = (open: boolean, media: boolean, content: string) => `
  <div x-data='kxedDrawer({"open":${open},"path":"$drawer.f"${media ? ',"media":"(width < 36rem)"' : ''}})' x-effect="kxedSync()">
    <input type="hidden" value="${open}" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.f">
    <button id="trigger" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">open</button>
    ${content}
  </div>`
const filterPanel = (panel: string, backdrop: string, media: boolean) => (open: boolean) =>
  drawerScope(
    open,
    media,
    `<div id="backdrop" class="${backdrop}" ${shown(open)} x-on:click="kxedSet(false)" x-ref="kxedDrawerBackdrop"></div>
    <div id="panel" class="${panel}" tabindex="-1" role="dialog" aria-modal="true" ${shown(open)} ${marked(open)} x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)" x-on:keydown.tab.window="kxedTrap($event)">${INNER}</div>`,
  )

const KINDS = {
  筛选弹窗: { body: filterPanel('kxed-filter-modal', 'kxed-filter-modal-backdrop', false) },
  筛选抽屉: { body: filterPanel('kxed-bar-filter-drawer', 'kxed-bar-filter-backdrop', false) },
  窄屏查询抽屉: { width: 390, body: filterPanel('kxed-query-filter', 'kxed-query-filter-backdrop', true) },
  抽屉: {
    body: (open: boolean) =>
      drawerScope(
        open,
        false,
        `<div class="kxed-drawer" data-placement="end" ${shown(open)} ${marked(open)}>
          <div id="backdrop" class="kxed-drawer-backdrop" x-on:click="kxedSet(false)"></div>
          <section id="panel" class="kxed-drawer-panel" tabindex="-1" role="dialog" aria-modal="true" x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)" x-on:keydown.tab="kxedTrap($event)">${INNER}</section>
        </div>`,
      ),
  },
  帮助弹窗: {
    body: () => `
      <div class="kxed-page-help" x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
        <button id="trigger" type="button" x-ref="kxedActionTrigger" x-on:click="show('entry')">help</button>
        <div class="kxed-modal" x-show="open" x-bind:data-kxed-open="open" x-cloak x-on:keydown.escape.window="escape($event)">
          <div id="backdrop" class="kxed-modal-backdrop" x-on:click="dismiss()"></div>
          <div id="panel" class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel" x-on:keydown.tab="trap($event)">${INNER}</div>
        </div>
      </div>`,
  },
  // 确认框由服务端渲染：点保存与取消都等一次 morph，所以这里在按钮上直接换区域内容。
  表单确认框: {
    server: true,
    body: (open: boolean) => `
      <button id="trigger" type="button">save</button>
      ${
        open
          ? `<div class="kxed-modal" data-kxed-open="true" data-kxed-form-confirm="true" x-data="kxedFormConfirm()" x-on:keydown.escape.window="escape($event)" x-on:keydown.tab.window="trap($event)">
        <div id="backdrop" class="kxed-modal-backdrop" x-on:click="cancel()"></div>
        <div id="panel" class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1">${INNER}<button id="cancel" type="button" x-ref="formConfirmCancel">cancel</button></div>
      </div>`
          : ''
      }`,
  },
} satisfies Record<string, Kind>

// 触发键所在的作用域外面还有两层，每层都有可操作的内容；#frozen 原本就停用。
const region = (content: string, extra = '') => `
  <div id="lc-b" data-livecell-id="b">
    <header><button id="far" type="button">far</button><button id="frozen" type="button" inert>frozen</button></header>
    <section><button id="near" type="button">near</button>${content}</section>${extra}
  </div>`
const page = (content: string, extra?: string) => `<main data-livecell-page="b">${region(content, extra)}<div style="height:3000px"></div></main>`

const morph = (page: Page, html: string) => page.evaluate((next) => window.kxedHooks.morph('b', window.element('#lc-b'), next), html)

// 逐个试背景按钮：focus() 是否落得上去，去掉遮罩后指针是否命中它。
const usable = (page: Page, ids = ['far', 'near', 'trigger']) =>
  page.evaluate((names) => {
    const active = document.activeElement
    const backdrop = document.getElementById('backdrop')
    if (backdrop) backdrop.style.visibility = 'hidden'
    const found = names.filter((id) => {
      const element = window.element(`#${id}`)
      element.focus()
      const box = element.getBoundingClientRect()
      const hit = document.elementFromPoint(box.x + 2, box.y + box.height / 2) === element
      return document.activeElement === element || hit
    })
    if (backdrop) backdrop.style.visibility = ''
    if (active instanceof HTMLElement) active.focus()
    return found
  }, ids)

const scrolls = (page: Page) => page.evaluate(() => getComputedStyle(document.documentElement).overflowY !== 'hidden')

async function expectLocked(page: Page, name: string) {
  expect(await usable(page), `${name}：背景已锁住`).toStrictEqual([])
  expect(await scrolls(page), `${name}：背景不能滚动`).toBe(false)
}

async function expectReleased(page: Page, name: string) {
  expect(await scrolls(page), `${name}：背景恢复滚动`).toBe(true)
  expect(await usable(page), `${name}：背景恢复可操作`).toStrictEqual(['far', 'near', 'trigger'])
  expect(await page.evaluate(() => [...document.querySelectorAll('[inert]')].map((element) => element.id)), `${name}：只有原本就停用的元素仍是 inert`).toStrictEqual(['frozen'])
}

async function within(body: string, width: number, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: HEAD, viewport: { width, height: 800 } })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

for (const [name, { width = 1280, body, server }] of Object.entries<Kind>(KINDS)) {
  it(`${name}打开后经 morph 仍锁住背景，每次只关最上一层，关闭后焦点回到触发键`, async () => {
    await within(page(body(false)), width, async (view) => {
      const settle = async (open: boolean) => {
        if (server) await morph(view, region(body(open)))
      }
      const open = async () => {
        await view.click('#trigger')
        await settle(true)
        await expectReached(view, '', 'first')
        await expectLocked(view, name)
      }
      const closed = async () => {
        await settle(false)
        await expectReached(view, '', 'trigger')
        if (!server) await expectReached(view, '#panel', false)
        await expectReleased(view, name)
      }
      if (server) {
        // 取消按钮发一次动作，服务端撤掉确认框。
        await view.evaluate(() => {
          const probe = window as ProbeWindow
          probe.__cancelled = 0
          document.addEventListener('click', (event) => {
            if (event.target instanceof Element && event.target.id === 'cancel') probe.__cancelled += 1
          })
        })
      }

      await open()
      await morph(view, region(body(true)))
      await expectReached(view, '', 'first')
      await expectLocked(view, name)

      await view.click('#inner-open')
      await expectReached(view, '', 'inner-ok')
      expect(await usable(view, ['first']), '上层盖住时下层是锁住的').toStrictEqual([])
      await view.keyboard.press('Escape')
      await expectReached(view, '#inner', false)
      await expectReached(view, '', 'inner-open')
      expect(await view.locator('#panel').isVisible(), 'Escape 只关最上一层').toBe(true)
      if (server) expect(await view.evaluate(() => (window as ProbeWindow).__cancelled)).toBe(0)
      await expectLocked(view, name)
      await view.keyboard.press('Escape')
      if (server) expect(await view.evaluate(() => (window as ProbeWindow).__cancelled)).toBe(1)
      await closed()

      await open()
      await view.click('#backdrop', { position: { x: 4, y: 4 } })
      if (server) expect(await view.evaluate(() => (window as ProbeWindow).__cancelled)).toBe(2)
      await closed()
    })
  })
}

it('筛选弹窗打开期间服务端设为 inert 的元素，弹窗关闭后仍是 inert', async () => {
  const { body } = KINDS['筛选弹窗']
  await within(page(body(false), '<button id="late" type="button">late</button>'), 1280, async (view) => {
    await view.click('#trigger')
    await expectReached(view, '', 'first')
    await morph(view, region(body(true), '<button id="late" type="button" inert>late</button><button id="fresh" type="button">fresh</button>'))
    await expectReached(view, '', 'first')
    expect(await usable(view, ['late', 'fresh'])).toStrictEqual([])
    await view.keyboard.press('Escape')
    await expectReached(view, '', 'trigger')
    expect(await usable(view, ['late', 'fresh'])).toStrictEqual(['fresh'])
  })
})

it('查询抽屉只在窄屏视口下锁住背景', async () => {
  const { body } = KINDS['窄屏查询抽屉']
  await within(page(body(false)), 390, async (view) => {
    await view.click('#trigger')
    await expectReached(view, '', 'first')
    await expectLocked(view, '窄屏')
    await view.setViewportSize({ width: 1280, height: 800 })
    await view.waitForFunction(() => !window.element('#near').inert)
    expect(await usable(view, ['far', 'near'])).toStrictEqual(['far', 'near'])
    await view.focus('#inner-open')
    await view.keyboard.press('Tab')
    expect(await view.evaluate(() => window.element('#panel').contains(document.activeElement)), 'Tab 能离开宽屏表单').toBe(false)
    await view.setViewportSize({ width: 390, height: 800 })
    await view.waitForFunction(() => window.element('#near').inert)
    await expectLocked(view, '再次变窄')
  })
})

it('对话框里的浮层关闭时不解锁背景', async () => {
  const popover = `<div id="pop" x-data="kxedDisclosure({trigger: 'popTrigger', panel: 'popPanel'})" x-on:keydown.escape="escape($event)">
    <button id="pop-open" type="button" x-ref="popTrigger" x-on:click="toggle('first')">more</button>
    <div id="pop-panel" class="kxed-overlay-panel" role="dialog" tabindex="-1" x-ref="popPanel" x-show="open" x-cloak><button id="pop-ok" type="button">ok</button></div>
  </div>`
  const body = KINDS['帮助弹窗'].body().replace(INNER, `<button id="first" type="button">first</button>${popover}`)
  await within(page(body), 1280, async (view) => {
    await view.click('#trigger')
    await expectReached(view, '', 'first')
    await view.click('#pop-open')
    await expectReached(view, '', 'pop-ok')
    await view.keyboard.press('Escape')
    await expectReached(view, '#pop-panel', false)
    await expectLocked(view, '浮层关闭后')
    await view.keyboard.press('Escape')
    await expectReached(view, '', 'trigger')
    await expectReleased(view, '帮助弹窗')
  })
})

const PAIRS = {
  动作弹窗: (id: string) => `<div x-data="kxedDisclosure()"><button id="${id}-open" type="button" x-ref="trigger" x-on:click="show('first')">${id}</button>
    <div id="${id}" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open" x-on:keydown.escape.window="escape($event)">
      <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel"><button id="${id}-ok" type="button">ok</button></div>
    </div></div>`,
  筛选弹窗: (id: string) => `<div x-data='kxedDrawer({"open":false,"path":"$drawer.${id}"})' x-effect="kxedSync()"><button id="${id}-open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">${id}</button>
    <div id="${id}" class="kxed-filter-modal" tabindex="-1" role="dialog" aria-modal="true" ${shown(false)} ${marked(false)} x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)"><button id="${id}-ok" type="button">ok</button></div></div>`,
}
for (const [name, modal] of Object.entries(PAIRS)) {
  it(`打开两个${name}时 Escape 只关后打开的那个，与两者在文档里的先后无关`, async () => {
    await within(page(modal('a') + modal('b')), 1280, async (view) => {
      for (const [lower, upper] of [
        ['a', 'b'],
        ['b', 'a'],
      ] as const) {
        await view.click(`#${lower}-open`)
        await expectReached(view, '', `${lower}-ok`)
        // 触发键在背景里点不到，用脚本打开第二个。
        await view.evaluate((id) => window.element(`#${id}`).click(), `${upper}-open`)
        await expectReached(view, '', `${upper}-ok`)
        // 焦点所在的控件被 morph 摘掉后焦点在 body 上，这时每一层都可能认领按键。
        await view.evaluate(() => window.defined(document.activeElement as HTMLElement | null).blur())
        await view.keyboard.press('Escape')
        await expectReached(view, `#${upper}`, false)
        expect(await view.locator(`#${lower}`).isVisible()).toBe(true)
        await view.focus(`#${lower}-ok`)
        await view.keyboard.press('Escape')
        await expectReached(view, `#${lower}`, false)
      }
    })
  })
}

it('窄屏侧栏抽屉打开后锁住后面的页面，点遮罩仍能关闭', async () => {
  const body = `<main data-livecell-page="b"><button id="far" type="button">far</button><button id="frozen" type="button" inert>frozen</button>
    <div id="layout" class="kxed-panel" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-on:keydown.tab.window="trap($event)" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
      <div id="backdrop" class="kxed-panel-backdrop" x-cloak x-show="narrow && sidebar" x-on:click="close()" aria-hidden="true"></div>
      <aside class="kxed-panel-sidebar" x-ref="sidebar"><a id="first" href="#a">a</a></aside>
      <div class="kxed-panel-main" x-bind:inert="narrow && sidebar"><button id="trigger" type="button" x-ref="toggle" x-on:click="toggle()">menu</button><button id="near" type="button">near</button></div>
    </div></main>`
  await within(body, 390, async (view) => {
    await view.waitForFunction(() => window.element('#layout').dataset.kxedSidebarReady === 'true')
    for (const close of [() => view.keyboard.press('Escape'), () => view.click('#backdrop', { position: { x: 380, y: 700 } })]) {
      await view.click('#trigger')
      await expectReached(view, '', 'first')
      await expectLocked(view, '侧栏')
      await close()
      await expectReached(view, '', 'trigger')
      await expectReleased(view, '侧栏')
    }
  })
})
