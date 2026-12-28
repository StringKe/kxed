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

const date = (timestamp) => new Date(timestamp).toISOString().slice(0, 10)
const zones = [
  ['Pacific/Kiritimati', 840],
  ['Pacific/Pago_Pago', -660],
  ['Asia/Kathmandu', 345],
  ['UTC', 0],
]

test('each calendar marks today in its declared viewer time zone, not in UTC', async () => {
  for (const now of [Date.UTC(2024, 1, 28, 18, 14), Date.UTC(2024, 1, 28, 18, 15), Date.UTC(2024, 1, 29, 10), Date.UTC(2025, 0, 1, 0), Date.UTC(2025, 11, 31, 23, 59)]) {
    const days = Array.from({ length: 5 }, (_, i) => date(now + (i - 2) * 86_400_000))
    const body = zones
      .map(
        ([zone], i) => `<div id="cal-${i}" class="kxed-calendar" data-kxed-today-zone="${zone}">
      ${days.map((iso, index) => `<button type="button" class="kxed-calendar-day" data-kxed-day="${iso}" aria-selected="false" tabindex="${index === 0 ? 0 : -1}" ${index === 0 ? 'data-today="true"' : ''}>${iso}</button>`).join('')}
    </div>`,
      )
      .join('')
    const init = `window.Date = class extends Date {constructor(...args){super(...(args.length ? args : [${now}]))} static now(){ return ${now} }}`
    const opened = await openPage(browser, body, { init })
    try {
      for (const [i, [zone, minutes]] of zones.entries()) {
        const marked = await opened.page.$$eval(`#cal-${i} [data-today="true"]`, (cells) => cells.map((cell) => [cell.dataset.kxedDay, cell.tabIndex]))
        assert.deepEqual(marked, [[date(now + minutes * 60_000), 0]], JSON.stringify({ zone, now }))
      }
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  }
})
