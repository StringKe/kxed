import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { formatRemaining } from '../../src/components/countdown/countdown'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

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

const value = (page, selector) => page.locator(selector).inputValue()

const NOTE = `<div id="note" x-data="kxedNotification({ms:500})"><p>saved</p><button type="button" data-kxed-notification-dismiss x-data="{clicks:0}" x-on:click="clicks = clicks + 1" x-text="clicks"></button></div>`

test('closing a focused notification leaves the others running', async () => {
  await within('<div class="kxed-notifications" id="host"></div>', async (page) => {
    await page.evaluate((note) => {
      const host = document.getElementById('host')
      host.innerHTML = note.replace('id="note"', 'id="closed"') + note
      window.Alpine.initTree(host)
      document.querySelector('#closed button').focus()
      document.getElementById('closed').remove()
    }, NOTE)
    await page.waitForFunction(() => document.querySelector('#note [data-kxed-notification-dismiss]').textContent === '1', null, { timeout: 4_000 })
  })
})

test('kxedNotification pauses while hovered and clicks its dismiss control when the time runs out', async () => {
  await within('<div id="host"></div>', async (page) => {
    // 计时从 init 开始；挂载、init 与 mouseenter 放在同一个 task 里，第一次 tick 一定排在停表之后，悬停期间不会到点。
    const left = await page.evaluate((note) => {
      document.getElementById('host').innerHTML = note
      const root = document.getElementById('note')
      window.Alpine.initTree(root)
      root.dispatchEvent(new MouseEvent('mouseenter'))
      return window.Alpine.$data(root).left
    }, NOTE)
    assert.equal(left, 500)
    await page.waitForTimeout(800)
    assert.equal(await page.textContent('[data-kxed-notification-dismiss]'), '0')
    assert.equal(await page.evaluate(() => window.Alpine.$data(document.getElementById('note')).left), 500)
    await page.dispatchEvent('#note', 'mouseleave')
    await page.waitForFunction(() => document.querySelector('[data-kxed-notification-dismiss]').textContent === '1', null, { timeout: 4_000 })
  })
})

test('kxedCountdown renders the remaining time from data attributes every second', async () => {
  const deadline = Date.now() + 3_725_000
  const body = `<time id="clock" data-kxed-deadline="${deadline}" data-kxed-format="HH:mm:ss" x-data="kxedCountdown()" x-text="text">--</time>`
  await within(body, async (page) => {
    assert.match(await page.textContent('#clock'), /^01:02:0[0-5]$/)
  })
  assert.equal(formatRemaining(90_061_000, 'D HH:mm:ss'), '1 01:01:01')
  assert.equal(formatRemaining(90_061_000, 'HH:mm'), '25:01')
})

test('kxedScrollShadow and kxedSpoiler measure overflow after init', async () => {
  const body = `
    <div id="scroll" style="width:100px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end"><div style="width:400px">wide</div></div>
    <div x-data="kxedSpoiler({open:false})"><div x-ref="body" style="max-height:20px;overflow:hidden"><p style="height:200px">long</p></div><button id="more" type="button" x-show="overflow || open" data-kxed-show-label="More" data-kxed-hide-label="Less" x-on:click="toggleSpoiler()" x-text="spoilerLabel($el)"></button></div>
    <div x-data="kxedSpoiler({open:false})"><div x-ref="body" style="max-height:200px;overflow:hidden"><p>short</p></div><button id="none" type="button" x-show="overflow || open">More</button></div>`
  await within(body, async (page) => {
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-end'), 'true')
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-start'), null)
    await page.evaluate(() => (document.getElementById('scroll').scrollLeft = 300))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-start') === 'true')
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-end'), null)
    await nextFrame(page)
    assert.equal(await page.isVisible('#more'), true)
    assert.equal(await page.isVisible('#none'), false)
  })
})

test('kxedScrollShadow re-measures when the content grows or shrinks without a scroll or window resize', async () => {
  const body = `<div id="scroll" style="width:100px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:data-shadow-end="end"><div id="inner" style="width:400px">wide</div></div>`
  await within(body, async (page) => {
    assert.equal(await page.getAttribute('#scroll', 'data-shadow-end'), 'true')
    await page.evaluate(() => (document.getElementById('inner').style.width = '50px'))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-end') === null)
    await page.evaluate(() => (document.getElementById('inner').style.width = '400px'))
    await page.waitForFunction(() => document.getElementById('scroll').getAttribute('data-shadow-end') === 'true')
  })
})

