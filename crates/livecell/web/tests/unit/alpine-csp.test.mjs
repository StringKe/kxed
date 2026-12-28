import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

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

const text = (page, selector) => page.locator(selector).textContent()

test('runtime registers magics and window.$kxed at alpine:init so expressions can reach them under script-src self', async () => {
  const body = `
    <p id="kxed" x-data="{}" x-text="$kxed.theme.mode"></p>
    <p id="set" x-data="{}" x-init="$set('profile.name', 'Ada')" x-text="$get('profile.name')"></p>
    <p id="theme" x-data="{mode: $theme.mode}" x-init="mode = $theme.set('dark')" x-text="mode"></p>
    <p id="component" x-data="kxedDisclosure({open:true})" x-text="open.toString()"></p>`
  await within(body, async (page) => {
    assert.equal(await text(page, '#kxed'), 'system')
    assert.equal(await text(page, '#set'), 'Ada')
    assert.equal(await text(page, '#theme'), 'dark')
    assert.equal(await page.evaluate(() => document.documentElement.getAttribute('data-kxed-theme')), 'dark')
    assert.equal(await text(page, '#component'), 'true')
    assert.equal(await page.evaluate(() => typeof window.$kxed.send), 'function')
    assert.equal(await page.evaluate(() => window.__kxedRuntime), true)
  })
})

test('the CSP expression subset used by SDUI templates evaluates in the real build', async () => {
  const body = `
    <p id="includes" x-data="{search:'b'}" x-text="'abc'.toLowerCase().includes(search)"></p>
    <p id="ternary" x-data="{open:true}" x-text="open ? ['Hide','Show'][0] : ['Hide','Show'][1]"></p>
    <p id="concat" x-data="{progress:40}" x-text="progress + '%'"></p>
    <p id="closest" class="pick" x-data="{open:true}" x-init="open = $el.closest('.pick') ? false : open" x-text="open"></p>
    <p id="member" x-data="{active:1}" x-text="$refs.list.querySelectorAll('i')[active].textContent"><span x-ref="list"><i>a</i><i>b</i></span></p>
    <p id="literal" x-data="{value:{&quot;$toggle&quot;:&quot;k&quot;}}" x-text="value['$toggle']"></p>
    <p id="newline" x-data="{value:'a\\nb'}" x-text="value.split('\\n').length"></p>
    <button id="toggle" type="button" x-data="{open:false}" x-on:mousedown.prevent="" x-on:click="open = !open" x-bind:aria-expanded="open ? 'true' : 'false'">t</button>`
  await within(body, async (page) => {
    assert.equal(await text(page, '#includes'), 'true')
    assert.equal(await text(page, '#ternary'), 'Hide')
    assert.equal(await text(page, '#concat'), '40%')
    assert.equal(await text(page, '#closest'), 'false')
    assert.equal(await text(page, '#member'), 'b')
    assert.equal(await text(page, '#literal'), 'k')
    assert.equal(await text(page, '#newline'), '2')
    await page.click('#toggle')
    assert.equal(await page.getAttribute('#toggle', 'aria-expanded'), 'true')
  })
})

test('expressions outside the subset fail loudly instead of evaluating', async () => {
  const opened = await openPage(browser, `<p x-data="{}" x-text="Math.max(1, 2)"></p><p x-data="{a:null}" x-text="a?.b"></p><p x-data="{}" x-init="window.$kxed.send('x')"></p>`)
  try {
    const failures = await opened.failures()
    assert.ok(
      failures.some((failure) => failure.includes('Undefined variable: Math')),
      failures.join('\n'),
    )
    assert.ok(
      failures.some((failure) => failure.includes('CSP Parser Error')),
      failures.join('\n'),
    )
    assert.ok(
      failures.some((failure) => failure.includes('Undefined variable: window')),
      failures.join('\n'),
    )
    assert.ok(!failures.some((failure) => failure.startsWith('csp:')), failures.join('\n'))
  } finally {
    await opened.close()
  }
})

