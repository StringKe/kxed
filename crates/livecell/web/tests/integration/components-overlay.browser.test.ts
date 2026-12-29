import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { fake } from '#tests/fake'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { cssMilliseconds } from '#runtime/dom/css-time'
import { expectReached, launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'

// 页面里的 Alpine 是完整运行时，源码的 AlpineRuntime 只声明了 runtime 自己用到的部分。
type AlpineWindow = typeof window & { Alpine: { $data(element: Element): { open: boolean; close(): void } } }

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

// runtime 经 hooks.emit('message.completed') 派发 kxed:message.completed，模板用 .dot 修饰符监听。
const completed = (page: Page, target: string) => page.evaluate((name) => window.dispatchEvent(new CustomEvent('kxed:message.completed', { detail: { target: name, valid: true } })), target)
// completed 在事件 handler 里同步 dismiss，派发后同一个 task 里读到的 open 就是这次完成的结论。
const openAfterCompleted = (page: Page, target: string) =>
  page.evaluate((name) => {
    window.dispatchEvent(new CustomEvent('kxed:message.completed', { detail: { target: name, valid: true } }))
    return (window as AlpineWindow).Alpine.$data(window.element('#root')).open
  }, target)
const expectFocused = (page: Page, id: string) => expectReached(page, '', id)
const expectShown = (page: Page, selector: string, visible: boolean) => expectReached(page, selector, visible)

const POPOVER = `
  <button id="outside" type="button">outside</button>
  <div id="root" x-data="kxedDisclosure({trigger:'kxedPopoverTrigger', panel:'kxedPopoverPanel'})" x-on:click.outside="close()" x-on:focusout="focusOut($event)" x-on:keydown.escape="escape($event)" x-on:kxed:message-completed.dot.window="completed($event, 'save')">
    <button id="trigger" type="button" x-ref="kxedPopoverTrigger" x-on:click="toggle('first')" x-bind:aria-expanded="open ? 'true' : 'false'">open</button>
    <div id="panel" role="dialog" tabindex="-1" x-ref="kxedPopoverPanel" x-show="open" x-cloak x-on:keydown.tab="trap($event)">
      <input id="hidden-input" type="hidden"><button id="first" type="button">first</button><button id="last" type="button">last</button>
    </div>
  </div>`

it('kxedDisclosure 打开时焦点进入面板并约束 Tab，按 Escape、点击外部、焦点离开与动作完成时关闭', async () => {
  await within(POPOVER, async (page) => {
    await page.click('#trigger')
    await expectShown(page, '#panel', true)
    await expectFocused(page, 'first')
    await page.keyboard.press('Tab')
    await expectFocused(page, 'last')
    await page.keyboard.press('Tab')
    await expectFocused(page, 'first')
    await page.keyboard.press('Shift+Tab')
    await expectFocused(page, 'last')
    await page.keyboard.press('Escape')
    await expectShown(page, '#panel', false)
    await expectFocused(page, 'trigger')

    await page.click('#trigger')
    await expectFocused(page, 'first')
    await page.click('#outside')
    await expectShown(page, '#panel', false)

    await page.click('#trigger')
    await expectFocused(page, 'first')
    await page.evaluate(() => window.element('#outside').focus())
    await expectShown(page, '#panel', false)

    await page.click('#trigger')
    await expectFocused(page, 'first')
    expect(await openAfterCompleted(page, 'other')).toBe(true)
    await expectShown(page, '#panel', true)
    expect(await openAfterCompleted(page, 'save')).toBe(false)
    await expectShown(page, '#panel', false)
    await expectFocused(page, 'trigger')
  })
})

it('未指定触发键时，多次打开同一个面板后焦点回到本次入口', async () => {
  const body = `<div x-data="kxedDisclosure()" x-on:keydown.escape="escape($event)">
    <button id="first" x-on:click="show('first')">Open</button>
    <button id="second" x-on:click="show('first')">Open again</button>
    <div id="panel" x-ref="panel" x-show="open"><button id="cancel" x-on:click="dismiss()">Cancel</button></div>
  </div>`
  await within(body, async (page) => {
    for (const trigger of ['first', 'second']) {
      for (const key of ['Escape', 'Enter']) {
        await page.click('#' + trigger)
        await expectFocused(page, 'cancel')
        await page.keyboard.press(key)
        await expectShown(page, '#panel', false)
        expect(await page.evaluate(() => window.defined(document.activeElement).id)).toBe(trigger)
      }
    }
  })
})

it('kxedDisclosure 的 release 只在焦点丢失时归还焦点，嵌套作用域不遮蔽外层状态', async () => {
  const body = `
    <div x-data="kxedDisclosure({trigger:'t', panel:'p'})" x-on:click.outside="release()">
      <button id="t" type="button" x-ref="t" x-on:click="toggle('c')">t</button>
      <div id="p" x-ref="p" x-show="open"><button id="c" type="button" x-ref="c">cancel</button><span x-data="{open:'inner'}"><button id="inner" type="button" x-on:click="dismiss()" x-text="open"></button></span></div>
    </div>
    <p id="blank">blank</p><input id="field">`
  await within(body, async (page) => {
    await page.click('#t')
    await expectShown(page, '#p', true)
    await expectFocused(page, 'c')
    await page.click('#blank')
    await expectShown(page, '#p', false)
    await expectFocused(page, 't')
    await page.click('#t')
    await expectFocused(page, 'c')
    await page.click('#field')
    await expectShown(page, '#p', false)
    await expectFocused(page, 'field')

    await page.click('#t')
    await expectShown(page, '#p', true)
    await expectFocused(page, 'c')
    await page.click('#inner')
    await expectShown(page, '#p', false)
    expect(await page.textContent('#inner')).toBe('inner')
    await expectFocused(page, 't')
  })
})

const MENU = `
  <div id="menu" data-livecell-menu x-data="kxedMenu({trigger:'kxedMenuTrigger', panel:'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
    <button id="trigger" type="button" x-ref="kxedMenuTrigger" x-on:click="toggle()" x-on:keydown.arrow-up.prevent="openAt(true)">menu</button>
    <div id="panel" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open">
      <button id="one" role="menuitem" type="button">one</button>
      <div x-data="kxedSubmenu()" x-on:mouseenter="enter()" x-on:mouseleave="leave()">
        <button id="more" role="menuitem" aria-haspopup="menu" type="button" x-on:click="expand($event)" x-bind:aria-expanded="sub ? 'true' : 'false'">more</button>
        <div id="sub" role="menu" x-show="sub" x-on:keydown.escape="escape($event)" x-on:keydown.arrow-left="back($event)"><button id="inner" role="menuitem" type="button">inner</button></div>
      </div>
      <button id="last" role="menuitem" type="button">last</button>
    </div>
  </div>`

it('kxedMenu 能把焦点移到首尾项、展开子菜单，关闭时收起子菜单，选中后归还焦点', async () => {
  await within(MENU, async (page) => {
    await page.click('#trigger')
    await expectFocused(page, 'panel')
    await page.keyboard.press('ArrowDown')
    await expectFocused(page, 'one')
    await page.click('#more')
    await expectShown(page, '#sub', true)
    await expectFocused(page, 'inner')
    await page.keyboard.press('ArrowLeft')
    await expectShown(page, '#sub', false)
    await expectFocused(page, 'more')
    await page.click('#more')
    await expectFocused(page, 'inner')
    await page.keyboard.press('Escape')
    await expectShown(page, '#sub', false)
    await expectShown(page, '#panel', true)
    await page.click('#more')
    await expectFocused(page, 'inner')
    await page.keyboard.press('Tab')
    await expectShown(page, '#panel', false)
    await page.click('#trigger')
    await expectFocused(page, 'panel')
    await page.click('#one')
    await expectShown(page, '#panel', false)
    await expectFocused(page, 'trigger')
    await expectShown(page, '#sub', false)

    await page.focus('#trigger')
    await page.keyboard.press('ArrowUp')
    await expectFocused(page, 'last')
    await page.keyboard.press('Escape')
    await expectShown(page, '#panel', false)
    await expectFocused(page, 'trigger')
  })
})

const DRAWER = `
  <div id="scope" x-data="kxedDrawer({path:'$drawer.edit', open:false, live:false})" x-effect="kxedSync()" x-on:kxed:message-completed.dot.window="kxedCompleted($event, 'save')">
    <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.edit">
    <button id="trigger" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)" x-bind:aria-expanded="kxedOpen() ? 'true' : 'false'">edit</button>
    <div id="drawer" x-show="kxedOpen()" x-cloak>
      <section id="panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel" x-on:keydown.tab="kxedTrap($event)" x-on:keydown.escape.window="kxedEscape($event)">
        <p x-data="{open:'inner'}" x-text="open"></p><button id="close" type="button" x-on:click="kxedSet(false)">close</button>
      </section>
    </div>
  </div>`

it('kxedDrawer 经字段仓库读写打开状态，开合时移动焦点', async () => {
  await within(DRAWER, async (page) => {
    await expectShown(page, '#drawer', false)
    await page.click('#trigger')
    await expectShown(page, '#drawer', true)
    expect(await page.evaluate(() => window.$kxed.fields.get('$drawer.edit'))).toBe(true)
    await expectFocused(page, 'close')
    await page.keyboard.press('Tab')
    await expectFocused(page, 'close')
    await page.keyboard.press('Escape')
    await expectShown(page, '#drawer', false)
    await expectFocused(page, 'trigger')
    await page.evaluate(() => window.$kxed.fields.set('$drawer.edit', true))
    await expectShown(page, '#drawer', true)
    await completed(page, 'save')
    await expectShown(page, '#drawer', false)
  })
})

// 阶段 class 用生产的 motion.css 与 drawer.css，只把时长 token 拉到 1s，读数落在离开动效中间。
const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')
const MOTION = `<style>:root{--kxed-duration-fast:1s;--kxed-duration-mid:1s;--kxed-duration-slow:1s;--kxed-ease-out:linear;--kxed-ease-in:linear;--kxed-ease-out-circ:linear;--kxed-ease-out-back:linear;--kxed-ease-out-quint:linear;--kxed-motion-scale-from:0.96;--kxed-motion-scale-y-from:0.8}${asset('motion.css')}${asset('drawer.css')}</style>`
const leaving = (name: string) => `x-transition:leave="kxed-motion-${name}-leave"`

// 关闭与读数放在同一个 evaluate 里：x-show 在关闭后的 microtask 里挂上离开 class，一个 task 之后过渡远未结束。
// 关闭方式按名字选：页面 CSP 不允许在页面里求值传进来的代码字符串。
async function expectClosesThroughLeave(page: Page, panel: string, leaveClass: string, close: string) {
  const midway = await page.evaluate(
    async ([id, name, how]) => {
      if (how === 'drawer') window.$kxed.fields.set('$drawer.edit', false)
      else (window as AlpineWindow).Alpine.$data(window.element(`#${how}`)).close()
      await new Promise((resolve) => setTimeout(resolve, 0))
      const element = window.element(`#${id}`)
      return { leaving: element.classList.contains(name), visible: element.getClientRects().length > 0 }
    },
    [panel, leaveClass, close] as const,
  )
  expect(midway).toStrictEqual({ leaving: true, visible: true })
  await expectShown(page, '#' + panel, false)
  expect(await page.evaluate(([id, name]) => window.element(`#${id}`).classList.contains(name), [panel, leaveClass] as const)).toBe(false)
}

it('关闭浮层、菜单与抽屉时，离开 class 保留到过渡把面板隐藏为止', async () => {
  const popover = `<div id="root" x-data="kxedDisclosure({trigger:'t', panel:'p'})"><button id="trigger" type="button" x-ref="t" x-on:click="toggle()">pop</button><div id="panel" x-ref="p" x-show="open" ${leaving('pop')}>pop</div></div>`
  await within(
    popover,
    async (page) => {
      await page.click('#trigger')
      await expectShown(page, '#panel', true)
      await expectClosesThroughLeave(page, 'panel', 'kxed-motion-pop-leave', 'root')
    },
    { head: MOTION },
  )
  const menu = MENU.replace('x-ref="kxedMenuPanel" x-show="open"', `x-ref="kxedMenuPanel" x-show="open" ${leaving('pop')}`)
  await within(
    menu,
    async (page) => {
      await page.click('#trigger')
      await expectShown(page, '#panel', true)
      await expectClosesThroughLeave(page, 'panel', 'kxed-motion-pop-leave', 'menu')
    },
    { head: MOTION },
  )
  const drawer = DRAWER.replace('x-show="kxedOpen()" x-cloak', 'x-show="kxedOpen()" x-cloak x-transition:leave="kxed-drawer-leave" x-transition:leave-end="kxed-drawer-hidden"')
  await within(
    drawer,
    async (page) => {
      await page.click('#trigger')
      await expectShown(page, '#drawer', true)
      await expectClosesThroughLeave(page, 'drawer', 'kxed-drawer-leave', 'drawer')
    },
    { head: MOTION },
  )
})

// 延时开合由真实 setTimeout 驱动；事件与读状态放在同一个 task 里，延时回调不可能插在两者之间，「尚未切换」因此是确定的。
const hoverAfter = (page: Page, type: string) =>
  page.evaluate((name) => {
    const root = window.element('#hover')
    root.dispatchEvent(new MouseEvent(name))
    return (window as AlpineWindow).Alpine.$data(root).open
  }, type)

it('kxedHover 经打开延时后显示，经关闭延时后或按 Escape 时隐藏', async () => {
  const body = `<span id="hover" x-data="kxedHover({openDelay:80, closeDelay:80})" x-on:mouseenter="enter()" x-on:mouseleave="leave()" x-on:focusin="focusIn()" x-on:focusout="focusOut($event)" x-on:keydown.escape="escape($event)"><button id="anchor" type="button">a</button><span id="tip" x-show="open">tip</span></span><p id="away">away</p>`
  await within(body, async (page) => {
    expect(await hoverAfter(page, 'mouseenter')).toBe(false)
    await expectShown(page, '#tip', true)
    expect(await hoverAfter(page, 'mouseleave')).toBe(true)
    await expectShown(page, '#tip', false)
    await page.focus('#anchor')
    await expectShown(page, '#tip', true)
    await page.keyboard.press('Escape')
    await expectShown(page, '#tip', false)
  })
})

it('kxedHover 不传选项时读取悬停延时 token', async () => {
  const body = `<span id="hover" style="--kxed-delay-hover-open: 0s; --kxed-delay-hover-close: 80ms" x-data="kxedHover()" x-on:mouseenter="enter()" x-on:mouseleave="leave()"><button id="anchor" type="button">a</button><span id="tip" x-show="open">tip</span></span>`
  await within(body, async (page) => {
    expect(await hoverAfter(page, 'mouseenter')).toBe(true)
    expect(await hoverAfter(page, 'mouseleave')).toBe(true)
    await expectShown(page, '#tip', false)
  })
  const style = (value: string) => fake<CSSStyleDeclaration>({ getPropertyValue: () => value })
  expect(cssMilliseconds(style(' 0.1s'), '--kxed-delay-hover-open')).toBe(100)
  expect(cssMilliseconds(style('100ms'), '--kxed-delay-hover-open')).toBe(100)
  expect(cssMilliseconds(style(''), '--kxed-delay-hover-open')).toBe(0)
})

it('kxedPicker 打开时聚焦搜索框、方向键只移动当前项，对话框内按 Escape 只关自己并归还焦点', async () => {
  const body = `
    <div id="dialog" x-data="kxedDisclosure({open:true, trigger:'dt', panel:'dp'})" x-on:keydown.escape.window="escape($event)">
      <button id="dt" type="button" x-ref="dt">dialog</button>
      <div id="dp" role="dialog" x-ref="dp" x-show="open">
        <div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker({search:''})" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
          <div id="select-trigger" class="kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggle()">Pick</div>
          <div id="select-popup" class="kxed-select-dropdown" x-show="open">
            <input id="select-search" type="search" class="kxed-options-search" role="combobox" x-bind:aria-expanded="open ? 'true' : 'false'" data-livecell-combobox="select-list" x-model="search">
            <div id="select-list" role="listbox">
              <button id="opt-a" type="button" role="option" tabindex="-1" class="kxed-select-option">Alpha</button>
              <button id="opt-b" type="button" role="option" tabindex="-1" class="kxed-select-option" disabled>Blocked</button>
              <button id="opt-c" type="button" role="option" tabindex="-1" class="kxed-select-option" x-on:click="close()">Gamma</button>
            </div>
          </div>
        </div>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.click('#select-trigger')
    await expectFocused(page, 'select-search')
    for (const [key, active] of [
      ['ArrowDown', 'opt-a'],
      ['ArrowDown', 'opt-c'],
      ['ArrowDown', 'opt-a'],
      ['ArrowUp', 'opt-c'],
    ]) {
      await page.keyboard.press(key)
      expect(await page.getAttribute('#select-search', 'aria-activedescendant')).toBe(active)
      await expectFocused(page, 'select-search')
    }
    await page.keyboard.press('Escape')
    await expectShown(page, '#select-popup', false)
    await expectShown(page, '#dp', true)
    await expectFocused(page, 'select-trigger')
    await page.keyboard.press('Escape')
    await expectShown(page, '#dp', false)
    await expectFocused(page, 'dt')
  })
})

it('日历网格用方向键、Home、End 在日期间移动，跳过禁用格', async () => {
  const days = Array.from({ length: 9 }, (_, i) => `<button id="d${i + 1}" type="button" class="kxed-calendar-day" aria-selected="${i === 1}" tabindex="${i === 1 ? 0 : -1}" ${i === 2 ? 'disabled' : ''}>${i + 1}</button>`).join('')
  const body = `
    <div class="kxed-date-picker" x-data="kxedPicker()" x-on:keydown.escape="escape($event)">
      <div class="kxed-input-wrap"><button id="date-btn" type="button" class="kxed-input kxed-date-input" x-on:click="toggle()"><span data-kxed-date-text>2026-04-02</span></button><input type="text" hidden data-kxed-carrier value="2026-04-02"></div>
      <div id="cal" class="kxed-calendar" data-kxed-calendar-view="day" x-show="open">${days}</div>
    </div>`
  const stops = (page: Page) => page.evaluate(() => Array.from(document.querySelectorAll('#cal [tabindex="0"]'), (cell) => cell.id))
  await within(body, async (page) => {
    await page.focus('#date-btn')
    await page.keyboard.press('Enter')
    await expectFocused(page, 'd2')
    await page.keyboard.press('ArrowRight')
    await expectFocused(page, 'd4')
    expect(await stops(page), '方向键让唯一的停靠点跟着焦点移动').toStrictEqual(['d4'])
    await page.keyboard.press('Home')
    await expectFocused(page, 'd1')
    await page.keyboard.press('ArrowDown')
    await expectFocused(page, 'd8')
    await page.keyboard.press('End')
    await expectFocused(page, 'd9')
    expect(await stops(page)).toStrictEqual(['d9'])
    await page.keyboard.press('Escape')
    await expectShown(page, '#cal', false)
    await expectFocused(page, 'date-btn')
    await page.keyboard.press(' ')
    await expectShown(page, '#cal', true)
    await expectFocused(page, 'd9')
    await page.keyboard.press('Escape')
    await expectFocused(page, 'date-btn')
  })
})

it('时间面板每列只有一个停靠点，用方向键、Home、End 移动', async () => {
  const hours = [0, 1, 2, 3].map((h) => `<button id="h${h}" type="button" class="kxed-time-cell" data-kxed-time-part="hour" data-kxed-time-value="0${h}" aria-selected="${h === 0}" tabindex="${h === 0 ? 0 : -1}" ${h === 2 ? 'disabled' : ''}>0${h}</button>`).join('')
  const body = `
    <div class="kxed-date-picker kxed-time-picker" x-data="kxedPicker()" x-on:keydown.escape="escape($event)">
      <div class="kxed-input-wrap"><button id="time-btn" type="button" class="kxed-input kxed-date-input" x-on:click="toggle()"><span data-kxed-date-text>00:00</span></button></div>
      <div id="tp" class="kxed-picker-popup kxed-time-panel" x-show="open"><div class="kxed-time-col-list">${hours}</div></div>
    </div>`
  const stops = (page: Page) => page.evaluate(() => Array.from(document.querySelectorAll('#tp [tabindex="0"]'), (cell) => cell.id))
  await within(body, async (page) => {
    await page.focus('#time-btn')
    await page.keyboard.press('Enter')
    await expectShown(page, '#tp', true)
    await expectFocused(page, 'h0')
    await page.keyboard.press('ArrowDown')
    await expectFocused(page, 'h1')
    await page.keyboard.press('ArrowDown')
    await expectFocused(page, 'h3')
    expect(await stops(page), '跳过禁用格，停靠点跟着焦点').toStrictEqual(['h3'])
    await page.keyboard.press('Home')
    await expectFocused(page, 'h0')
    await page.keyboard.press('End')
    await expectFocused(page, 'h3')
    await page.keyboard.press('Escape')
    await expectShown(page, '#tp', false)
    await expectFocused(page, 'time-btn')
  })
})
