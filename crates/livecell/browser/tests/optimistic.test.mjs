import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run) {
  const entry = await bundle('browser/tests/support/local-first-entry.mjs')
  const opened = await openPage(browser, body, { runtime: false, application: '<script defer src="/local.js"></script>', files: { '/local.js': { type: 'text/javascript', body: entry } } })
  try {
    await opened.page.waitForFunction(() => window.kxedLocal !== undefined)
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const option = (id, action, params, extra = '') => `<button id="${id}" type="button" role="option" aria-selected="false" data-livecell-click="${action}" data-livecell-params='${JSON.stringify(params)}' data-livecell-label="${id.toUpperCase()}" ${extra}>${id}</button>`
const calls = (page) => page.evaluate(() => window.kxedLocal.calls.length)
const settle = (page, index, outcome) => page.evaluate(([at, how]) => (how === 'reject' ? window.kxedLocal.calls[at].reject(new Error('failed')) : window.kxedLocal.calls[at].resolve({})), [index, outcome])

const statusBody = `
  <form>
    <input id="status" type="hidden" data-livecell-bind="field:status" value="a">
    <span id="label" data-livecell-selected-label="status">A</span>
    ${option('a', '$field.select', ['status', 'a'])}${option('b', '$field.select', ['status', 'b'])}
  </form>`

const status = (page) =>
  page.evaluate(() => ({
    value: document.getElementById('status').value,
    label: document.getElementById('label').textContent,
    selected: ['a', 'b'].map((id) => document.getElementById(id).getAttribute('aria-selected') + '/' + document.getElementById(id).dataset.livecellSelected),
    seen: window.kxedLocal.fields.get('status'),
  }))

test('select writes carrier, option state and label before the command answers and rolls back when it fails', async () => {
  await within(statusBody, async (page) => {
    await page.click('#b')
    assert.deepEqual(await status(page), { value: 'b', label: 'B', selected: ['false/false', 'true/true'], seen: 'b' })
    assert.equal(await calls(page), 1)
    await settle(page, 0, 'reject')
    assert.deepEqual(await status(page), { value: 'a', label: 'A', selected: ['false/undefined', 'false/undefined'], seen: 'a' })
  })
})

test('an accepted select stays and a morph that is older than the click does not undo it', async () => {
  await within(statusBody, async (page) => {
    await page.click('#b')
    await page.evaluate(() => {
      document.getElementById('status').value = 'a'
      document.getElementById('label').textContent = 'A'
      window.kxedLocal.hooks.emit('morph.updated', {})
    })
    assert.equal((await status(page)).value, 'b')
    assert.equal((await status(page)).label, 'B')
    await settle(page, 0, 'resolve')
    assert.equal((await status(page)).value, 'b')
  })
})

test('once the answer for a click has morphed in, the server value wins and a later failure restores nothing', async () => {
  await within(statusBody, async (page) => {
    await page.click('#b')
    await page.evaluate(() => {
      window.kxedLocal.calls[0].tag.respond()
      document.getElementById('status').value = 'a'
      window.kxedLocal.hooks.emit('morph.updated', {})
    })
    assert.equal((await status(page)).value, 'a')
    await settle(page, 0, 'reject')
    assert.equal((await status(page)).value, 'a')
  })
})

test('opting out sends the command only, and a busy option still queues its click', async () => {
  const body = `<form><input id="status" type="hidden" data-livecell-bind="field:status" value="a">${option('b', '$field.select', ['status', 'b'], 'data-livecell-optimistic="false"')}${option('c', '$field.select', ['status', 'c'])}${option('save', 'save', [])}</form>`
  await within(body, async (page) => {
    await page.click('#b')
    assert.equal(await page.evaluate(() => document.getElementById('status').value), 'a')
    assert.equal(await calls(page), 1)
    await page.evaluate(() => {
      for (const id of ['c', 'save']) document.getElementById(id).dataset.kxedBusy = 'true'
    })
    await page.click('#c')
    await page.click('#save')
    assert.equal(await calls(page), 2, 'the busy optimistic option queued, the busy plain action was swallowed')
    assert.equal(await page.evaluate(() => document.getElementById('status').value), 'c')
  })
})

test('toggle flips membership per click and the command carries the toggle instead of the written value', async () => {
  const body = `<form><input id="tags" type="hidden" data-livecell-bind="field:tags" data-livecell-value="array" value="x">${option('x', '$field.toggle', ['tags', 'x'])}${option('y', '$field.toggle', ['tags', 'y'])}</form>`
  await within(body, async (page) => {
    await page.evaluate(() => document.getElementById('tags').dispatchEvent(new Event('input', { bubbles: true })))
    await page.click('#y')
    await page.click('#x')
    assert.equal(await page.evaluate(() => document.getElementById('tags').value), 'y')
    assert.deepEqual(await page.evaluate(() => window.kxedLocal.calls.map((call) => [call.params, call.updates])), [
      [['tags', 'y'], []],
      [['tags', 'x'], []],
    ])
    await settle(page, 0, 'reject')
    await settle(page, 1, 'reject')
    assert.equal(await page.evaluate(() => document.getElementById('tags').value), 'x')
  })
})

test('an exclusive option clears the others and any other option clears it', async () => {
  const toggle = (value) => option(value, '$field.toggle', ['tags', value, ['all']])
  const body = `<form><input id="tags" type="hidden" data-livecell-bind="field:tags" data-livecell-value="array" value="x">${toggle('all')}${toggle('x')}${toggle('y')}</form>`
  await within(body, async (page) => {
    const pick = async (id) => {
      await page.click(`#${id}`)
      return page.evaluate(() => [document.getElementById('tags').value, [...document.querySelectorAll('button[aria-selected="true"], button[data-livecell-selected="true"]')].map((button) => button.id)])
    }
    assert.deepEqual(await pick('y'), ['x,y', ['x', 'y']])
    assert.deepEqual(await pick('all'), ['all', ['all']])
    assert.deepEqual(await pick('x'), ['x', ['x']])
  })
})

test('date keeps the time already on the field and falls back to the time in the params', async () => {
  const body = `<input id="at" type="hidden" data-livecell-bind="field:at" value="2026-01-01T09:30">${option('d', '$field.date', ['at', '2026-02-03', '18:00'])}<input id="bare" type="hidden" data-livecell-bind="field:bare" value="">${option('e', '$field.date', ['bare', '2026-02-03', '18:00'])}`
  await within(body, async (page) => {
    await page.click('#d')
    await page.click('#e')
    assert.deepEqual(await page.evaluate(() => [document.getElementById('at').value, document.getElementById('bare').value]), ['2026-02-03T09:30', '2026-02-03T18:00'])
  })
})

test('an update writes its value into the carrier and moves the pressed state, and a control update is never swallowed while busy', async () => {
  const body = `<input id="view" type="hidden" data-livecell-bind="field:view" value="list">
    <button id="list" type="button" aria-pressed="true" data-livecell-update="field:view" data-livecell-update-value='"list"'>l</button>
    <button id="grid" type="button" aria-pressed="false" data-livecell-update="field:view" data-livecell-update-value='"grid"'>g</button>
    <button id="intent" type="button" data-livecell-update="field:view" data-livecell-update-value='{"$toggle":"r1"}'>i</button>
    <input id="all" type="checkbox" data-livecell-update="field:picked" data-livecell-update-value='["1"]'>`
  await within(body, async (page) => {
    await page.click('#grid')
    assert.deepEqual(await page.evaluate(() => [document.getElementById('view').value, ...['list', 'grid'].map((id) => document.getElementById(id).getAttribute('aria-pressed'))]), ['grid', 'false', 'true'])
    await settle(page, 0, 'reject')
    assert.deepEqual(await page.evaluate(() => [document.getElementById('view').value, ...['list', 'grid'].map((id) => document.getElementById(id).getAttribute('aria-pressed'))]), ['list', 'true', 'false'])
    await page.click('#intent')
    assert.equal(await page.evaluate(() => document.getElementById('view').value), 'list', 'intent objects are the server business')
    await page.evaluate(() => {
      for (const id of ['all', 'grid']) document.getElementById(id).dataset.kxedBusy = 'true'
    })
    const before = await calls(page)
    await page.click('#grid')
    assert.equal(await calls(page), before, 'a busy button update is swallowed')
    await page.click('#all')
    assert.equal(await calls(page), before + 1, 'a busy control update is queued')
  })
})

test('an update marked optimistic=false only sends the command even when its value is an array', async () => {
  const body = `<input id="row" type="checkbox" data-livecell-bind="field:picked" data-livecell-value="array" value="r1" checked>
    <button id="clear" type="button" aria-checked="true" data-livecell-optimistic="false" data-livecell-update="field:picked" data-livecell-update-value='[]'>clear</button>`
  await within(body, async (page) => {
    await page.click('#clear')
    assert.equal(await calls(page), 1)
    assert.deepEqual(await page.evaluate(() => [document.getElementById('row').checked, document.getElementById('clear').getAttribute('aria-checked'), document.getElementById('clear').dataset.livecellSelected ?? null]), [true, 'true', null])
  })
})
