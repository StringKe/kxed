import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from '#tests/real-browser'

// 弹窗打开时背景不能聚焦、不能点、不能滚动，关闭后原样恢复。标记照服务端渲染的属性写，morph 走 runtime 的补丁入口。
let browser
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

const shown = (open) => `x-show="kxedOpen()"${open ? '' : ' x-cloak'}`
const marked = (open) => `x-bind:data-kxed-open="kxedOpen()"${open ? ' data-kxed-open="true"' : ''}`
const drawerScope = (open, media, content) => `
  <div x-data='kxedDrawer({"open":${open},"path":"$drawer.f"${media ? ',"media":"(width < 36rem)"' : ''}})' x-effect="kxedSync()">
    <input type="hidden" value="${open}" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.f">
    <button id="trigger" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">open</button>
    ${content}
  </div>`
const filterPanel = (panel, backdrop, media) => (open) =>
  drawerScope(
    open,
    media,
    `<div id="backdrop" class="${backdrop}" ${shown(open)} x-on:click="kxedSet(false)" x-ref="kxedDrawerBackdrop"></div>
    <div id="panel" class="${panel}" tabindex="-1" role="dialog" aria-modal="true" ${shown(open)} ${marked(open)} x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)" x-on:keydown.tab.window="kxedTrap($event)">${INNER}</div>`,
  )

