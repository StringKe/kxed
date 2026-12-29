import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 夹具与 Rust 组件的输出同构。每条用例都核对组件包确实在页面资源里：只有它注册这些组件，缺了页面上点不动。
async function within(body, run, options) {
  const opened = await openPage(browser, body, options)
  const { page } = opened
  try {
    const resources = await page.evaluate(() => performance.getEntriesByType('resource').map((entry) => new URL(entry.name).pathname))
    assert.ok(resources.includes('/kxed-sdui-components.js'), resources.join(' '))
    await run(page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const morph = (page, selector, html) => page.evaluate(([target, next]) => window.Kxed.patchDomTree(document.querySelector(target), next), [selector, html])
const attribute = (page, selector, name, value) => page.waitForFunction(([target, key, wanted]) => document.querySelector(target).getAttribute(key) === wanted, [selector, name, value])
const focused = (page) => page.evaluate(() => document.activeElement.id)

test('an alert closes itself without touching the dialog around it and stays closed after a server update', async () => {
  const alert = (text) => `<div id="alert" class="kxed-alert" role="status" x-data="kxedAlert()" x-show="shown" x-transition:leave="kxed-alert-leave" x-transition:leave-end="kxed-alert-hidden"><p id="text">${text}</p><button id="close" type="button" x-on:click="closeAlert()">x</button></div>`
  await within(`<div x-data="{shown:'outer'}"><output id="outer" x-text="shown"></output>${alert('First')}</div>`, async (page) => {
    assert.equal(await page.isVisible('#alert'), true)
    await page.click('#close')
    await page.waitForSelector('#alert', { state: 'hidden' })
    assert.equal(await page.textContent('#outer'), 'outer')
    await morph(page, '#alert', alert('Second'))
    assert.equal(await page.textContent('#text'), 'Second')
    assert.equal(await page.isVisible('#alert'), false)
  })
})

test('a collapsed item toggles only itself, by mouse and keyboard, and keeps its state when the server updates it', async () => {
  const item = (id, open, content) => `<div id="${id}" class="kxed-repeater-item" x-data="kxedCollectionItem({open: ${open}})">
    <div class="kxed-repeater-header"><button id="${id}-toggle" type="button" x-on:click="toggleItem()" :aria-expanded="open">toggle</button></div>
    <div id="${id}-body" class="kxed-repeater-body" x-show="open">${content}</div></div>`
  const outer = (note) => item('outer', true, `<p id="note">${note}</p>${item('inner', false, '<p>deep</p>')}`)
  await within(outer('first'), async (page) => {
    assert.deepEqual([await page.isVisible('#outer-body'), await page.isVisible('#inner-body')], [true, false])
    await page.click('#inner-toggle')
    await page.waitForSelector('#inner-body', { state: 'visible' })
    await attribute(page, '#inner-toggle', 'aria-expanded', 'true')
    assert.equal(await page.isVisible('#outer-body'), true)
    await morph(page, '#outer', outer('second'))
    assert.equal(await page.textContent('#note'), 'second')
    assert.equal(await page.isVisible('#inner-body'), true)
    await page.focus('#outer-toggle')
    await page.keyboard.press('Enter')
    await page.waitForSelector('#outer-body', { state: 'hidden' })
    await attribute(page, '#inner-toggle', 'aria-expanded', 'true')
  })
})

test('the reveal key shows the password, keeps focus in the input and follows a language switch in place', async () => {
  const field = (show, hide) =>
    `<div id="field" class="kxed-field" x-data="kxedReveal()"><input id="secret" type="password" value="" :type="reveal ? 'text' : 'password'"><button id="eye" type="button" aria-label="${show}" aria-pressed="false" data-kxed-show-label="${show}" data-kxed-hide-label="${hide}" x-on:click="toggleReveal()" x-on:mousedown.prevent="" :aria-pressed="reveal ? 'true' : 'false'" :aria-label="revealLabel($el)">o</button></div>`
  await within(field('Show', 'Hide'), async (page) => {
    await page.fill('#secret', 'hunter2')
    await page.click('#eye')
    await attribute(page, '#secret', 'type', 'text')
    await attribute(page, '#eye', 'aria-label', 'Hide')
    await attribute(page, '#eye', 'aria-pressed', 'true')
    assert.equal(await focused(page), 'secret')
    await morph(page, '#field', field('显示', '隐藏'))
    await attribute(page, '#eye', 'aria-label', '隐藏')
    assert.equal(await page.getAttribute('#secret', 'type'), 'text')
    await page.click('#eye')
    await attribute(page, '#secret', 'type', 'password')
    await attribute(page, '#eye', 'aria-label', '显示')
  })
})

test('tabs switch on click and Enter, arrow keys only move focus, and nested tabs stay independent', async () => {
  const tabs = (id, active, bodies) => `<div id="${id}" class="kxed-tabs" x-data="kxedTabs({active: ${active}})">
    <div class="kxed-tab-list" role="tablist" data-livecell-tabs="">${bodies.map((_, index) => `<button id="${id}-tab-${index}" class="kxed-tab" type="button" role="tab" aria-controls="${id}-panel-${index}" x-bind:aria-selected="active === ${index}" x-bind:tabindex="active === ${index} ? 0 : -1" x-on:click="activate(${index})">${index}</button>`).join('')}</div>
    ${bodies.map((content, index) => `<div id="${id}-panel-${index}" class="kxed-tab-panel" role="tabpanel" aria-labelledby="${id}-tab-${index}" x-cloak="" x-show="active === ${index}">${content}</div>`).join('')}</div>`
  const page1 = (note) => tabs('outer', 1, ['first', `<p id="note">${note}</p>${tabs('inner', 0, ['a', 'b'])}`])
  await within(page1('one'), async (page) => {
    assert.deepEqual([await page.isVisible('#outer-panel-0'), await page.isVisible('#outer-panel-1')], [false, true])
    await page.click('#inner-tab-1')
    await page.waitForSelector('#inner-panel-1', { state: 'visible' })
    assert.equal(await page.getAttribute('#outer-tab-1', 'aria-selected'), 'true')
    await morph(page, '#outer', page1('two'))
    assert.equal(await page.textContent('#note'), 'two')
    assert.equal(await page.isVisible('#inner-panel-1'), true)
    await page.focus('#outer-tab-1')
    await page.keyboard.press('ArrowLeft')
    assert.equal(await focused(page), 'outer-tab-0')
    assert.equal(await page.getAttribute('#outer-tab-1', 'aria-selected'), 'true')
    await page.keyboard.press('Enter')
    await page.waitForSelector('#outer-panel-0', { state: 'visible' })
    await attribute(page, '#outer-tab-0', 'tabindex', '0')
    await attribute(page, '#outer-tab-1', 'tabindex', '-1')
  })
})

test('the theme switch starts from the saved mode, applies a pick, returns focus and renames itself', async () => {
  const option = (mode) => `<button id="to-${mode}" class="kxed-menu-item" type="button" role="menuitemradio" tabindex="-1" x-bind:aria-checked="mode === '${mode}'" x-on:click="setMode('${mode}')">${mode}</button>`
  const names = (prefix) => ['light', 'dark', 'system'].map((mode) => `data-kxed-${mode}-label="${prefix}: ${mode}"`).join(' ')
  const theme = (prefix) => `<div id="switch" class="kxed-theme-switch" x-data="kxedThemeSwitch()"><div class="kxed-menu" data-livecell-menu="" x-data="kxedMenu()" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)">
    <button id="trigger" type="button" ${names(prefix)} data-kxed-label="${prefix}" aria-label="${prefix}: system" x-bind:aria-label="modeLabel($el)" x-ref="trigger" x-on:click="toggle()">icon</button>
    <div id="panel" class="kxed-menu-panel" role="menu" tabindex="-1" x-ref="panel" x-show="open" x-cloak="">${option('light')}${option('dark')}${option('system')}</div></div></div>`
  await within(
    theme('Theme'),
    async (page) => {
      await attribute(page, '#trigger', 'aria-label', 'Theme: light')
      await page.click('#trigger')
      await page.waitForSelector('#panel', { state: 'visible' })
      assert.equal(await page.getAttribute('#to-light', 'aria-checked'), 'true')
      await page.click('#to-dark')
      await page.waitForSelector('#panel', { state: 'hidden' })
      assert.equal(await focused(page), 'trigger')
      await attribute(page, '#trigger', 'aria-label', 'Theme: dark')
      assert.equal(await page.getAttribute('html', 'data-kxed-theme'), 'dark')
      assert.equal(await page.evaluate(() => localStorage.getItem('kxed-theme')), 'dark')
      await morph(page, '#switch', theme('主题'))
      await attribute(page, '#trigger', 'aria-label', '主题: dark')
    },
    { init: () => localStorage.setItem('kxed-theme', 'light') },
  )
})

test('a spoiler expands on click and its key is named in the new language after an in-place switch', async () => {
  const spoiler = (show, hide) => `<div id="spoiler" class="kxed-spoiler" x-data="kxedSpoiler({open: false})"><div id="content" x-ref="body" x-bind:class="{'kxed-spoiler-clipped': !open}"><p style="height:200px">long</p></div>
    <button id="more" type="button" aria-expanded="false" x-show="overflow || open" x-bind:aria-expanded="open ? 'true' : 'false'" data-kxed-show-label="${show}" data-kxed-hide-label="${hide}" x-on:click="toggleSpoiler()" x-text="spoilerLabel($el)">${show}</button></div>`
  await within(
    spoiler('More', 'Less'),
    async (page) => {
      const text = (wanted) => page.waitForFunction((label) => document.getElementById('more').textContent === label, wanted)
      await text('More')
      await page.click('#more')
      await text('Less')
      await attribute(page, '#more', 'aria-expanded', 'true')
      await attribute(page, '#content', 'class', '')
      await morph(page, '#spoiler', spoiler('展开', '收起'))
      await text('收起')
      await page.click('#more')
      await text('展开')
    },
    { head: '<style>.kxed-spoiler-clipped{max-height:20px;overflow:hidden}</style>' },
  )
})

test('the search box opens on focus, closes on an outside click, and its shortcut stays quiet behind a dialog', async () => {
  const help = `<div class="kxed-page-help" x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
      <button id="help" type="button" x-ref="kxedActionTrigger" x-on:click="show('entry')">help</button>
      <div class="kxed-modal" x-show="open" x-bind:data-kxed-open="open" x-cloak="" x-on:keydown.escape.window="escape($event)"><div class="kxed-modal-backdrop" x-on:click="dismiss()"></div>
        <div id="help-panel" class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel" x-on:keydown.tab="trap($event)"><button id="help-ok" type="button">ok</button></div></div></div>`
  const body = `<main data-livecell-page="p"><div x-data="kxedSearch({open: false})" x-on:click.outside="close()" x-on:keydown.meta.k.window="focusShortcut($event)" x-on:keydown.ctrl.k.window="focusShortcut($event)"><input id="q" type="search" value="old" x-ref="input" x-on:focus="show()"><div id="results" x-ref="panel" x-show="open">results</div></div>
    <button id="elsewhere" type="button">elsewhere</button>${help}<dialog id="native"><button id="native-ok" type="button">ok</button></dialog></main>`
  await within(body, async (page) => {
    // 搜索框在停用的背景里时本来就聚焦不了，还要看按键有没有被它截走。
    await page.evaluate(() => window.addEventListener('keydown', (event) => (window.__taken = event.defaultPrevented)))
    const shortcut = async () => {
      await page.keyboard.press('Control+k')
      return [await focused(page), await page.evaluate(() => window.__taken)]
    }
    const taken = async () => {
      assert.deepEqual(await shortcut(), ['q', true])
      await page.waitForSelector('#results', { state: 'visible' })
      assert.equal(await page.evaluate(() => getSelection().toString()), 'old')
      await page.click('#elsewhere')
      await page.waitForSelector('#results', { state: 'hidden' })
    }
    await page.focus('#elsewhere')
    for (const keys of ['Control+Shift+k', 'Control+Alt+k']) await page.keyboard.press(keys)
    assert.equal(await focused(page), 'elsewhere')
    await taken()

    await page.click('#help')
    await page.waitForFunction(() => document.activeElement.id === 'help-ok')
    assert.deepEqual(await shortcut(), ['help-ok', false])
    await page.keyboard.press('Escape')
    await page.waitForSelector('#help-panel', { state: 'hidden' })
    await taken()

    await page.evaluate(() => document.getElementById('native').show())
    assert.deepEqual(await shortcut(), ['native-ok', false])
    await page.evaluate(() => document.getElementById('native').close())
    await taken()
  })
})

test('a submenu follows the pointer in and out', async () => {
  const body = `<div x-data="{open:true}"><div id="row" style="width:120px" x-data="kxedSubmenu()" x-on:mouseenter="enter()" x-on:mouseleave="leave()"><button id="more" type="button" role="menuitem">more</button><div id="sub" role="menu" x-show="sub">items</div></div></div><p id="away" style="margin-top:300px">away</p>`
  await within(body, async (page) => {
    assert.equal(await page.isVisible('#sub'), false)
    await page.hover('#more')
    await page.waitForSelector('#sub', { state: 'visible' })
    await page.hover('#away')
    await page.waitForSelector('#sub', { state: 'hidden' })
  })
})

test('the sidebar collapse key is named after what it does next and follows a language switch', async () => {
  const shell = (collapse, expand) =>
    `<div id="shell" data-kxed-sidebar="open" x-data="kxedSidebar()"><aside class="kxed-panel-sidebar" x-ref="sidebar"><button id="fold" type="button" aria-label="${collapse}" data-kxed-collapse-label="${collapse}" data-kxed-expand-label="${expand}" x-bind:aria-expanded="sidebar" x-bind:aria-label="toggleLabel($el)" x-on:click="toggle()">fold</button></aside></div>`
  await within(shell('Collapse', 'Expand'), async (page) => {
    await attribute(page, '#fold', 'aria-label', 'Collapse')
    await page.click('#fold')
    await attribute(page, '#fold', 'aria-label', 'Expand')
    await attribute(page, '#fold', 'aria-expanded', 'false')
    await morph(page, '#shell', shell('收起', '展开'))
    await attribute(page, '#fold', 'aria-label', '展开')
  })
})

test('the option filter matches without case, hides empty groups and re-checks options the server renames', async () => {
  const option = (id, text) => `<label id="${id}" data-kxed-search-text="${text}" x-show="matches($el)">${text}</label>`
  const list = (first) => `<div id="list" class="kxed-checkbox-list" x-data="kxedOptionFilter()"><input id="search" type="search" x-model="search">
    <div id="read" data-kxed-search-text="Read ${first}" x-show="matches($el)">${option('one', `Read ${first}`)}</div>
    <div id="write" data-kxed-search-text="Write Save" x-show="matches($el)">${option('two', 'Write Save')}</div></div>`
  await within(list('Export'), async (page) => {
    const shown = () => page.evaluate(() => ['read', 'one', 'write', 'two'].filter((id) => document.getElementById(id).getClientRects().length > 0).join(' '))
    const settles = (expected) => page.waitForFunction((wanted) => ['read', 'one', 'write', 'two'].filter((id) => document.getElementById(id).getClientRects().length > 0).join(' ') === wanted, expected)
    assert.equal(await shown(), 'read one write two')
    await page.fill('#search', 'SAVE')
    await settles('write two')
    await morph(page, '#list', list('Saved views'))
    await settles('read one write two')
    assert.equal(await page.inputValue('#search'), 'SAVE')
    await page.fill('#search', '')
    await settles('read one write two')
  })
})

test('folding stores the state locally, a live panel reports it, and an error opens its tab, item and live panel without a request', async () => {
  const fold = (id, path, extra = '', content = 'body') => `<details id="${id}" x-data="kxedFold()" data-kxed-fold="${path}" x-on:toggle="fold($event)" ${extra}><summary id="${id}-head">${id}</summary>${content}</details>`
  const live = 'data-kxed-fold-live=""'
  const invalid = fold('error', '$collapse.faq.two', live, '<div data-livecell-field="quota"><input id="quota" type="text" aria-invalid="true"></div>')
  const hidden = `<div x-data="kxedTabs({active: 0})"><div role="tablist" data-livecell-tabs=""><button id="tab" type="button" role="tab" aria-controls="tab-panel" x-on:click="activate(1)">more</button></div>
    <div id="tab-panel" role="tabpanel" aria-labelledby="tab" x-cloak="" x-show="active === 1"><div class="kxed-repeater-item" x-data="kxedCollectionItem({open: false})">
      <div class="kxed-repeater-header"><button type="button" x-on:click="toggleItem()" :aria-expanded="open">toggle</button></div><div class="kxed-repeater-body" x-show="open">${invalid}</div></div></div></div>`
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">
    <div id="lc-p" data-livecell-id="p">${fold('section', '$section.billing', 'open')}${fold('panel', '$collapse.faq.one', `open ${live}`)}${hidden}</div></main>`
  const capabilities = { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['post'] }) }
  await within(
    body,
    async (page) => {
      const stored = (path, value) => page.waitForFunction(([target, wanted]) => window.$kxed.fields.get(target) === wanted, [path, value])
      const posted = []
      page.on('request', (request) => {
        if (request.method() === 'POST') posted.push(request.postDataJSON().updates)
      })
      await page.click('#section-head')
      await stored('$section.billing', false)
      assert.equal(await page.isVisible('#tab-panel'), false)
      await page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:validation')))
      await page.waitForFunction(() => document.activeElement.id === 'quota')
      await stored('$collapse.faq.two', true)
      assert.deepEqual(posted, [])
      const request = page.waitForRequest((candidate) => candidate.method() === 'POST')
      await page.focus('#panel-head')
      await page.keyboard.press('Enter')
      await request
      assert.deepEqual(posted, [[{ path: 'field:$collapse.faq.one', value: false }]])
    },
    { files: { '/live': capabilities } },
  )
})
