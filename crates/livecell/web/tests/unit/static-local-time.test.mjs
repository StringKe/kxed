import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser
const extras = readFileSync(new URL('../../../assets/kxed-ui-extras.js', import.meta.url), 'utf8')

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('ui-extras converts TimeDisplay on a static page without the core runtime', async () => {
  const body = `<time datetime="2026-10-19T03:28:05Z" data-livecell-local-time="datetime" data-livecell-tz="Asia/Shanghai">2026-10-19 03:28:05</time>`
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<script defer src="/kxed-ui-extras.js"></script>',
    files: { '/kxed-ui-extras.js': { type: 'text/javascript', body: extras } },
  })
  try {
    await opened.page.waitForFunction(() => document.querySelector('time')?.textContent === '2026-10-19 11:28:05')
    assert.equal(await opened.page.evaluate(() => document.querySelector('time').textContent), '2026-10-19 11:28:05')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
