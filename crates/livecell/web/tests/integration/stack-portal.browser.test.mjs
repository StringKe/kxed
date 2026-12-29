import assert from 'node:assert/strict'
import { afterAll, beforeAll, expect, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage, reaches } from '#tests/real-browser'

let browser
let components
let widgets

beforeAll(async () => {
  browser = await launchBrowser()
  components = await bundle('src/entries/sdui-components.ts')
  widgets = await bundle('src/entries/form-widgets.ts')
})

afterAll(async () => {
  await browser?.close()
})

const asset = {
  kind: 'script',
  key: 'script:file:assets/kxed-sdui-components.js:0123456789abcdef',
  source: { kind: 'file', url: 'assets/0123456789abcdef/kxed-sdui-components.js' },
  order: 'before_alpine',
  defer: true,
  module: false,
}

function drawerRegion(open) {
  return `<div id="lc-b" data-livecell-id="b">
    <div x-data="kxedDrawer({path:'$drawer.edit'})" x-effect="kxedSync()">
      <input type="hidden" value="${open}" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.edit">
      <button id="open" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">Edit</button>
      <div class="kxed-drawer" x-show="kxedOpen()">
        <section id="drawer" tabindex="-1" role="dialog" aria-modal="true" x-ref="kxedDrawerPanel" x-on:keydown.escape.window="kxedEscape($event)">
          <span id="status">${open ? 'updated' : 'initial'}</span>
          <div x-data="kxedDisclosure()" x-on:keydown.escape.window="escape($event)">
            <button id="confirm" x-ref="trigger" x-on:click="show('first')">Confirm</button>
            <div id="modal" class="kxed-modal" role="dialog" aria-modal="true" x-ref="panel" x-show="open"><button id="ok">OK</button></div>
          </div>
        </section>
      </div>
    </div>
  </div>`
}

for (const cold of [false, true]) {
  test(`drawer and nested modal share the runtime stack through morph and Escape when components load ${cold ? 'on navigation' : 'before runtime'}`, async () => {
    const body = `<main data-livecell-bundles="sdui-components:0123456789abcdef" data-livecell-page="${cold ? 'a' : 'b'}" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-push="none" data-livecell-revision="0">
      ${cold ? '<div id="lc-a" data-livecell-id="a">Home</div>' : drawerRegion(false)}
    </main>`
    const script = `<script defer src="/live/${asset.source.url}" data-kxed-asset="${asset.key}" data-kxed-asset-order="${asset.order}"></script>`
    const capabilities = { protocol: 1, transport: ['get', 'post'] }
    const { page, failures, close } = await openPage(browser, body, {
      runtime: false,
      head: (cold ? '' : script) + '<script defer src="/runtime.js"></script>',
      files: {
        '/live': { type: 'application/json', body: JSON.stringify(capabilities) },
        [`/live/${asset.source.url}`]: { type: 'text/javascript', body: components },
      },
    })
    try {
      await page.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
        const request = route.request().postDataJSON()
        const navigate = request.kind === 'navigate'
        const effects = [{ kind: 'morph', target: request.page, html: drawerRegion(!navigate) }]
        if (navigate) effects.push({ kind: 'navigate', url: '/b' })
        return route.fulfill({ json: { version: 1, page: 'b', connection: 'c2', csrf: 't2', revision: navigate ? 0 : 1, event_id: request.event_id, assets: [asset], effects } })
      })
      if (cold) await page.evaluate(() => window.$kxed.navigate('/b'))
      await page.click('#open')
      await reaches(page, '', 'confirm')
      await page.evaluate(() => window.$kxed.request.call('refresh'))
      await reaches(page, '', 'confirm')
      assert.equal(await page.locator('[data-kxed-portal] #status').textContent(), 'updated')
      assert.equal(await page.locator('#drawer').count(), 1)
      await page.click('#confirm')
      await reaches(page, '', 'ok')
      assert.equal(await page.locator('.kxed-drawer').evaluate((drawer) => drawer.inert), true)
      await page.keyboard.press('Escape')
      await reaches(page, '', 'confirm')
      await reaches(page, '#modal', false)
      await reaches(page, '#drawer', true)
      await page.keyboard.press('Escape')
      await reaches(page, '', 'open')
      await reaches(page, '#drawer', false)
      assert.equal(await page.locator('main').evaluate((main) => main.inert), false)
      assert.equal(await page.locator('script[src$="/kxed-sdui-components.js"]').count(), 1)
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })
}

