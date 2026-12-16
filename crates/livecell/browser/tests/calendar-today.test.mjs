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

const dayIn = (zone) => new Intl.DateTimeFormat('en-CA', { timeZone: zone, year: 'numeric', month: '2-digit', day: '2-digit' }).format(new Date())

// UTC+14 与 UTC-11 任一时刻都相差一天以上，两块面板的今天必然落在不同日格。
const days = Array.from({ length: 5 }, (_, offset) => new Date(Date.now() + (offset - 2) * 86_400_000).toISOString().slice(0, 10))
const calendar = (id, zone) => `
  <div id="${id}" class="kxed-calendar" data-kxed-today-zone="${zone}">
    ${days.map((iso, index) => `<button type="button" class="kxed-calendar-day" data-kxed-day="${iso}" aria-selected="false" tabindex="${index === 0 ? 0 : -1}" ${index === 0 ? 'data-today="true"' : ''}>${iso}</button>`).join('')}
  </div>`

test('each calendar marks today in its declared viewer time zone, not in UTC', async () => {
  const opened = await openPage(browser, calendar('east', 'Pacific/Kiritimati') + calendar('west', 'Pacific/Pago_Pago'))
  try {
    for (const [id, zone] of [
      ['east', 'Pacific/Kiritimati'],
      ['west', 'Pacific/Pago_Pago'],
    ]) {
      const marked = await opened.page.$$eval(`#${id} [data-today="true"]`, (cells) => cells.map((cell) => [cell.dataset.kxedDay, cell.tabIndex]))
      assert.deepEqual(marked, [[dayIn(zone), 0]], id)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
