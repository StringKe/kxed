import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, settled } from './support/real-browser.mjs'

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
const focused = (page) => settled(page)
const shown = (page, selector) => settled(page, selector)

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
    await nextFrame(page)
    assert.equal(await shown(page, '#panel'), true)
    assert.equal(await focused(page), 'first')
    await page.keyboard.press('Tab')
    assert.equal(await focused(page), 'last')
    await page.keyboard.press('Tab')
    assert.equal(await focused(page), 'first')
    await page.keyboard.press('Shift+Tab')
    assert.equal(await focused(page), 'last')
    await page.keyboard.press('Escape')
    assert.equal(await shown(page, '#panel'), false)
    assert.equal(await focused(page), 'trigger')

    await page.click('#trigger')
    await page.click('#outside')
    assert.equal(await shown(page, '#panel'), false)

    await page.click('#trigger')
    await page.evaluate(() => document.getElementById('outside').focus())
    assert.equal(await shown(page, '#panel'), false)

    await page.click('#trigger')
    await completed(page, 'other')
    assert.equal(await shown(page, '#panel'), true)
    await completed(page, 'save')
    assert.equal(await shown(page, '#panel'), false)
    assert.equal(await focused(page), 'trigger')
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
    await nextFrame(page)
    assert.equal(await shown(page, '#p'), true)
    assert.equal(await focused(page), 'c')
    await page.click('#blank')
    assert.equal(await shown(page, '#p'), false)
    assert.equal(await focused(page), 't')
    await page.click('#t')
    await page.click('#field')
    assert.equal(await focused(page), 'field')

    await page.click('#t')
    assert.equal(await shown(page, '#p'), true)
    await page.click('#inner')
    assert.equal(await shown(page, '#p'), false)
    assert.equal(await page.textContent('#inner'), 'inner')
    assert.equal(await focused(page), 't')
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
    await nextFrame(page)
    assert.equal(await focused(page), 'one')
    await page.click('#more')
    await nextFrame(page)
    assert.equal(await shown(page, '#sub'), true)
    assert.equal(await focused(page), 'inner')
    await page.keyboard.press('ArrowLeft')
    assert.equal(await shown(page, '#sub'), false)
    assert.equal(await focused(page), 'more')
    await page.click('#more')
    await nextFrame(page)
    await page.keyboard.press('Escape')
    assert.equal(await shown(page, '#sub'), false)
    assert.equal(await shown(page, '#panel'), true)
    await page.click('#more')
    await nextFrame(page)
    await page.keyboard.press('Tab')
    assert.equal(await shown(page, '#panel'), false)
    await page.click('#trigger')
    await page.click('#one')
    assert.equal(await shown(page, '#panel'), false)
    assert.equal(await focused(page), 'trigger')
    assert.equal(await shown(page, '#sub'), false)

    await page.focus('#trigger')
    await page.keyboard.press('ArrowUp')
    await nextFrame(page)
    assert.equal(await focused(page), 'last')
    await page.keyboard.press('Escape')
    assert.equal(await shown(page, '#panel'), false)
    assert.equal(await focused(page), 'trigger')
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
    assert.equal(await shown(page, '#drawer'), false)
    await page.click('#trigger')
    await nextFrame(page)
    assert.equal(await shown(page, '#drawer'), true)
    assert.equal(await page.evaluate(() => window.$kxed.fields.get('$drawer.edit')), true)
    assert.equal(await focused(page), 'panel')
    await page.keyboard.press('Tab')
    assert.equal(await focused(page), 'close')
    await page.keyboard.press('Escape')
    await nextFrame(page)
    assert.equal(await shown(page, '#drawer'), false)
    assert.equal(await focused(page), 'trigger')
    await page.evaluate(() => window.$kxed.fields.set('$drawer.edit', true))
    await nextFrame(page)
    assert.equal(await shown(page, '#drawer'), true)
    await completed(page, 'save')
    assert.equal(await shown(page, '#drawer'), false)
  })
})

test('kxedHover shows after the open delay, hides after the close delay and on Escape', async () => {
  const body = `<span id="hover" x-data="kxedHover({openDelay:80, closeDelay:80})" x-on:mouseenter="enter()" x-on:mouseleave="leave()" x-on:focusin="focusIn()" x-on:focusout="focusOut($event)" x-on:keydown.escape="escape($event)"><button id="anchor" type="button">a</button><span id="tip" x-show="open">tip</span></span><p id="away">away</p>`
  await within(body, async (page) => {
    await page.hover('#anchor')
    assert.equal(await shown(page, '#tip'), false)
    await page.waitForSelector('#tip', { state: 'visible' })
    await page.hover('#away')
    assert.equal(await shown(page, '#tip'), true)
    await page.waitForSelector('#tip', { state: 'hidden' })
    await page.focus('#anchor')
    await nextFrame(page)
    assert.equal(await shown(page, '#tip'), true)
    await page.keyboard.press('Escape')
    await nextFrame(page)
    assert.equal(await shown(page, '#tip'), false)
  })
})