const KINDS = {
  'filter modal': { body: filterPanel('kxed-filter-modal', 'kxed-filter-modal-backdrop', false) },
  'filter drawer': { body: filterPanel('kxed-bar-filter-drawer', 'kxed-bar-filter-backdrop', false) },
  'narrow query sheet': { width: 390, body: filterPanel('kxed-query-filter', 'kxed-query-filter-backdrop', true) },
  drawer: {
    body: (open) =>
      drawerScope(
        open,
        false,
        `<div class="kxed-drawer" data-placement="end" ${shown(open)} ${marked(open)}>
          <div id="backdrop" class="kxed-drawer-backdrop" x-on:click="kxedSet(false)"></div>
          <section id="panel" class="kxed-drawer-panel" tabindex="-1" role="dialog" aria-modal="true" x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)" x-on:keydown.tab="kxedTrap($event)">${INNER}</section>
        </div>`,
      ),
  },
  'help modal': {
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
  'form confirm': {
    server: true,
    body: (open) => `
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
}

// 触发键所在的作用域外面还有两层，每层都有可操作的内容；#frozen 原本就停用。
const region = (content, extra = '') => `
  <div id="lc-b" data-livecell-id="b">
    <header><button id="far" type="button">far</button><button id="frozen" type="button" inert>frozen</button></header>
    <section><button id="near" type="button">near</button>${content}</section>${extra}
  </div>`
const page = (content, extra) => `<main data-livecell-page="b">${region(content, extra)}<div style="height:3000px"></div></main>`

const morph = (page, html) => page.evaluate((next) => window.kxedHooks.morph('b', document.getElementById('lc-b'), next), html)

// 逐个试背景按钮：focus() 是否落得上去，去掉遮罩后指针是否命中它。
const usable = (page, ids = ['far', 'near', 'trigger']) =>
  page.evaluate((names) => {
    const active = document.activeElement
    const backdrop = document.getElementById('backdrop')
    if (backdrop) backdrop.style.visibility = 'hidden'
    const found = names.filter((id) => {
      const element = document.getElementById(id)
      element.focus()
      const box = element.getBoundingClientRect()
      const hit = document.elementFromPoint(box.x + 2, box.y + box.height / 2) === element
      return document.activeElement === element || hit
    })
    if (backdrop) backdrop.style.visibility = ''
    active?.focus()
    return found
  }, ids)

const scrolls = (page) => page.evaluate(() => getComputedStyle(document.documentElement).overflowY !== 'hidden')

async function locks(page, name) {
  assert.deepEqual(await usable(page), [], `${name}: background is locked`)
  assert.equal(await scrolls(page), false, `${name}: background does not scroll`)
}

async function released(page, name) {
  assert.equal(await scrolls(page), true, `${name}: background scrolls again`)
  assert.deepEqual(await usable(page), ['far', 'near', 'trigger'], `${name}: background works again`)
  assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('[inert]')].map((element) => element.id)), ['frozen'], `${name}: only the element that was inert before stays inert`)
}

async function within(body, width, run) {
  const opened = await openPage(browser, body, { head: HEAD, viewport: { width, height: 800 } })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

for (const [name, { width = 1280, body, server }] of Object.entries(KINDS)) {
  test(`${name} locks the background through a morph, closes one layer at a time and returns focus`, async () => {
    await within(page(body(false)), width, async (view) => {
      const settle = async (open) => {
        if (server) await morph(view, region(body(open)))
      }
      const open = async () => {
        await view.click('#trigger')
        await settle(true)
        await reaches(view, '', 'first')
        await locks(view, name)
      }
      const closed = async () => {
        await settle(false)
        await reaches(view, '', 'trigger')
        if (!server) await reaches(view, '#panel', false)
        await released(view, name)
      }
      if (server) {
        // 取消按钮发一次动作，服务端撤掉确认框。
        await view.evaluate(() => {
          window.__cancelled = 0
          document.addEventListener('click', (event) => {
            if (event.target.id === 'cancel') window.__cancelled += 1
          })
        })
      }

      await open()
      await morph(view, region(body(true)))
      await reaches(view, '', 'first')
      await locks(view, name)

      await view.click('#inner-open')
      await reaches(view, '', 'inner-ok')
      assert.deepEqual(await usable(view, ['first']), [], 'the lower layer is locked while another one covers it')
      await view.keyboard.press('Escape')
      await reaches(view, '#inner', false)
      await reaches(view, '', 'inner-open')
      assert.equal(await view.locator('#panel').isVisible(), true, 'Escape closes only the top layer')
      if (server) assert.equal(await view.evaluate(() => window.__cancelled), 0)
      await locks(view, name)
      await view.keyboard.press('Escape')
      if (server) assert.equal(await view.evaluate(() => window.__cancelled), 1)
      await closed()

      await open()
      await view.click('#backdrop', { position: { x: 4, y: 4 } })
      if (server) assert.equal(await view.evaluate(() => window.__cancelled), 2)
      await closed()
    })
  })
}

test('an element the server makes inert while a filter modal is open stays inert after it closes', async () => {
  const { body } = KINDS['filter modal']
  await within(page(body(false), '<button id="late" type="button">late</button>'), 1280, async (view) => {
    await view.click('#trigger')
    await reaches(view, '', 'first')
    await morph(view, region(body(true), '<button id="late" type="button" inert>late</button><button id="fresh" type="button">fresh</button>'))
    await reaches(view, '', 'first')
    assert.deepEqual(await usable(view, ['late', 'fresh']), [])
    await view.keyboard.press('Escape')
    await reaches(view, '', 'trigger')
    assert.deepEqual(await usable(view, ['late', 'fresh']), ['fresh'])
  })
})

test('the query sheet locks the background only while the viewport is narrow', async () => {
  const { body } = KINDS['narrow query sheet']
  await within(page(body(false)), 390, async (view) => {
    await view.click('#trigger')
    await reaches(view, '', 'first')
    await locks(view, 'narrow')
    await view.setViewportSize({ width: 1280, height: 800 })
    await view.waitForFunction(() => !document.getElementById('near').inert)
    assert.deepEqual(await usable(view, ['far', 'near']), ['far', 'near'])
    await view.focus('#inner-open')
    await view.keyboard.press('Tab')
    assert.equal(await view.evaluate(() => document.getElementById('panel').contains(document.activeElement)), false, 'Tab leaves the wide form')
    await view.setViewportSize({ width: 390, height: 800 })
    await view.waitForFunction(() => document.getElementById('near').inert)
    await locks(view, 'narrow again')
  })
})

test('a popover inside a dialog does not unlock the background when it closes', async () => {
  const popover = `<div id="pop" x-data="kxedDisclosure({trigger: 'popTrigger', panel: 'popPanel'})" x-on:keydown.escape="escape($event)">
    <button id="pop-open" type="button" x-ref="popTrigger" x-on:click="toggle('first')">more</button>
    <div id="pop-panel" class="kxed-overlay-panel" role="dialog" tabindex="-1" x-ref="popPanel" x-show="open" x-cloak><button id="pop-ok" type="button">ok</button></div>
  </div>`
  const body = KINDS['help modal'].body().replace(INNER, `<button id="first" type="button">first</button>${popover}`)
  await within(page(body), 1280, async (view) => {
    await view.click('#trigger')
    await reaches(view, '', 'first')
    await view.click('#pop-open')
    await reaches(view, '', 'pop-ok')
    await view.keyboard.press('Escape')
    await reaches(view, '#pop-panel', false)
    await locks(view, 'after the popover')
    await view.keyboard.press('Escape')
    await reaches(view, '', 'trigger')
    await released(view, 'help modal')
  })
})

const PAIRS = {
  'action modals': (id) => `<div x-data="kxedDisclosure()"><button id="${id}-open" type="button" x-ref="trigger" x-on:click="show('first')">${id}</button>
    <div id="${id}" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open" x-on:keydown.escape.window="escape($event)">
      <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel"><button id="${id}-ok" type="button">ok</button></div>
    </div></div>`,
  'filter modals': (id) => `<div x-data='kxedDrawer({"open":false,"path":"$drawer.${id}"})' x-effect="kxedSync()"><button id="${id}-open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">${id}</button>
    <div id="${id}" class="kxed-filter-modal" tabindex="-1" role="dialog" aria-modal="true" ${shown(false)} ${marked(false)} x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)"><button id="${id}-ok" type="button">ok</button></div></div>`,
}
for (const [name, modal] of Object.entries(PAIRS)) {
  test(`Escape closes only the last opened of two ${name}, whichever comes first in the document`, async () => {
    await within(page(modal('a') + modal('b')), 1280, async (view) => {
      for (const [lower, upper] of [
        ['a', 'b'],
        ['b', 'a'],
      ]) {
        await view.click(`#${lower}-open`)
        await reaches(view, '', `${lower}-ok`)
        // 触发键在背景里点不到，用脚本打开第二个。
        await view.evaluate((id) => document.getElementById(id).click(), `${upper}-open`)
        await reaches(view, '', `${upper}-ok`)
        // 焦点所在的控件被 morph 摘掉后焦点在 body 上，这时每一层都可能认领按键。
        await view.evaluate(() => document.activeElement.blur())
        await view.keyboard.press('Escape')
        await reaches(view, `#${upper}`, false)
        assert.equal(await view.locator(`#${lower}`).isVisible(), true)
        await view.focus(`#${lower}-ok`)
        await view.keyboard.press('Escape')
        await reaches(view, `#${lower}`, false)
      }
    })
  })
}

test('the narrow sidebar drawer locks the page behind it and its backdrop still closes it', async () => {
  const body = `<main data-livecell-page="b"><button id="far" type="button">far</button><button id="frozen" type="button" inert>frozen</button>
    <div id="layout" class="kxed-panel" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-on:keydown.tab.window="trap($event)" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
      <div id="backdrop" class="kxed-panel-backdrop" x-cloak x-show="narrow && sidebar" x-on:click="close()" aria-hidden="true"></div>
      <aside class="kxed-panel-sidebar" x-ref="sidebar"><a id="first" href="#a">a</a></aside>
      <div class="kxed-panel-main" x-bind:inert="narrow && sidebar"><button id="trigger" type="button" x-ref="toggle" x-on:click="toggle()">menu</button><button id="near" type="button">near</button></div>
    </div></main>`
  await within(body, 390, async (view) => {
    await view.waitForFunction(() => document.getElementById('layout').dataset.kxedSidebarReady === 'true')
    for (const close of [() => view.keyboard.press('Escape'), () => view.click('#backdrop', { position: { x: 380, y: 700 } })]) {
      await view.click('#trigger')
      await reaches(view, '', 'first')
      await locks(view, 'sidebar')
      await close()
      await reaches(view, '', 'trigger')
      await released(view, 'sidebar')
    }
  })
})
