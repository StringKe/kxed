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

test('$kxed.fields stored in Alpine state reads, writes and refreshes dependent expressions', async () => {
  const opened = await openPage(browser, `<div x-data="{ fields: $kxed.fields }"><button id="write" x-on:click="fields.set('kind', 'b')"></button><span id="shown" x-text="fields.get('kind')"></span></div>`)
  try {
    await opened.page.click('#write')
    await opened.page.waitForFunction(() => document.getElementById('shown').textContent === 'b')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
