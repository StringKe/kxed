import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

const hash = '0123456789abcdef'
const key = `script:file:assets/kxed-form-widgets.js:${hash}`
const url = `/custom/assets/${hash}/kxed-form-widgets.js`
const componentKey = `script:file:assets/kxed-sdui-components.js:${hash}`
const componentUrl = `/custom/assets/${hash}/kxed-sdui-components.js`
const capabilities = { protocol: 1, transport: ['get', 'post'] }
let browser
let widgets
let components

beforeAll(async () => {
  browser = await launchBrowser()
  widgets = await bundle('src/entries/form-widgets.ts')
  components = await bundle('src/entries/sdui-components.ts')
})

afterAll(async () => {
  await browser?.close()
})

async function openForm(fields, sibling = '', script = '', sdui) {
  const body = `<main id="lc-p" data-livecell-bundles="form-widgets:${hash} sdui-components:${hash}" data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
    <form data-livecell-submit="save">${fields}<button type="submit" data-livecell-validate>保存</button></form>${sibling}
  </main>`
  const opened = await openPage(browser, body, {
    runtime: false,
    head: `<script defer src="/runtime.js"></script><script defer src="${url}" data-kxed-asset="${key}" data-kxed-asset-order="before_alpine"></script>` + (sdui === undefined ? '' : `<script defer src="${componentUrl}" data-kxed-asset="${componentKey}" data-kxed-asset-order="before_alpine"></script>`),
    files: {
      '/custom': { type: 'application/json', body: JSON.stringify(capabilities) },
      [url]: { type: 'text/javascript', body: script },
      [componentUrl]: { type: 'text/javascript', body: sdui ?? '' },
    },
  })
  const { page } = opened
  const writes = []
  const downloads = []
  await page.route(`**${url}`, (route) => {
    downloads.push(new URL(route.request().url()).pathname)
    return route.fulfill({ contentType: 'text/javascript', body: widgets })
  })
  await page.route('**/custom', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    const request = route.request().postDataJSON()
    writes.push(request)
    return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + writes.length, event_id: request.event_id, returns: [], assets: [], effects: [] } })
  })
  return { ...opened, writes, downloads }
}

function carrier(name, value) {
  return `<input id="${name}-value" type="text" name="${name}" value="${value}" hidden data-kxed-carrier data-livecell-bind="field:${name}">`
}

const phone = `<div data-livecell-field="phone"><div class="kxed-input-wrap">
  <input id="phone" type="text" value="138 0000 0000" maxlength="13" data-livecell-mask="999 9999 9999" data-kxed-mask-unmasked>
  ${carrier('phone', '13800000000')}
</div></div>`
const pin = `<div data-livecell-field="pin"><div role="group" data-livecell-pin="number" data-kxed-pin-length="4">
  ${Array.from('1234', (digit, index) => `<input id="pin-${index}" type="text" data-kxed-pin-index="${index}" value="${digit}">`).join('')}
  ${carrier('pin', '1234')}
</div></div>`
const range = `<div data-livecell-field="stay"><div data-livecell-date-range x-data="kxedPicker()">
  <div class="kxed-input-wrap"><div class="kxed-date-range">
    <input id="start" type="text" data-kxed-range-part="start" value="2026-04-01">
    <input id="end" type="text" data-kxed-range-part="end" value="2026-04-30">
  </div></div>
  ${carrier('stay', '2026-04-01/2026-04-30')}
</div></div>`

async function save(page, writes, path, value) {
  await page.getByRole('button', { name: '保存' }).click()
  await page.locator('[data-livecell-revision="2"]').waitFor()
  assert.equal(writes.length, 1)
  assert.deepEqual(
    writes[0].calls.map((call) => call.method),
    ['save'],
  )
  assert.deepEqual(writes[0].updates, [{ path, value }])
}

