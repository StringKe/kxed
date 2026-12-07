import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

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
    return await opened.failures()
  } finally {
    await opened.close()
  }
}

const focused = (page) => page.evaluate(() => document.activeElement?.id || '')

test('copy, broken images, indeterminate checkboxes and shortcuts work from data attributes alone', async () => {
  const body = `
    <button id="copy" type="button" data-livecell-copy="token-123">copy</button>
    <img id="early" alt="" src="data:image/png;base64,AAAA" data-livecell-hide-broken>
    <img id="late" alt="" src="/missing.png" data-livecell-hide-broken>
    <img id="plain" alt="" src="/missing-plain.png">
    <input id="mixed" type="checkbox" data-livecell-indeterminate><input id="clear" type="checkbox">
    <button id="save" type="button" data-livecell-shortcut='["mod+s"]' x-data="{n:0}" x-on:click="n = n + 1" x-text="n"></button>`
  const init = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: (text) => ((window.__copied = text), Promise.resolve()) } })
  const failures = await within(
    body,
    async (page) => {
      await page.click('#copy')
      assert.equal(await page.evaluate(() => window.__copied), 'token-123')
      await page.waitForFunction(() => getComputedStyle(document.getElementById('late')).display === 'none')
      assert.equal(await page.evaluate(() => getComputedStyle(document.getElementById('early')).display), 'none')
      assert.notEqual(await page.evaluate(() => getComputedStyle(document.getElementById('plain')).display), 'none')
      assert.deepEqual(await page.evaluate(() => [document.getElementById('mixed').indeterminate, document.getElementById('clear').indeterminate]), [true, false])
      await page.keyboard.press('Control+s')
      await page.keyboard.press('Meta+s')
      await page.keyboard.press('s')
      assert.equal(await page.textContent('#save'), '2')
    },
    { init },
  )
  assert.deepEqual(
    failures.filter((failure) => !failure.includes('404')),
    [],
  )
})

test('a copy button answers with a toast, brief copied state and polite live announcement', async () => {
  const body = '<button id="copy" type="button" data-livecell-copy="token-123" data-kxed-copy-done="Copied!">copy</button>'
  const granted = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } })
  const denied = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.reject(new Error('denied')) } })
  const toast = (page) => page.evaluate(() => [...document.querySelectorAll('.kxed-notification')].map((item) => [item.dataset.level, item.textContent.trim()]))
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="success"]'))
      assert.deepEqual(await toast(page), [['success', 'Copied']])
      assert.equal(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied')), 'true')
      assert.equal(await page.textContent('#copy'), 'Copied!')
      assert.equal(await page.evaluate(() => document.querySelector('[data-kxed-copy-live][role="status"][aria-live="polite"]')?.textContent), 'Copied')
      await page.waitForFunction(() => !document.getElementById('copy')?.hasAttribute('data-kxed-copied'), undefined, { timeout: 5000 })
      assert.equal(await page.textContent('#copy'), 'copy')
      await page.waitForFunction(() => !document.querySelector('.kxed-notification'), undefined, { timeout: 8000 })
    },
    { init: granted },
  )
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="danger"]'))
      assert.match((await toast(page))[0][1], /Could not copy/)
      assert.equal(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied')), 'false')
      assert.match(await page.evaluate(() => document.querySelector('[data-kxed-copy-live]')?.textContent || ''), /Could not copy/)
    },
    { init: denied },
  )
}, 20_000)

test('copy falls back to execCommand in non-secure contexts where navigator.clipboard is unavailable', async () => {
  const body = '<button id="copy" type="button" data-livecell-copy="lan-http-token" data-kxed-copy-done="Copied!">copy</button>'
  const insecureOk = () => {
    Object.defineProperty(window, 'isSecureContext', { value: false, configurable: true })
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
    document.execCommand = (command) => {
      window.__execCopied = command === 'copy' ? (document.activeElement?.value ?? '') : ''
      return command === 'copy'
    }
  }
  const insecureFail = () => {
    Object.defineProperty(window, 'isSecureContext', { value: false, configurable: true })
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
    document.execCommand = () => false
  }
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="success"]'))
      assert.equal(await page.evaluate(() => window.__execCopied), 'lan-http-token')
      assert.equal(await page.evaluate(() => document.querySelectorAll('textarea').length), 0)
      assert.equal(await focused(page), 'copy')
    },
    { init: insecureOk },
  )
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="danger"]'))
      assert.equal(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied')), 'false')
    },
    { init: insecureFail },
  )
}, 20_000)

test('tabs directive roams focus with arrow keys, Home and End and Delete clicks the close control', async () => {
  const body = `
    <div role="tablist" data-livecell-tabs>
      <button id="a" role="tab" type="button">a</button>
      <button id="b" role="tab" type="button" aria-keyshortcuts="Delete">b</button><button id="close-b" type="button" tabindex="-1" x-data="{closed:false}" x-on:click="closed = true" x-text="closed ? 'closed' : 'x'"></button>
      <button id="c" role="tab" type="button" disabled>c</button>
      <button id="d" role="tab" type="button">d</button>
    </div>
    <div role="tablist" aria-orientation="vertical" data-livecell-tabs><button id="v1" role="tab" type="button">1</button><button id="v2" role="tab" type="button">2</button></div>`
  const failures = await within(body, async (page) => {
    await page.focus('#a')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'b')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'd')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'a')
    await page.keyboard.press('End')
    assert.equal(await focused(page), 'd')
    await page.keyboard.press('Home')
    assert.equal(await focused(page), 'a')
    await page.keyboard.press('ArrowLeft')
    assert.equal(await focused(page), 'd')
    await page.focus('#b')
    await page.keyboard.press('Delete')
    assert.equal(await page.textContent('#close-b'), 'closed')
    await page.focus('#v1')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'v1')
    await page.keyboard.press('ArrowDown')
    assert.equal(await focused(page), 'v2')
  })
  assert.deepEqual(failures, [])
})

test('shortcut ignores editable controls without modifiers and scopes to the topmost modal', async () => {
  const body = `
    <input id="field" type="text" />
    <button id="bg-btn" type="button" data-livecell-shortcut='["s"]'>bg</button>
    <div id="modal" role="dialog" aria-modal="true" hidden>
      <button id="modal-btn" type="button" data-livecell-shortcut='["s"]'>modal</button>
    </div>`
  const failures = await within(body, async (page) => {
    await page.evaluate(() => {
      window.__clicks = { bg: 0, modal: 0 }
      document.getElementById('bg-btn')?.addEventListener('click', () => (window.__clicks.bg += 1))
      document.getElementById('modal-btn')?.addEventListener('click', () => (window.__clicks.modal += 1))
    })
    await page.focus('#field')
    await page.keyboard.press('s')
    assert.deepEqual(await page.evaluate(() => window.__clicks), { bg: 0, modal: 0 })
    await page.evaluate(() => (document.activeElement instanceof HTMLElement ? document.activeElement.blur() : undefined))
    await page.keyboard.press('s')
    assert.deepEqual(await page.evaluate(() => window.__clicks), { bg: 1, modal: 0 })
    await page.evaluate(() => document.getElementById('modal')?.removeAttribute('hidden'))
    await page.keyboard.press('s')
    assert.deepEqual(await page.evaluate(() => window.__clicks), { bg: 1, modal: 1 })
  })
  assert.deepEqual(failures, [])
})
