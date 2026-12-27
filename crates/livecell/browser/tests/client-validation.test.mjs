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

const rules = (list) => JSON.stringify(list).replaceAll("'", '&#39;')
const required = (message) => ({ rule: 'required', message })

const form = (extra = '') => `
  <form>
    <div data-livecell-field id="name-field">
      <input id="name" type="text" data-livecell-bind="field:name" aria-describedby="hint" data-livecell-rules='${rules([required('Name required'), { rule: 'min_length', value: 3, message: 'Too short' }])}'>
      <p id="name-error" data-livecell-error-for="name" hidden></p>
    </div>
    <div data-livecell-field id="role-field">
      <input id="role" type="hidden" data-livecell-bind="field:role" value="" data-livecell-rules='${rules([required('Role required')])}'>
      <button id="trigger" type="button" data-livecell-invalid-for="role">pick</button>
      <button id="admin" type="button" data-livecell-click="$field.select" data-livecell-params='["role","admin"]'>admin</button>
      <p id="role-error" data-livecell-error-for="role" hidden></p>
    </div>
    <div data-livecell-field id="later-field" style="display:none">
      <input id="later" type="text" data-livecell-bind="field:later" data-livecell-rules='${rules([required('Later required')])}'>
      <p id="later-error" data-livecell-error-for="later" hidden></p>
    </div>
    ${extra}
    <button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button>
  </form>`

const error = (page, id) =>
  page.evaluate((name) => {
    const element = document.getElementById(name + '-error')
    const target = document.getElementById(name)
    return { text: element.textContent, hidden: element.hidden, client: element.dataset.livecellClientError ?? null, invalid: target.getAttribute('aria-invalid'), field: target.closest('[data-livecell-field]').dataset.livecellInvalid ?? null }
  }, id)

const calls = (page) => page.evaluate(() => window.kxedLocal.calls.map((call) => call.target))

test('a field is judged when it loses focus, edited or not, and cleared as soon as the value passes', async () => {
  await within(form(), async (page) => {
    assert.equal((await error(page, 'name')).hidden, true, 'a field nobody visited stays quiet')
    await page.focus('#name')
    await page.locator('#name').blur()
    assert.equal((await error(page, 'name')).text, 'Name required', 'tabbing past an empty required field reports it')
    for (const value of ['a', 'ab']) {
      await page.fill('#name', value)
      assert.deepEqual(await error(page, 'name'), { text: 'Too short', hidden: false, client: 'true', invalid: 'true', field: 'true' }, 'a shown error is re-judged while typing')
    }
    assert.equal(await page.getAttribute('#name', 'aria-describedby'), 'hint name-error')
    assert.equal(await page.evaluate(() => document.getElementById('name-field').classList.contains('kxed-field-invalid')), true, 'the field root carries the same class the server error uses')
    await page.fill('#name', 'abc')
    assert.equal(await page.evaluate(() => document.getElementById('name-field').classList.contains('kxed-field-invalid')), false)
    assert.deepEqual(await error(page, 'name'), { text: '', hidden: true, client: null, invalid: null, field: null })
    assert.equal(await page.getAttribute('#name', 'aria-describedby'), 'hint')
  })
})

test('leaving an empty required field by mouse keeps the click on the control below it', async () => {
  const below = '<button id="below" type="button" style="display:block;height:12px;padding:0">below</button>'
  await within(form(below), async (page) => {
    await page.evaluate(() => document.getElementById('below').addEventListener('click', (event) => (event.currentTarget.dataset.clicked = '1')))
    await page.focus('#name')
    const box = await page.locator('#below').boundingBox()
    await page.mouse.move(box.x + 5, box.y + 6)
    await page.mouse.down()
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'below', 'the press already moved the focus')
    assert.equal((await error(page, 'name')).hidden, true, 'nothing moves while the button is held')
    await page.mouse.up()
    await page.waitForFunction(() => document.getElementById('name-error').textContent === 'Name required')
    assert.equal(await page.getAttribute('#below', 'data-clicked'), '1')
  })
})

test('a validated action stops at the first error, shows every visible one and focuses the first field', async () => {
  await within(form(), async (page) => {
    await page.click('#save')
    assert.deepEqual(await calls(page), [])
    assert.equal((await error(page, 'name')).text, 'Name required')
    assert.equal((await error(page, 'role')).text, 'Role required')
    assert.equal(await page.evaluate(() => document.getElementById('later-error').hidden), true, 'a field that is not displayed is skipped')
    assert.equal(await page.evaluate(() => document.activeElement.id), 'name')
    assert.equal(await page.getAttribute('#trigger', 'aria-invalid'), 'true')

    await page.fill('#name', 'Ada')
    await page.click('#admin')
    assert.equal((await error(page, 'role')).hidden, true, 'an optimistic pick passes the rule at once')
    assert.equal(await page.getAttribute('#trigger', 'aria-invalid'), null)
    await page.click('#save')
    assert.deepEqual(await calls(page), ['$field.select', 'save'])
  })
})