test('Kxed.patchDomTree keeps component state under the CSP build and runtime starts once', async () => {
  const body = `<div id="host"><div id="box" x-data="kxedDisclosure()"><button id="open" type="button" x-on:click="toggle()">o</button><span id="state" x-text="open"></span></div></div>`
  await within(
    body,
    async (page) => {
      await page.click('#open')
      await page.evaluate(() => {
        const host = document.getElementById('host')
        window.Kxed.patchDomTree(host, '<div id="host"><div id="box" x-data="kxedDisclosure()"><button id="open" type="button" x-on:click="toggle()">o</button><span id="state" x-text="open"></span><em>added</em></div></div>')
      })
      await nextFrame(page)
      assert.equal(await text(page, '#state'), 'true')
      assert.equal(await page.locator('em').count(), 1)
      assert.equal(await page.evaluate(() => document.querySelectorAll('script[src="/runtime.js"]').length), 2)
    },
    { head: '<script defer src="/runtime.js"></script>' },
  )
})

test('kxedCheckboxBulk toggles group values and updates label under Alpine CSP', async () => {
  const optsA = JSON.stringify({
    field: 'abilities',
    values: ['orders:read', 'orders:write'],
    selectAllLabel: '全选',
    deselectAllLabel: '取消全选',
  }).replace(/"/g, '&quot;')
  const optsB = JSON.stringify({
    field: 'abilities',
    values: ['users:read'],
    selectAllLabel: '全选',
    deselectAllLabel: '取消全选',
  }).replace(/"/g, '&quot;')
  const body = `
    <div x-data="{}" x-init="$set('abilities', ['users:read'])">
      <button id="bulk-a" type="button" x-data="kxedCheckboxBulk(${optsA})" x-on:click="toggle()" x-text="label()">全选</button>
      <button id="bulk-b" type="button" x-data="kxedCheckboxBulk(${optsB})" x-on:click="toggle()" x-text="label()">取消全选</button>
      <span id="val" x-text="($get('abilities') || []).join(',')"></span>
    </div>`
  await within(body, async (page) => {
    assert.equal(await text(page, '#bulk-a'), '全选')
    assert.equal(await text(page, '#bulk-b'), '取消全选')
    const active = new Set(['b'])
    const groups = { a: ['orders:read', 'orders:write'], b: ['users:read'] }
    for (const id of ['a', 'a', 'b', 'a', 'b', 'a', 'b']) {
      await page.click('#bulk-' + id)
      if (active.has(id)) active.delete(id)
      else active.add(id)
      assert.equal(
        await text(page, '#val'),
        Array.from(active)
          .flatMap((key) => groups[key])
          .join(','),
      )
      for (const group of Object.keys(groups)) assert.equal(await text(page, '#bulk-' + group), active.has(group) ? '取消全选' : '全选')
    }
  })
})

test('kxedSearch renders platform shortcut label under strict Alpine CSP without regex errors', async () => {
  const keys = Array.from({ length: 11 }, (_, i) => String.fromCharCode(65 + i))
  const body = `
    <div x-data="kxedSearch({open: false})">
      <input x-ref="input" type="search">
      ${keys.map((key) => `<span x-text="shortcutLabel('⌘${key}', 'Ctrl ${key}')"></span>`).join('')}
    </div>`
  for (const [platform, expected] of [
    ['MacIntel', '⌘'],
    ['Win32', 'Ctrl '],
    ['Linux x86_64', 'Ctrl '],
  ]) {
    await within(
      body,
      async (page) => {
        assert.deepEqual(
          await page.$$eval('span[x-text]', (labels) => labels.map((label) => label.textContent)),
          keys.map((key) => expected + key),
          platform,
        )
      },
      {
        init: `Object.defineProperty(navigator, 'platform', { configurable: true, get: () => ${JSON.stringify(platform)} })`,
      },
    )
  }
})