for (const [name, fields, oldValue, edits, expected] of /** @type {Array<[string, string, string, Array<[string, string]>, string]>} */ ([
  ['phone', phone, '13800000000', [['#phone', '13912345678']], '13912345678'],
  [
    'pin',
    pin,
    '1234',
    [
      ['#pin-0', '8'],
      ['#pin-2', '0'],
    ],
    '8204',
  ],
])) {
  test(`${name} blocks a stale save after an empty widgets script and retries in place with the edited value`, async () => {
    const { page, writes, downloads, close, failures } = await openForm(fields)
    try {
      const ready = page.locator(`script[data-kxed-asset="${key}"][data-kxed-ready]`)
      assert.equal(await page.locator(`script[src="${url}"]`).count(), 1)
      assert.equal(await ready.count(), 0)
      for (const [selector, value] of edits) await page.fill(selector, value)
      assert.equal(await page.inputValue(`#${name}-value`), oldValue)
      assert.deepEqual(downloads, [])
      await page.getByRole('button', { name: '保存' }).click()
      const dialog = page.getByRole('alertdialog')
      await dialog.waitFor()
      assert.match(await dialog.innerText(), /try again/i)
      await ready.waitFor({ state: 'attached' })
      assert.equal(await ready.getAttribute('data-kxed-asset-order'), 'before_alpine')
      assert.deepEqual(downloads, [url])
      assert.deepEqual(writes, [])
      await dialog.getByRole('button').click()
      for (const [selector, value] of edits) assert.equal(await page.inputValue(selector), value)
      await save(page, writes, `field:${name}`, expected)
      assert.equal(await page.inputValue(`#${name}-value`), expected)
      if (name === 'phone') assert.equal(await page.inputValue('#phone'), '139 1234 5678')
      assert.deepEqual(downloads, [url])
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })
}

for (const [name, fields, selector, first, carried, next, original] of [
  ['phone', phone, '#phone', '13912345678', '13912345678', '13712345678', '138 0000 0000'],
  ['pin', pin, '#pin-0', '8', '8234', '9999', '1'],
]) {
  test(`${name} submits the last $set even after the editor was touched`, async () => {
    const { page, writes, close, failures } = await openForm(fields, '', widgets)
    try {
      await page.fill(selector, first)
      assert.equal(await page.inputValue(`#${name}-value`), carried)
      await page.evaluate(([field, value]) => window.$kxed.fields.set(field, value), [name, next])
      await save(page, writes, `field:${name}`, next)
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })

  for (const edits of [[], [original], [original, first]]) {
    test(`${name} submits the last write after widgets recover with ${edits.length} edits following $set`, async () => {
      const { page, writes, close, failures } = await openForm(fields)
      try {
        const initial = await page.inputValue(`#${name}-value`)
        await page.fill(selector, first)
        await page.evaluate(([field, value]) => window.$kxed.fields.set(field, value), [name, next])
        for (const value of edits) await page.fill(selector, value)
        assert.equal(await page.inputValue(`#${name}-value`), next)
        await page.getByRole('button', { name: '保存' }).click()
        await page.locator(`script[data-kxed-asset="${key}"][data-kxed-ready]`).waitFor({ state: 'attached' })
        await page.getByRole('alertdialog').getByRole('button').click()
        assert.deepEqual(writes, [])
        await save(page, writes, `field:${name}`, [next, initial, carried][edits.length])
        assert.deepEqual(await failures(), [])
      } finally {
        await close()
      }
    })
  }
}

test('ordinary hidden inputs and a masked field in a different form do not delay submission or load widgets', async () => {
  const fields = `<input type="hidden" name="version" value="1" data-livecell-bind="field:version">
    <input type="hidden" data-kxed-carrier data-livecell-bind="field:range" value="">
    <input id="title" type="text" data-livecell-bind="field:title">`
  const { page, writes, downloads, close, failures } = await openForm(fields, `<form>${phone}</form>`)
  try {
    await page.fill('#title', 'Updated')
    await save(page, writes, 'field:title', 'Updated')
    assert.equal(await page.getByRole('alertdialog').count(), 0)
    assert.deepEqual(downloads, [])
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

const assignedRange = '2026-05-01/2026-05-31'

test('a late change on blur after $set does not overwrite the assigned range', async () => {
  const { page, writes, close, failures } = await openForm(range, '', widgets, components)
  try {
    await page.fill('#start', '2026-04-04')
    assert.equal(await page.inputValue('#stay-value'), '2026-04-04/2026-04-30')
    await page.evaluate((value) => window.$kxed.fields.set('stay', value), assignedRange)
    await save(page, writes, 'field:stay', assignedRange)
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

test('save retries a failed focus download and leaves the enabled end editable', async () => {
  const { page, writes, close, failures } = await openForm(range.replace('id="start"', 'id="start" disabled'), '', widgets, '')
  try {
    const focusRetry = page.waitForResponse(`**${componentUrl}`)
    await page.fill('#end', '2026-04-24')
    await (await focusRetry).finished()
    await page.waitForFunction((key) => document.querySelectorAll(`script[data-kxed-asset="${key}"]`).length === 1, componentKey)
    assert.equal(await page.inputValue('#stay-value'), '2026-04-01/2026-04-30')
    await page.route(`**${componentUrl}`, (route) => route.fulfill({ contentType: 'text/javascript', body: components }))
    await page.getByRole('button', { name: '保存' }).click()
    await page.locator(`script[data-kxed-asset="${componentKey}"][data-kxed-ready]`).waitFor({ state: 'attached' })
    await page.getByRole('alertdialog').getByRole('button').click()
    assert.deepEqual(writes, [])
    await page.fill('#end', '2026-04-18')
    await save(page, writes, 'field:stay', '2026-04-01/2026-04-18')
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

for (const [name, set, edit, expected] of [
  ['editing both dates', false, '2026-04-27', '2026-04-04/2026-04-27'],
  ['a final $set', true, null, assignedRange],
  ['reverting a date after $set', true, '2026-04-01', '2026-04-01/2026-04-30'],
]) {
  test(`a range with unavailable components blocks saving and recovers after ${name}`, async () => {
    const { page, writes, close, failures } = await openForm(range, '', widgets, '')
    const retry = Promise.withResolvers()
    let downloads = 0
    try {
      await page.route(`**${componentUrl}`, async (route) => {
        downloads++
        await retry.promise
        return route.fulfill({ contentType: 'text/javascript', body: components })
      })
      const focused = page.waitForRequest(`**${componentUrl}`)
      await page.fill('#start', '2026-04-04')
      await focused
      if (set) await page.evaluate((value) => window.$kxed.fields.set('stay', value), assignedRange)
      if (edit) await page.fill(set ? '#start' : '#end', edit)
      assert.equal(await page.inputValue('#stay-value'), set ? assignedRange : '2026-04-01/2026-04-30')
      await page.getByRole('button', { name: '保存' }).click()
      const dialog = page.getByRole('alertdialog')
      assert.match(await dialog.innerText(), /try again/i)
      assert.deepEqual(writes, [])
      retry.resolve()
      await page.locator(`script[data-kxed-asset="${componentKey}"][data-kxed-ready]`).waitFor({ state: 'attached' })
      await dialog.getByRole('button').click()
      await save(page, writes, 'field:stay', expected)
      assert.equal(await page.inputValue('#stay-value'), expected)
      assert.equal(downloads, 1)
      assert.deepEqual(await failures(), [])
    } finally {
      retry.resolve()
      await close()
    }
  })
}