test('a server rendered error is never overwritten or cleared by the client', async () => {
  const taken = `<div data-livecell-field><input id="mail" type="text" data-livecell-bind="field:mail" value="nope" data-livecell-rules='${rules([{ rule: 'email', message: 'Not an email' }])}'><p id="mail-error" data-livecell-error-for="mail">Already taken</p></div>`
  await within(form(taken), async (page) => {
    await page.fill('#name', 'Ada')
    await page.click('#admin')
    await page.click('#save')
    assert.deepEqual(await calls(page), ['$field.select'], 'the client rule still blocks the send')
    assert.deepEqual(await error(page, 'mail'), { text: 'Already taken', hidden: false, client: null, invalid: null, field: null })
    await page.fill('#mail', 'ada@example.test')
    assert.equal((await error(page, 'mail')).text, 'Already taken')
    assert.equal(await page.evaluate(() => document.getElementById('mail').closest('[data-livecell-field]').classList.contains('kxed-field-invalid')), false, 'a server error leaves the field class to the server')
  })
})

test('client errors survive a morph that redraws the error slot', async () => {
  await within(form(), async (page) => {
    await page.click('#save')
    await page.evaluate(() => {
      const slot = document.getElementById('name-error')
      slot.hidden = true
      slot.textContent = ''
      delete slot.dataset.livecellClientError
      document.getElementById('name').removeAttribute('aria-invalid')
      window.kxedLocal.hooks.emit('morph.updated', {})
    })
    assert.equal((await error(page, 'name')).text, 'Name required')
    assert.equal((await error(page, 'name')).invalid, 'true')
  })
})

test('a hidden text carrier is judged on submit and on blur through its visible editing cell', async () => {
  const pin = `<div data-livecell-field id="code-field"><input id="code-cell" type="text" data-kxed-pin-index="0"><input id="code" type="text" hidden data-kxed-carrier data-livecell-model="field:code" data-livecell-rules='${rules([required('Code required')])}'><p id="code-error" data-livecell-error-for="code" hidden></p></div>`
  await within(`<form>${pin}<button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button></form>`, async (page) => {
    await page.click('#save')
    assert.deepEqual(await calls(page), [])
    assert.equal((await error(page, 'code')).text, 'Code required')
    assert.equal(await page.evaluate(() => document.activeElement.id), 'code-cell', 'focus goes to the visible cell, not the hidden carrier')
    await page.evaluate(() => {
      const carrier = document.getElementById('code')
      carrier.value = '123'
      carrier.dispatchEvent(new Event('input', { bubbles: true }))
    })
    assert.equal((await error(page, 'code')).hidden, true)
    await page.click('#save')
    assert.deepEqual(await calls(page), ['save'])
  })
})

test('a submit button carrying the validate marker blocks the form submit until the fields pass', async () => {
  const body = `<form data-livecell-submit="save"><div data-livecell-field><input id="name" type="text" data-livecell-bind="field:name" data-livecell-rules='${rules([required('Name required')])}'><p id="name-error" data-livecell-error-for="name" hidden></p></div><button id="go" type="submit" data-livecell-validate>go</button></form>`
  await within(body, async (page) => {
    await page.click('#go')
    assert.deepEqual(await calls(page), [])
    assert.equal((await error(page, 'name')).text, 'Name required')
    await page.fill('#name', 'Ada')
    await page.click('#go')
    assert.deepEqual(await calls(page), ['save'])
  })
})