test('kxedScrollShadow marks only overflowing table containers, clears at the end and when the container widens to fit', async () => {
  const region = (id, width) =>
    `<div id="${id}" class="kxed-table-scroll" style="width:${width}px;overflow-x:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-on:resize.window="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end"><table style="width:600px"><tbody><tr><td>wide</td></tr></tbody></table></div>`
  await within(region('fit', 700) + region('wide', 240), async (page) => {
    const end = (id) => page.getAttribute(`#${id}`, 'data-shadow-end')
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === 'true')
    assert.equal(await end('fit'), null)
    await page.evaluate(() => (document.getElementById('wide').scrollLeft = document.getElementById('wide').scrollWidth))
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === null && document.getElementById('wide').getAttribute('data-shadow-start') === 'true')
    await page.evaluate(() => (document.getElementById('wide').scrollLeft = 0))
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === 'true')
    await page.evaluate(() => (document.getElementById('wide').style.width = '700px'))
    await page.waitForFunction(() => document.getElementById('wide').getAttribute('data-shadow-end') === null)
  })
})

const ACTIONS_TABLE = `
  <div id="region" style="width:200px;overflow:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-bind:style="actions">
    <table style="min-width:600px"><thead><tr><th>Name</th><th id="end" data-kxed-actions-width style="position:sticky;inset-inline-end:calc(0px + var(--kxed-table-actions-width, 0px))">Total</th><th id="actions" data-kxed-table-actions style="position:sticky;inset-inline-end:calc(0px);width:max-content">Actions</th></tr></thead>
    <tbody><tr><td>a</td><td>1</td><td style="width:max-content"><button id="grow" type="button" style="width:60px">Edit</button></td></tr></tbody></table>
  </div>`

test('kxedScrollShadow writes the measured row actions width for end-fixed columns', async () => {
  await within(ACTIONS_TABLE, async (page) => {
    const offsets = () => page.evaluate(() => [document.getElementById('actions').getBoundingClientRect().width, parseFloat(getComputedStyle(document.getElementById('end')).insetInlineEnd)])
    await page.waitForFunction(() => getComputedStyle(document.getElementById('region')).getPropertyValue('--kxed-table-actions-width') !== '')
    const [width, inset] = await offsets()
    assert.ok(width >= 60, `actions column ${width}`)
    assert.ok(Math.abs(inset - width) < 0.5, `${inset} beside ${width}`)
    await page.evaluate(() => (document.getElementById('grow').style.width = '700px'))
    await page.waitForFunction(() => parseFloat(getComputedStyle(document.getElementById('end')).insetInlineEnd) >= 700)
    const [grown, moved] = await offsets()
    assert.ok(Math.abs(moved - grown) < 0.5, `${moved} beside ${grown}`)
    await page.evaluate((html) => window.Kxed.patchDomTree(document.getElementById('region'), html.replace('width:60px', 'width:700px')), ACTIONS_TABLE.trim())
    await nextFrame(page)
    const [morphed, kept] = await offsets()
    assert.ok(Math.abs(kept - morphed) < 0.5 && kept >= 700, `${kept} beside ${morphed} after morph`)
  })
})

const SIDEBAR = `
  <div id="layout" data-kxed-sidebar="open" x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-on:keydown.tab.window="trap($event)" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
    <button id="toggle" type="button" x-ref="toggle" x-on:click="toggle()">menu</button>
    <aside x-ref="sidebar" x-on:click="closeOnLink($event)"><a id="first" href="#a">a</a><a id="last" href="#b">b</a></aside>
  </div>`

test.each([320, 390, 600])('窄屏侧栏没有可聚焦内容时，两个方向的 Tab 都留在抽屉中（%ipx）', async (width) => {
  await within(
    SIDEBAR,
    async (page) => {
      await page.waitForFunction(() => document.querySelector('#layout')?.dataset.kxedSidebarReady === 'true')
      await page.locator('aside').evaluate((panel) => panel.replaceChildren())
      await page.click('#toggle')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'open')
      await page.evaluate(() => {
        window.tabCanceled = []
        window.addEventListener('keydown', (event) => {
          if (event.key === 'Tab') window.tabCanceled.push(event.defaultPrevented)
        })
      })
      await page.keyboard.press('Tab')
      await page.keyboard.press('Shift+Tab')
      assert.deepEqual(await page.evaluate(() => window.tabCanceled), [true, true])
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.activeElement?.id === 'toggle')
    },
    { viewport: { width, height: 700 } },
  )
})

test('kxedSidebar is a drawer with a focus trap on narrow screens and a stored preference on wide screens', async () => {
  await within(
    SIDEBAR,
    async (page) => {
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'closed')
      await page.waitForFunction(() => document.querySelector('#layout')?.dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await page.waitForFunction(() => document.activeElement?.id === 'first')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'open')
      await page.keyboard.press('Shift+Tab')
      assert.equal(await page.evaluate(() => document.activeElement.id), 'last')
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.activeElement?.id === 'toggle')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'closed')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-sidebar'), 'open', 'the drawer never changes the desktop fold preference')
      assert.equal(await page.evaluate(() => localStorage.getItem('kxed-sidebar')), null)
    },
    { viewport: { width: 375, height: 700 } },
  )
  await within(SIDEBAR, async (page) => {
    assert.equal(await page.getAttribute('#layout', 'data-kxed-sidebar'), 'open')
    await page.click('#toggle')
    await nextFrame(page)
    assert.equal(await page.getAttribute('#layout', 'data-kxed-sidebar'), 'collapsed')
    assert.equal(await page.evaluate(() => localStorage.getItem('kxed-sidebar')), 'collapsed')
  })
})