for (const native of [true, false]) {
  test(`a focused input keeps focus and selection when a morph moves its drawer ${native ? 'with' : 'without'} moveBefore`, async () => {
    const region = (status) => drawerRegion(false).replace('<span id="status">initial</span>', `<span id="status">${status}</span><input id="name" value="hello world">`)
    const body = `<main data-livecell-bundles="sdui-components:0123456789abcdef" data-livecell-page="b" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-push="none" data-livecell-revision="0">${region('initial')}</main>`
    const { page, failures, close } = await openPage(browser, body, {
      runtime: false,
      head: `<script defer src="/live/${asset.source.url}" data-kxed-asset="${asset.key}" data-kxed-asset-order="${asset.order}"></script><script defer src="/runtime.js"></script>`,
      files: {
        '/live': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
        [`/live/${asset.source.url}`]: { type: 'text/javascript', body: components },
      },
    })
    try {
      await page.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fallback()
        const request = route.request().postDataJSON()
        return route.fulfill({ json: { version: 1, page: 'b', connection: 'c2', csrf: 't2', revision: 1, event_id: request.event_id, assets: [asset], effects: [{ kind: 'morph', target: request.page, html: region('updated') }] } })
      })
      if (!native) await page.evaluate(() => delete Element.prototype.moveBefore)
      await page.click('#open')
      await page.locator('[data-kxed-portal] #name').focus()
      const input = await page.evaluateHandle(() => {
        const node = document.querySelector('#name')
        node.setSelectionRange(2, 7)
        window.__blurred = 0
        node.addEventListener('focusout', () => window.__blurred++)
        return node
      })
      await page.evaluate(() => window.$kxed.request.call('refresh'))
      await expect.poll(() => page.textContent('[data-kxed-portal] #status')).toBe('updated')
      await reaches(page, '', 'name')
      assert.deepEqual(await input.evaluate((node) => [document.activeElement === node, node.selectionStart, node.selectionEnd]), [true, 2, 7])
      // 原子移动连 focusout 都不触发；退回路径靠补焦点的微任务，期间会失焦一次。
      if (await page.evaluate(() => 'moveBefore' in Element.prototype)) assert.equal(await page.evaluate(() => window.__blurred), 0)
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })
}

const widget = {
  key: 'script:file:assets/kxed-form-widgets.js:fedcba9876543210',
  source: { url: 'assets/fedcba9876543210/kxed-form-widgets.js' },
}

const tags = (id) => `<input id="${id}" x-data="kxedTagsInput({keys:['Enter'],separator:','})" x-on:keydown="keydown($event)">`
const ready = (page, item) => page.locator(`script[data-kxed-asset="${item.key}"][data-kxed-ready]`)

async function openComponents(fields, scripts, loaded) {
  const body = `<main data-livecell-bundles="sdui-components:0123456789abcdef form-widgets:fedcba9876543210" data-livecell-endpoint="/live">${fields}</main>`
  const code = (item) => (item === widget ? widgets : components)
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<script defer src="/runtime.js"></script>' + scripts.map((item) => `<script defer src="/live/${item.source.url}" data-kxed-asset="${item.key}" data-kxed-asset-order="before_alpine"></script>`).join(''),
    files: Object.fromEntries(scripts.map((item) => ['/live/' + item.source.url, { type: 'text/javascript', body: item === loaded ? code(item) : '' }])),
  })
  for (const item of scripts) await opened.page.route('**/' + item.source.url, (route) => route.fulfill({ contentType: 'text/javascript', body: code(item) }))
  return opened
}