test('control constraint rules enforce relative step and date bounds before submit', async () => {
  const stepRules = rules([
    { rule: 'numeric', message: 'Must be a number' },
    { rule: 'min', value: 1, message: 'At least 1' },
    { rule: 'max', value: 10, message: 'At most 10' },
    { rule: 'step', value: { step: 2, base: 1, min: 1, max: 10 }, message: 'Step mismatch' },
  ])
  const dateRules = rules([
    { rule: 'date_min', value: '2025-03-01', message: 'Before min' },
    { rule: 'date_max', value: '2025-03-31', message: 'After max' },
    { rule: 'disabled_dates', value: ['2025-03-15'], message: 'Date disabled' },
  ])
  const body = `<form data-livecell-submit="save"><div data-livecell-field><input id="level" type="text" data-livecell-bind="field:level" data-livecell-rules='${stepRules}'><p id="level-error" data-livecell-error-for="level" hidden></p></div><div data-livecell-field><input id="due" type="text" data-livecell-bind="field:due" data-livecell-rules='${dateRules}'><p id="due-error" data-livecell-error-for="due" hidden></p></div><button id="go" type="submit" data-livecell-validate>go</button></form>`
  await within(body, async (page) => {
    const expected = []
    for (let i = 0; i < 24; i++) {
      const level = i % 12
      const day = i < 12 ? 1 : [0, 14, 15, 16, 31, 32][i % 6]
      const date = new Date(Date.UTC(2025, 2, day)).toISOString().slice(0, 10)
      await page.fill('#level', String(level))
      await page.fill('#due', date)
      await page.click('#go')
      const levelIssue = level < 1 ? 'At least 1' : level > 10 ? 'At most 10' : level !== 10 && level % 2 === 0 ? 'Step mismatch' : ''
      const dateIssue = day < 1 ? 'Before min' : day > 31 ? 'After max' : day === 15 ? 'Date disabled' : ''
      if (!levelIssue && !dateIssue) expected.push('save')
      assert.deepEqual(await calls(page), expected, JSON.stringify({ level, date }))
      for (const [field, issue] of [
        ['level', levelIssue],
        ['due', dateIssue],
      ]) {
        const state = await error(page, field)
        assert.equal(state.hidden, !issue, JSON.stringify({ level, date, field }))
        if (issue) assert.equal(state.text, issue)
      }
    }
  })
})

test('replacing form key on morph updates real DOM inputValue while same key preserves focus', async () => {
  const initial = `<div id="lc-page" data-livecell-id="page"><form data-livecell-key="resource-form-0" data-livecell-submit="save"><input id="title" type="text" data-livecell-bind="field:title" value="INIT"></form></div>`
  const normalized = `<div id="lc-page" data-livecell-id="page"><form data-livecell-key="resource-form-1" data-livecell-submit="save"><input id="title" type="text" data-livecell-bind="field:title" value="TRIMMED LIVE"></form></div>`
  const steady = `<div id="lc-page" data-livecell-id="page"><form data-livecell-key="resource-form-1" data-livecell-submit="save"><input id="title" type="text" data-livecell-bind="field:title" value="STEADY"></form></div>`
  const effects = await bundle('browser/tests/support/effects-entry.mjs')
  const opened = await openPage(browser, initial, {
    application: '<script defer src="/effects.js"></script>',
    files: { '/effects.js': { type: 'text/javascript', body: effects } },
  })
  try {
    await opened.page.waitForFunction(() => typeof window.kxedApplyEffects === 'function')
    await opened.page.fill('#title', '  trimmed live  ')
    assert.equal(await opened.page.inputValue('#title'), '  trimmed live  ')
    await opened.page.evaluate((html) => window.kxedApplyEffects([{ kind: 'morph', target: 'page', html }]), normalized)
    assert.equal(await opened.page.inputValue('#title'), 'TRIMMED LIVE')

    await opened.page.focus('#title')
    await opened.page.fill('#title', 'STEADY')
    await opened.page.evaluate((html) => window.kxedApplyEffects([{ kind: 'morph', target: 'page', html }]), steady)
    assert.equal(await opened.page.inputValue('#title'), 'STEADY')
    assert.equal(await opened.page.evaluate(() => document.activeElement?.id), 'title')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('both client check and server livecell:validation smoothly scroll to center and focus with preventScroll', async () => {
  await within(form(), async (page) => {
    await page.evaluate(() => {
      window.__focusLog = []
      const input = document.getElementById('name')
      const origScroll = input.scrollIntoView.bind(input)
      const origFocus = input.focus.bind(input)
      input.scrollIntoView = (opts) => {
        window.__focusLog.push(['scroll', opts])
        return origScroll(opts)
      }
      input.focus = (opts) => {
        window.__focusLog.push(['focus', opts])
        return origFocus(opts)
      }
    })
    // Client-side validation check()
    await page.click('#save')
    assert.deepEqual(await page.evaluate(() => window.__focusLog), [
      ['scroll', { block: 'center', behavior: 'smooth' }],
      ['focus', { preventScroll: true }],
    ])

    // Server-side livecell:validation -> focusFirstInvalid()
    await page.evaluate(() => {
      window.__focusLog = []
      document.getElementById('name').blur()
      window.dispatchEvent(new CustomEvent('livecell:validation'))
    })
    await page.waitForFunction(() => window.__focusLog.length === 2)
    assert.deepEqual(await page.evaluate(() => window.__focusLog), [
      ['scroll', { block: 'center', behavior: 'smooth' }],
      ['focus', { preventScroll: true }],
    ])
  })
})
