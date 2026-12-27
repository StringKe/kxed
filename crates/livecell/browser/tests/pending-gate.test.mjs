import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage, reaches } from './support/real-browser.mjs'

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

const calls = (page) => page.evaluate(() => window.kxedLocal.calls.map((call) => call.target))
const focused = (page) => page.evaluate(() => document.activeElement?.id)
const settle = (page) => page.evaluate(() => document.getElementById('status').removeAttribute('data-kxed-pending'))

const form = (attributes, buttons) => `<form ${attributes}><p id="status" tabindex="-1" data-kxed-pending>uploading</p>${buttons}</form>`

test('a form submit waits for the pending element and goes out once it settles', async () => {
  const body = form('data-livecell-submit="save"', '<button id="go" type="submit">go</button>')
  await within(body, async (page) => {
    await page.click('#go')
    assert.deepEqual(await calls(page), [])
    assert.equal(await focused(page), 'status')
    await settle(page)
    await page.click('#go')
    assert.deepEqual(await calls(page), ['save'])
  })
})

test('a pending element on an unselected tab is revealed before it takes focus', async () => {
  const body = `<form data-livecell-submit="save" x-data="{open:false}">
    <button id="tab" type="button" role="tab" x-on:click="open = true">zh</button>
    <section role="tabpanel" aria-labelledby="tab" x-show="open"><p id="status" tabindex="-1" data-kxed-pending>uploading</p></section>
    <button id="go" type="submit">go</button>
  </form>`
  await within(body, async (page) => {
    await page.locator('#status').waitFor({ state: 'hidden' })
    await page.click('#go')
    await reaches(page, '', 'status')
    assert.deepEqual(await calls(page), [])
  })
})

test('a pending element inside a closed details is opened before it takes focus', async () => {
  const body = `<form data-livecell-submit="save">
    <details id="section"><summary>Attachments</summary><p id="status" tabindex="-1" data-kxed-pending>uploading</p></details>
    <button id="go" type="submit">go</button>
  </form>`
  await within(body, async (page) => {
    await page.click('#go')
    await reaches(page, '', 'status')
    assert.equal(await page.evaluate(() => document.getElementById('section').open), true)
    assert.deepEqual(await calls(page), [])
  })
})

test('an action that validates the form is held, while other clicks and other forms go through', async () => {
  const other = '<form data-livecell-submit="search"><button id="search" type="submit">search</button></form>'
  const body = form('', '<button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button><button id="preview" type="button" data-livecell-click="preview">preview</button>') + other
  await within(body, async (page) => {
    await page.click('#save')
    assert.deepEqual(await calls(page), [])
    assert.equal(await focused(page), 'status')
    await page.click('#preview')
    await page.click('#search')
    assert.deepEqual(await calls(page), ['preview', 'search'])
    await settle(page)
    await page.click('#save')
    assert.deepEqual(await calls(page), ['preview', 'search', 'save'])
  })
})

test('a required hidden carrier sends focus to the editing area that shows its error state', async () => {
  const rules = JSON.stringify([{ rule: 'required', message: 'Body required' }])
  const body = `<form>
    <div data-livecell-field>
      <button id="bold" type="button">B</button>
      <div id="editor" contenteditable="true" data-livecell-invalid-for="body"></div>
      <input id="body" type="hidden" data-livecell-bind="field:body" data-livecell-rules='${rules}'>
      <p id="body-error" data-livecell-error-for="body" hidden></p>
    </div>
    <button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button>
  </form>`
  await within(body, async (page) => {
    await page.click('#save')
    assert.deepEqual(await calls(page), [])
    assert.equal(await page.textContent('#body-error'), 'Body required')
    assert.equal(await focused(page), 'editor')
    await page.evaluate(() => {
      const carrier = document.getElementById('body')
      carrier.value = '<p>a</p>'
      carrier.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await page.click('#save')
    assert.deepEqual(await calls(page), ['save'])
  })
})