test('kxedSearch moves the active option within the rendered options and activates it on Enter', async () => {
  const body = `<div x-data="{picked:''}"><div x-data="kxedSearch({open:false})" x-on:click.outside="close()"><input id="q" x-on:input="reset()" x-on:keydown.arrow-down.prevent="next()" x-on:keydown.arrow-up.prevent="previous()" x-on:keydown.enter.prevent="activate()" x-bind:aria-expanded="open"><div x-ref="panel" x-show="open"><button role="option" type="button" x-on:click="picked = 'a'">a</button><button role="option" type="button" x-on:click="picked = 'b'">b</button></div></div><p id="picked" x-text="picked"></p></div>`
  await within(body, async (page) => {
    await page.fill('#q', 'x')
    assert.equal(await page.getAttribute('#q', 'aria-expanded'), 'true')
    for (const key of ['ArrowDown', 'ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowDown']) await page.keyboard.press(key)
    await page.keyboard.press('Enter')
    assert.equal(await page.textContent('#picked'), 'b')
  })
})

test('kxedSearch closes an open panel on Escape without clearing the search input or closing an outer dialog', async () => {
  const body = `<div id="outer" x-data="{modal:true}" x-on:keydown.escape="modal = false"><div x-data="kxedSearch({open:false})" x-on:keydown.escape="escape($event)"><input id="q" type="search" x-bind:aria-activedescendant="activeId()" x-on:input="reset()" x-on:keydown.arrow-down.prevent="next()" x-on:keydown.home.prevent="first()" x-on:keydown.end.prevent="last()"><div id="panel" x-ref="panel" x-show="open"><a id="hit-0" role="option" href="#a">a</a><a id="hit-1" role="option" href="#b">b</a></div></div></div>`
  await within(body, async (page) => {
    await page.fill('#q', 'ab')
    await page.keyboard.press('End')
    assert.equal(await page.getAttribute('#q', 'aria-activedescendant'), 'hit-1')
    await page.keyboard.press('Home')
    assert.equal(await page.getAttribute('#q', 'aria-activedescendant'), 'hit-0')
    await page.keyboard.press('Escape')
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), false)
    assert.equal(await page.getAttribute('#q', 'aria-activedescendant'), null)
    assert.equal(await value(page, '#q'), 'ab')
    assert.equal(await page.evaluate(() => window.Alpine.$data(document.getElementById('outer')).modal), true)
    await page.keyboard.press('Escape')
    assert.equal(await value(page, '#q'), '', 'a closed panel leaves Escape to the browser')
    assert.equal(await page.evaluate(() => window.Alpine.$data(document.getElementById('outer')).modal), false)
  })
})

// 结果晚于 Escape 到达：服务端按有结果渲染 open:true，morph 改写 x-data 后面板仍保持用户的收起，下一次输入才重新打开。
test('kxedSearch keeps a panel dismissed before the results arrive closed after the results morph in', async () => {
  const shell = (open, results) => `<div id="search" x-data="kxedSearch({open:${open}})" x-on:keydown.escape="escape($event)" x-on:click.outside="close()"><input id="q" type="search" x-on:input="reset()" x-on:focus="show()"><div id="panel" x-ref="panel" x-show="open">${results}</div></div>`
  await within(`<div id="host">${shell(false, '')}</div>`, async (page) => {
    const morph = (html) => page.evaluate((next) => window.Kxed.patchDomTree(document.getElementById('search'), next), html)
    await page.fill('#q', 'ab')
    await page.keyboard.press('Escape')
    await morph(shell(true, '<a role="option" href="#a">a</a>'))
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), false)
    await page.type('#q', 'c')
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), true)
    await morph(shell(true, '<a role="option" href="#b">b</a>'))
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), true)
  })
})

