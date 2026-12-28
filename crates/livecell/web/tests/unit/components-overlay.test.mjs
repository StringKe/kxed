import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { cssMilliseconds } from '../../src/dom/css-time.ts'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run, options) {
  const opened = await openPage(browser, body, options)
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

// runtime 经 hooks.emit('message.completed') 派发 kxed:message.completed，模板用 .dot 修饰符监听。
const completed = (page, target) => page.evaluate((name) => window.dispatchEvent(new CustomEvent('kxed:message.completed', { detail: { target: name, valid: true } })), target)
// completed 在事件 handler 里同步 dismiss，派发后同一个 task 里读到的 open 就是这次完成的结论。
const openAfterCompleted = (page, target) =>
  page.evaluate((name) => {
    window.dispatchEvent(new CustomEvent('kxed:message.completed', { detail: { target: name, valid: true } }))
    return window.Alpine.$data(document.getElementById('root')).open
  }, target)
const focused = (page, id) => reaches(page, '', id)
const shown = (page, selector, visible) => reaches(page, selector, visible)

const POPOVER = `
  <button id="outside" type="button">outside</button>
  <div id="root" x-data="kxedDisclosure({trigger:'kxedPopoverTrigger', panel:'kxedPopoverPanel'})" x-on:click.outside="close()" x-on:focusout="focusOut($event)" x-on:keydown.escape="escape($event)" x-on:kxed:message-completed.dot.window="completed($event, 'save')">
    <button id="trigger" type="button" x-ref="kxedPopoverTrigger" x-on:click="toggle('first')" x-bind:aria-expanded="open ? 'true' : 'false'">open</button>
    <div id="panel" role="dialog" tabindex="-1" x-ref="kxedPopoverPanel" x-show="open" x-cloak x-on:keydown.tab="trap($event)">
      <input id="hidden-input" type="hidden"><button id="first" type="button">first</button><button id="last" type="button">last</button>
    </div>
  </div>`

test('kxedDisclosure opens with focus inside, traps Tab, closes on Escape, outside click, focus leave and completion', async () => {
  await within(POPOVER, async (page) => {
    await page.click('#trigger')
    await shown(page, '#panel', true)
    await focused(page, 'first')
    await page.keyboard.press('Tab')
    await focused(page, 'last')
    await page.keyboard.press('Tab')
    await focused(page, 'first')
    await page.keyboard.press('Shift+Tab')
    await focused(page, 'last')
    await page.keyboard.press('Escape')
    await shown(page, '#panel', false)
    await focused(page, 'trigger')

    await page.click('#trigger')
    await focused(page, 'first')
    await page.click('#outside')
    await shown(page, '#panel', false)

    await page.click('#trigger')
    await focused(page, 'first')
    await page.evaluate(() => document.getElementById('outside').focus())
    await shown(page, '#panel', false)

    await page.click('#trigger')
    await focused(page, 'first')
    assert.equal(await openAfterCompleted(page, 'other'), true)
    await shown(page, '#panel', true)
    assert.equal(await openAfterCompleted(page, 'save'), false)
    await shown(page, '#panel', false)
    await focused(page, 'trigger')
  })
})

test('未指定触发键时，多次打开同一个面板后焦点回到本次入口', async () => {
  const body = `<div x-data="kxedDisclosure()" x-on:keydown.escape="escape($event)">
    <button id="first" x-on:click="show('first')">Open</button>
    <button id="second" x-on:click="show('first')">Open again</button>
    <div id="panel" x-ref="panel" x-show="open"><button id="cancel" x-on:click="dismiss()">Cancel</button></div>
  </div>`
  await within(body, async (page) => {
    for (const trigger of ['first', 'second']) {
      for (const key of ['Escape', 'Enter']) {
        await page.click('#' + trigger)
        await focused(page, 'cancel')
        await page.keyboard.press(key)
        await shown(page, '#panel', false)
        assert.equal(await page.evaluate(() => document.activeElement.id), trigger)
      }
    }
  })
})

test('kxedDisclosure release returns focus only when it was lost and nested scopes do not shadow the owner state', async () => {
  const body = `
    <div x-data="kxedDisclosure({trigger:'t', panel:'p'})" x-on:click.outside="release()">
      <button id="t" type="button" x-ref="t" x-on:click="toggle('c')">t</button>
      <div id="p" x-ref="p" x-show="open"><button id="c" type="button" x-ref="c">cancel</button><span x-data="{open:'inner'}"><button id="inner" type="button" x-on:click="dismiss()" x-text="open"></button></span></div>
    </div>
    <p id="blank">blank</p><input id="field">`
  await within(body, async (page) => {
    await page.click('#t')
    await shown(page, '#p', true)
    await focused(page, 'c')
    await page.click('#blank')
    await shown(page, '#p', false)
    await focused(page, 't')
    await page.click('#t')
    await focused(page, 'c')
    await page.click('#field')
    await shown(page, '#p', false)
    await focused(page, 'field')

    await page.click('#t')
    await shown(page, '#p', true)
    await focused(page, 'c')
    await page.click('#inner')
    await shown(page, '#p', false)
    assert.equal(await page.textContent('#inner'), 'inner')
    await focused(page, 't')
  })
})

const MENU = `
  <div id="menu" data-livecell-menu x-data="kxedMenu({trigger:'kxedMenuTrigger', panel:'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
    <button id="trigger" type="button" x-ref="kxedMenuTrigger" x-on:click="toggle()" x-on:keydown.arrow-up.prevent="openAt(true)">menu</button>
    <div id="panel" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open">
      <button id="one" role="menuitem" type="button">one</button>
      <div x-data="kxedSubmenu()" x-on:mouseenter="sub = true">
        <button id="more" role="menuitem" aria-haspopup="menu" type="button" x-on:click="expand($event)" x-bind:aria-expanded="sub ? 'true' : 'false'">more</button>
        <div id="sub" role="menu" x-show="sub" x-on:keydown.escape="escape($event)" x-on:keydown.arrow-left="back($event)"><button id="inner" role="menuitem" type="button">inner</button></div>
      </div>
      <button id="last" role="menuitem" type="button">last</button>
    </div>
  </div>`

test('kxedMenu focuses edges, expands submenus, resets them on close and returns focus on select', async () => {
  await within(MENU, async (page) => {
    await page.click('#trigger')
    await focused(page, 'panel')
    await page.keyboard.press('ArrowDown')
    await focused(page, 'one')
    await page.click('#more')
    await shown(page, '#sub', true)
    await focused(page, 'inner')
    await page.keyboard.press('ArrowLeft')
    await shown(page, '#sub', false)
    await focused(page, 'more')
    await page.click('#more')
    await focused(page, 'inner')
    await page.keyboard.press('Escape')
    await shown(page, '#sub', false)
    await shown(page, '#panel', true)
    await page.click('#more')
    await focused(page, 'inner')
    await page.keyboard.press('Tab')
    await shown(page, '#panel', false)
    await page.click('#trigger')
    await focused(page, 'panel')
    await page.click('#one')
    await shown(page, '#panel', false)
    await focused(page, 'trigger')
    await shown(page, '#sub', false)

    await page.focus('#trigger')
    await page.keyboard.press('ArrowUp')
    await focused(page, 'last')
    await page.keyboard.press('Escape')
    await shown(page, '#panel', false)
    await focused(page, 'trigger')
  })
})

const DRAWER = `
  <div id="scope" x-data="kxedDrawer({path:'$drawer.edit', open:false, live:false})" x-effect="kxedSync()" x-on:kxed:message-completed.dot.window="kxedCompleted($event, 'save')">
    <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.edit">
    <button id="trigger" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)" x-bind:aria-expanded="kxedOpen() ? 'true' : 'false'">edit</button>
    <div id="drawer" x-show="kxedOpen()" x-cloak>
      <section id="panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel" x-on:keydown.tab="kxedTrap($event)" x-on:keydown.escape="kxedEscape($event)">
        <p x-data="{open:'inner'}" x-text="open"></p><button id="close" type="button" x-on:click="kxedSet(false)">close</button>
      </section>
    </div>
  </div>`

test('kxedDrawer reads and writes open through the field store and moves focus on transitions', async () => {
  await within(DRAWER, async (page) => {
    await shown(page, '#drawer', false)
    await page.click('#trigger')
    await shown(page, '#drawer', true)
    assert.equal(await page.evaluate(() => window.$kxed.fields.get('$drawer.edit')), true)
    await focused(page, 'close')
    await page.keyboard.press('Tab')
    await focused(page, 'close')
    await page.keyboard.press('Escape')
    await shown(page, '#drawer', false)
    await focused(page, 'trigger')
    await page.evaluate(() => window.$kxed.fields.set('$drawer.edit', true))
    await shown(page, '#drawer', true)
    await completed(page, 'save')
    await shown(page, '#drawer', false)
  })
})

// 阶段 class 用生产的 motion.css 与 drawer.css，只把时长 token 拉到 1s，读数落在离开动效中间。
const asset = (path) => readFileSync(fileURLToPath(new URL(path, import.meta.url)), 'utf8')
const MOTION = `<style>:root{--kxed-duration-fast:1s;--kxed-duration-mid:1s;--kxed-duration-slow:1s;--kxed-ease-out:linear;--kxed-ease-in:linear;--kxed-ease-out-circ:linear;--kxed-ease-out-back:linear;--kxed-ease-out-quint:linear;--kxed-motion-scale-from:0.96;--kxed-motion-scale-y-from:0.8}${asset('../../../assets/motion.css')}${asset('../../../assets/drawer.css')}</style>`
const leaving = (name) => `x-transition:leave="kxed-motion-${name}-leave"`

// 关闭与读数放在同一个 evaluate 里：x-show 在关闭后的 microtask 里挂上离开 class，一个 task 之后过渡远未结束。
// 关闭方式按名字选：页面 CSP 不允许在页面里求值传进来的代码字符串。
async function closesThroughLeave(page, panel, leaveClass, close) {
  const midway = await page.evaluate(
    async ([id, name, how]) => {
      if (how === 'drawer') window.$kxed.fields.set('$drawer.edit', false)
      else window.Alpine.$data(document.getElementById(how)).close()
      await new Promise((resolve) => setTimeout(resolve, 0))
      const element = document.getElementById(id)
      return { leaving: element.classList.contains(name), visible: element.getClientRects().length > 0 }
    },
    [panel, leaveClass, close],
  )
  assert.deepEqual(midway, { leaving: true, visible: true })
  await shown(page, '#' + panel, false)
  assert.equal(await page.evaluate(([id, name]) => document.getElementById(id).classList.contains(name), [panel, leaveClass]), false)
}

test('closing a popover, a menu and a drawer keeps the leave class on until the transition hides the panel', async () => {
  const popover = `<div id="root" x-data="kxedDisclosure({trigger:'t', panel:'p'})"><button id="trigger" type="button" x-ref="t" x-on:click="toggle()">pop</button><div id="panel" x-ref="p" x-show="open" ${leaving('pop')}>pop</div></div>`
  await within(
    popover,
    async (page) => {
      await page.click('#trigger')
      await shown(page, '#panel', true)
      await closesThroughLeave(page, 'panel', 'kxed-motion-pop-leave', 'root')
    },
    { head: MOTION },
  )
  const menu = MENU.replace('x-ref="kxedMenuPanel" x-show="open"', `x-ref="kxedMenuPanel" x-show="open" ${leaving('pop')}`)
  await within(
    menu,
    async (page) => {
      await page.click('#trigger')
      await shown(page, '#panel', true)
      await closesThroughLeave(page, 'panel', 'kxed-motion-pop-leave', 'menu')
    },
    { head: MOTION },
  )
  const drawer = DRAWER.replace('x-show="kxedOpen()" x-cloak', 'x-show="kxedOpen()" x-cloak x-transition:leave="kxed-drawer-leave" x-transition:leave-end="kxed-drawer-hidden"')
  await within(
    drawer,
    async (page) => {
      await page.click('#trigger')
      await shown(page, '#drawer', true)
      await closesThroughLeave(page, 'drawer', 'kxed-drawer-leave', 'drawer')
    },
    { head: MOTION },
  )
})

// 延时开合由真实 setTimeout 驱动；事件与读状态放在同一个 task 里，延时回调不可能插在两者之间，「尚未切换」因此是确定的。
const hoverAfter = (page, type) =>
  page.evaluate((name) => {
    const root = document.getElementById('hover')
    root.dispatchEvent(new MouseEvent(name))
    return window.Alpine.$data(root).open
  }, type)

test('kxedHover shows after the open delay, hides after the close delay and on Escape', async () => {
  const body = `<span id="hover" x-data="kxedHover({openDelay:80, closeDelay:80})" x-on:mouseenter="enter()" x-on:mouseleave="leave()" x-on:focusin="focusIn()" x-on:focusout="focusOut($event)" x-on:keydown.escape="escape($event)"><button id="anchor" type="button">a</button><span id="tip" x-show="open">tip</span></span><p id="away">away</p>`
  await within(body, async (page) => {
    assert.equal(await hoverAfter(page, 'mouseenter'), false)
    await shown(page, '#tip', true)
    assert.equal(await hoverAfter(page, 'mouseleave'), true)
    await shown(page, '#tip', false)
    await page.focus('#anchor')
    await shown(page, '#tip', true)
    await page.keyboard.press('Escape')
    await shown(page, '#tip', false)
  })
})

test('kxedHover without options reads the hover delay tokens', async () => {
  const body = `<span id="hover" style="--kxed-delay-hover-open: 0s; --kxed-delay-hover-close: 80ms" x-data="kxedHover()" x-on:mouseenter="enter()" x-on:mouseleave="leave()"><button id="anchor" type="button">a</button><span id="tip" x-show="open">tip</span></span>`
  await within(body, async (page) => {
    assert.equal(await hoverAfter(page, 'mouseenter'), true)
    assert.equal(await hoverAfter(page, 'mouseleave'), true)
    await shown(page, '#tip', false)
  })
  const style = (value) => ({ getPropertyValue: () => value })
  assert.equal(cssMilliseconds(style(' 0.1s'), '--kxed-delay-hover-open'), 100)
  assert.equal(cssMilliseconds(style('100ms'), '--kxed-delay-hover-open'), 100)
  assert.equal(cssMilliseconds(style(''), '--kxed-delay-hover-open'), 0)
})

test('kxedPicker focuses search on open, roams options with arrow keys, isolates Escape inside dialogs and restores focus', async () => {
  const body = `
    <div id="dialog" x-data="kxedDisclosure({open:true, trigger:'dt', panel:'dp'})" x-on:keydown.escape.window="escape($event)">
      <button id="dt" type="button" x-ref="dt">dialog</button>
      <div id="dp" role="dialog" x-ref="dp" x-show="open">
        <div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker({search:''})" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
          <div id="select-trigger" class="kxed-select-trigger" role="combobox" tabindex="0" x-on:click="open = !open">Pick</div>
          <div id="select-popup" class="kxed-select-dropdown" x-show="open">
            <input id="select-search" type="search" class="kxed-options-search" x-model="search">
            <div role="listbox">
              <button id="opt-a" type="button" role="option" class="kxed-select-option">Alpha</button>
              <button id="opt-b" type="button" role="option" class="kxed-select-option" disabled>Blocked</button>
              <button id="opt-c" type="button" role="option" class="kxed-select-option" x-on:click="open = false">Gamma</button>
            </div>
          </div>
        </div>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.click('#select-trigger')
    await focused(page, 'select-search')
    await page.keyboard.press('ArrowDown')
    await focused(page, 'opt-a')
    await page.keyboard.press('ArrowDown')
    await focused(page, 'opt-c')
    await page.keyboard.press('Home')
    await focused(page, 'opt-a')
    await page.keyboard.press('End')
    await focused(page, 'opt-c')
    await page.keyboard.press('Escape')
    await shown(page, '#select-popup', false)
    await shown(page, '#dp', true)
    await focused(page, 'select-trigger')
    await page.keyboard.press('Escape')
    await shown(page, '#dp', false)
    await focused(page, 'dt')
  })
})

test('calendar grid roams across days with arrow, Home and End keys and skips disabled cells', async () => {
  const days = Array.from({ length: 9 }, (_, i) => `<button id="d${i + 1}" type="button" class="kxed-calendar-day" aria-selected="${i === 1}" tabindex="${i === 1 ? 0 : -1}" ${i === 2 ? 'disabled' : ''}>${i + 1}</button>`).join('')
  const body = `
    <div class="kxed-date-picker" x-data="kxedPicker()" x-on:keydown.escape="escape($event)">
      <div class="kxed-input-wrap"><button id="date-btn" type="button" class="kxed-input kxed-date-input" x-on:click="open = !open"><span data-kxed-date-text>2026-04-02</span></button><input type="text" hidden data-kxed-carrier value="2026-04-02"></div>
      <div id="cal" class="kxed-calendar" data-kxed-calendar-view="day" x-show="open">${days}</div>
    </div>`
  const stops = (page) => page.evaluate(() => Array.from(document.querySelectorAll('#cal [tabindex="0"]'), (cell) => cell.id))
  await within(body, async (page) => {
    await page.focus('#date-btn')
    await page.keyboard.press('Enter')
    await focused(page, 'd2')
    await page.keyboard.press('ArrowRight')
    await focused(page, 'd4')
    assert.deepEqual(await stops(page), ['d4'], 'arrow keys move the single tab stop with focus')
    await page.keyboard.press('Home')
    await focused(page, 'd1')
    await page.keyboard.press('ArrowDown')
    await focused(page, 'd8')
    await page.keyboard.press('End')
    await focused(page, 'd9')
    assert.deepEqual(await stops(page), ['d9'])
    await page.keyboard.press('Escape')
    await shown(page, '#cal', false)
    await focused(page, 'date-btn')
    await page.keyboard.press(' ')
    await shown(page, '#cal', true)
    await focused(page, 'd9')
    await page.keyboard.press('Escape')
    await focused(page, 'date-btn')
  })
})

test('time panel columns hold one tab stop each and move it with arrow, Home and End keys', async () => {
  const hours = [0, 1, 2, 3].map((h) => `<button id="h${h}" type="button" class="kxed-time-cell" data-kxed-time-part="hour" data-kxed-time-value="0${h}" aria-selected="${h === 0}" tabindex="${h === 0 ? 0 : -1}" ${h === 2 ? 'disabled' : ''}>0${h}</button>`).join('')
  const body = `
    <div class="kxed-date-picker kxed-time-picker" x-data="kxedPicker()" x-on:keydown.escape="escape($event)">
      <div class="kxed-input-wrap"><button id="time-btn" type="button" class="kxed-input kxed-date-input" x-on:click="open = !open"><span data-kxed-date-text>00:00</span></button></div>
      <div id="tp" class="kxed-picker-popup kxed-time-panel" x-show="open"><div class="kxed-time-col-list">${hours}</div></div>
    </div>`
  const stops = (page) => page.evaluate(() => Array.from(document.querySelectorAll('#tp [tabindex="0"]'), (cell) => cell.id))
  await within(body, async (page) => {
    await page.focus('#time-btn')
    await page.keyboard.press('Enter')
    await shown(page, '#tp', true)
    await page.keyboard.press('Tab')
    await focused(page, 'h0')
    await page.keyboard.press('ArrowDown')
    await focused(page, 'h1')
    await page.keyboard.press('ArrowDown')
    await focused(page, 'h3')
    assert.deepEqual(await stops(page), ['h3'], 'disabled cells are skipped and the tab stop follows focus')
    await page.keyboard.press('Home')
    await focused(page, 'h0')
    await page.keyboard.press('End')
    await focused(page, 'h3')
    await page.keyboard.press('Escape')
    await shown(page, '#tp', false)
    await focused(page, 'time-btn')
  })
})