test('a failed form bundle retries on focus and keeps the original input and its value', async () => {
  for (const count of [1, 2, 4]) {
    const fields = Array.from({ length: count }, (_, i) => tags(`tags-${i}`)).join('') + '<span id="picker" x-data="kxedPicker({search:\'typed\'})" x-text="search"></span>'
    const { page, close, failures } = await openComponents(fields, [widget])
    try {
      for (let index = count - 1; index >= 0; index--) {
        const id = `tags-${index}`
        const input = page.locator('#' + id)
        const original = await input.elementHandle()
        const value = `first-${index}`
        await input.fill(value)
        await expect.poll(() => ready(page, widget).count(), { timeout: 2200 }).toBe(1)
        await reaches(page, '', id)
        assert.ok(await original.evaluate((node) => document.activeElement === node))
        await page.keyboard.press('Enter')
        assert.equal(await input.inputValue(), value + ',')
        assert.equal(await page.textContent('#picker'), 'typed')
      }
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  }
})

for (const [picker, field, option, expected] of [
  ['custom-select', '<input id="value" type="hidden" data-kxed-select-input><span data-kxed-select-label></span>', 'role="option" data-kxed-value="oak"', 'oak'],
  ['color-picker', '<input id="value" class="kxed-color-input">', 'data-kxed-color-swatch="#112233"', '#112233'],
  ['time-picker', '<div class="kxed-input-wrap"><input id="value" type="text" hidden data-kxed-carrier></div>', 'data-kxed-time-preset="12:30"', '12:30'],
  ['date-picker', '<div class="kxed-input-wrap"><input id="value" type="text" hidden data-kxed-carrier></div>', 'data-kxed-time-preset="2026-04-10"', '2026-04-10'],
]) {
  test(`${picker} retries its directives on pointerdown without deferring or replacing the working Alpine picker`, async () => {
    const fields = `<div data-livecell-${picker} x-data="kxedPicker()">
      ${field}
      <button id="toggle" x-on:click="toggle()" x-bind:aria-expanded="open">Open</button>
      <div x-show="open"><button id="choice" ${option}>Pick</button></div>
    </div>`
    const { page, close, failures } = await openComponents(fields, [widget, asset], widget)
    try {
      assert.equal(await page.getAttribute('#toggle', 'aria-expanded'), 'false')
      assert.equal(await ready(page, asset).count(), 0)
      await page.dispatchEvent('#toggle', 'pointerdown')
      await ready(page, asset).waitFor({ state: 'attached' })
      await page.click('#toggle')
      await page.click('#choice')
      assert.equal(await page.inputValue('#value'), expected)
      assert.equal(await page.locator('script[src$="/kxed-form-widgets.js"]').count(), 1)
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })
}

test('one focus inside two failed bundles retries both, then initializes the original child within the parent scope', async () => {
  const fields = `<div x-data="kxedPicker({search:'parent'})"><div x-data="kxedDisclosure()"><span id="scope" x-text="search"></span>${tags('nested')}</div></div>`
  const { page, close, failures } = await openComponents(fields, [asset, widget])
  try {
    await page.fill('#nested', 'draft')
    for (const item of [asset, widget]) await ready(page, item).waitFor({ state: 'attached' })
    assert.equal(await page.textContent('#scope'), 'parent')
    await page.keyboard.press('Enter')
    assert.equal(await page.inputValue('#nested'), 'draft,')
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

for (const first of [asset, widget]) {
  for (const loaded of [false, true]) {
    test(`${first.source.url} registers ${loaded ? 'initially' : 'on retry'} without releasing the other group in a nested tree`, async () => {
      const second = first === asset ? widget : asset
      const fields = `${tags('single')}<div x-data="kxedDisclosure()">
        <button id="toggle" x-on:click="toggle()" x-text="open"></button>
        ${tags('nested')}
      </div>`
      const { page, close, failures } = await openComponents(fields, [asset, widget], loaded ? first : undefined)
      try {
        if (first === widget) {
          await page.fill('#single', 'hello')
          await ready(page, widget).waitFor({ state: 'attached' })
          await page.keyboard.press('Enter')
          assert.equal(await page.inputValue('#single'), 'hello,')
        } else {
          if (!loaded) await page.dispatchEvent('#toggle', 'pointerdown')
          await ready(page, asset).waitFor({ state: 'attached' })
          await page.click('#toggle')
          assert.equal(await page.textContent('#toggle'), 'true')
        }
        assert.equal(await ready(page, second).count(), 0)
        assert.deepEqual(await failures(), [])
        await page.fill('#nested', 'second')
        await ready(page, second).waitFor({ state: 'attached' })
        await reaches(page, '', 'nested')
        await page.keyboard.press('Enter')
        assert.equal(await page.inputValue('#nested'), 'second,')
        await page.click('#toggle')
        assert.equal(await page.textContent('#toggle'), first === widget ? 'true' : 'false')
        for (const item of [first, second]) assert.equal(await ready(page, item).count(), 1)
        assert.deepEqual(await failures(), [])
      } finally {
        await close()
      }
    })
  }
}