test('kxedUploadStatus follows only its own field through the runtime upload events', async () => {
  const body = `<div id="status" x-data="kxedUploadStatus({field:'field:avatar'})" x-on:kxed:upload-started.dot.window="receive($event)" x-on:kxed:upload-progress.dot.window="receive($event)" x-on:kxed:upload-completed.dot.window="receive($event)" x-on:kxed:upload-failed.dot.window="receive($event)" x-bind:data-failed="failed"><span id="progress" x-text="uploading ? progress + '%' : 'idle'"></span></div>`
  await within(body, async (page) => {
    const emit = (name, detail) => page.evaluate(([type, payload]) => window.dispatchEvent(new CustomEvent('kxed:' + type, { detail: payload })), [name, detail])
    await emit('upload.started', { field: 'field:avatar' })
    await emit('upload.progress', { field: 'field:avatar', percent: 40 })
    await emit('upload.progress', { field: 'field:other', percent: 90 })
    assert.equal(await page.textContent('#progress'), '40%')
    await emit('upload.failed', { field: 'field:avatar' })
    assert.equal(await page.textContent('#progress'), 'idle')
    assert.equal(await page.getAttribute('#status', 'data-failed'), 'true')
  })
})

test('kxedTagsInput closes the draft with the separator, drops duplicates and respects the maximum', async () => {
  const body = `<input id="tags" x-data="kxedTagsInput({keys:['Enter', ','], separator:',', max:2, unique:true})" x-on:keydown="keydown($event)"><p id="events" x-data="{count:0}" x-on:input.document="count = count + 1" x-text="count"></p>`
  await within(body, async (page) => {
    await page.fill('#tags', 'rust')
    await page.keyboard.press('Enter')
    assert.equal(await value(page, '#tags'), 'rust,')
    await page.keyboard.type('rust')
    await page.keyboard.press(',')
    assert.equal(await value(page, '#tags'), 'rust,')
    await page.keyboard.type('go')
    await page.keyboard.press('Enter')
    assert.equal(await value(page, '#tags'), 'rust,go')
  })
})

test('kxedTagsInput accepts the draft when the input loses focus', async () => {
  const body = `<input id="tags" x-data="kxedTagsInput({keys:['Enter'], separator:','})" x-on:blur="blur($event)">`
  await within(body, async (page) => {
    await page.fill('#tags', 'rust')
    await page.locator('#tags').blur()
    assert.equal(await value(page, '#tags'), 'rust,')
  })
})

test('kxedMarkdown wraps the selection and emits a bubbling input', async () => {
  const body = `
    <div x-data="kxedMarkdown()"><button id="bold" type="button" data-kxed-md-before="**" data-kxed-md-after="**" data-kxed-md-mode="wrap" x-on:mousedown.prevent="" x-on:click="insert($event)">B</button><button id="quote" type="button" data-kxed-md-before="> " data-kxed-md-after="" data-kxed-md-mode="line" x-on:click="insert($event)">Q</button><textarea id="md" x-ref="mdEditor">hello world</textarea></div>
    <p id="inputs" x-data="{seen:''}" x-on:input.document="seen = seen + $event.target.id + ' '" x-text="seen"></p>`
  await within(body, async (page) => {
    await page.evaluate(() => document.getElementById('md').setSelectionRange(0, 5))
    await page.click('#bold')
    assert.equal(await value(page, '#md'), '**hello** world')
    await page.click('#quote')
    assert.equal(await value(page, '#md'), '> **hello** world')
    assert.equal(await page.textContent('#inputs'), 'md md ')
  })
})

test('kxedCodeEditor highlights once Prism loads after Alpine, indents with Tab and repaints after a morph', async () => {
  const body = `<div id="editor" x-data="kxedCodeEditor({tab:'  '})"><pre x-ref="gutter"></pre><pre><code x-ref="code"></code></pre><textarea id="code" x-ref="input" x-on:input="paint()" x-on:keydown.tab="indent($event)">a\nb</textarea></div>`
  const prism = { type: 'text/javascript', body: 'window.Prism = { highlightElement: function (element) { element.setAttribute("data-highlighted", element.textContent) } }' }
  const options = { application: '<script defer src="/prism.js"></script>', files: { '/prism.js': prism } }
  await within(
    body,
    async (page) => {
      await page.waitForFunction(() => document.querySelector('[x-ref=gutter]').textContent === '1\n2')
      await page.waitForFunction(() => document.querySelector('[x-ref=code]').getAttribute('data-highlighted') === 'a\nb')
      await page.focus('#code')
      await page.evaluate(() => document.getElementById('code').setSelectionRange(0, 0))
      await page.keyboard.press('Tab')
      assert.equal(await value(page, '#code'), '  a\nb')
      assert.equal(await page.textContent('[x-ref=code]'), '  a\nb')
      await page.keyboard.press('Shift+Tab')
      assert.equal(await value(page, '#code'), 'a\nb')
      await page.evaluate(() => {
        document.querySelector('[x-ref=code]').textContent = 'stale'
        window.dispatchEvent(new CustomEvent('kxed:morph.updated', { detail: { element: document.body } }))
      })
      assert.equal(await page.textContent('[x-ref=code]'), 'a\nb')
    },
    options,
  )
})
