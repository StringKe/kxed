import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { arrowStep, edgeState } from '../../src/components/scroll-edges.ts'
import { visibleCount } from '../../src/components/topnav.ts'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('visibleCount keeps every entry when they fit and otherwise reserves room for the more entry', () => {
  assert.equal(visibleCount([100, 100, 100], 4, 80, 308), 3)
  assert.equal(visibleCount([100, 100, 100], 4, 80, 307), 2)
  assert.equal(visibleCount([100, 100, 100], 4, 80, 300), 2)
  assert.equal(visibleCount([100, 100, 100], 4, 80, 90), 0)
  assert.equal(visibleCount([], 4, 80, 0), 0)
})

test('edgeState reports the clipped sides in both writing directions', () => {
  assert.deepEqual(edgeState(0, 100, 300), { start: false, end: true })
  assert.deepEqual(edgeState(80, 100, 300), { start: true, end: true })
  assert.deepEqual(edgeState(200, 100, 300), { start: true, end: false })
  assert.deepEqual(edgeState(-80, 100, 300), { start: true, end: true })
  assert.deepEqual(edgeState(0, 300, 300), { start: false, end: false })
  assert.equal(arrowStep('end', false, 200), 150)
  assert.equal(arrowStep('start', false, 200), -150)
  assert.equal(arrowStep('end', true, 200), -150)
})

const STYLE = `<style>
  nav { width: 520px; }
  ul { display: flex; gap: 4px; margin: 0; padding: 0; list-style: none; }
  li { flex: none; }
  li > a, li > button { display: block; width: 120px; }
  [hidden] { display: none; }
</style>`

const NAV = `
  <nav id="nav" class="kxed-topnav" x-data="kxedTopnav()">
    <ul class="kxed-topnav-list">
      <li class="kxed-topnav-entry"><a href="/a">A</a></li>
      <li class="kxed-topnav-entry"><a href="/b">B</a></li>
      <li class="kxed-topnav-entry"><a href="/c">C</a></li>
      <li class="kxed-topnav-entry"><a href="/d">D</a></li>
      <li class="kxed-topnav-entry"><a href="/e" data-kxed-active="true">E</a></li>
      <li class="kxed-topnav-entry kxed-topnav-more" hidden>
        <button class="kxed-topnav-trigger" type="button">More</button>
        <ul class="kxed-topnav-panel">
          <li data-kxed-overflow="0" hidden><a href="/a">A</a></li>
          <li data-kxed-overflow="1" hidden><a href="/b">B</a></li>
          <li data-kxed-overflow="2" hidden><a href="/c">C</a></li>
          <li data-kxed-overflow="3" hidden><a href="/d">D</a></li>
          <li data-kxed-overflow="4" hidden><a href="/e" data-kxed-active="true">E</a></li>
        </ul>
      </li>
    </ul>
  </nav>`

const state = (page) =>
  page.evaluate(() => ({
    shown: [...document.querySelectorAll('.kxed-topnav-list > .kxed-topnav-entry:not(.kxed-topnav-more)')].filter((item) => !item.hidden).length,
    more: !document.querySelector('.kxed-topnav-more').hidden,
    rows: [...document.querySelectorAll('[data-kxed-overflow]')].filter((item) => !item.hidden).map((item) => item.getAttribute('data-kxed-overflow')),
    trail: document.querySelector('.kxed-topnav-trigger').getAttribute('data-kxed-trail'),
  }))

test('kxedTopnav moves the entries that do not fit into the more dropdown and takes them back when there is room', async () => {
  const opened = await openPage(browser, NAV, { head: STYLE, viewport: { width: 900, height: 600 } })
  const { page } = opened
  try {
    assert.deepEqual(await state(page), { shown: 3, more: true, rows: ['3', '4'], trail: 'true' })
    await page.addStyleTag({ content: 'nav { width: 700px; }' })
    await nextFrame(page)
    await page.waitForFunction(() => document.querySelector('.kxed-topnav-more').hidden)
    assert.deepEqual(await state(page), { shown: 5, more: false, rows: [], trail: null })
    await page.addStyleTag({ content: 'nav { width: 300px; }' })
    await page.waitForFunction(() => !document.querySelector('.kxed-topnav-more').hidden)
    assert.deepEqual(await state(page), { shown: 1, more: true, rows: ['1', '2', '3', '4'], trail: 'true' })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('kxedTopnav shows scroll edges on a narrow row instead of the more dropdown and arrows scroll it', async () => {
  const opened = await openPage(browser, NAV.replace('<ul class="kxed-topnav-list">', '<button data-kxed-scroll="start" type="button"></button><ul class="kxed-topnav-list" style="overflow-x:auto">'), { head: STYLE, viewport: { width: 400, height: 600 } })
  const { page } = opened
  try {
    await page.waitForFunction(() => document.getElementById('nav').getAttribute('data-kxed-edge-end') === 'true')
    assert.equal((await state(page)).more, false)
    assert.equal(await page.getAttribute('#nav', 'data-kxed-edge-start'), null)
    await page.evaluate(() => document.querySelector('.kxed-topnav-list').scrollTo({ left: 1000 }))
    await page.waitForFunction(() => document.getElementById('nav').getAttribute('data-kxed-edge-start') === 'true')
    assert.equal(await page.getAttribute('#nav', 'data-kxed-edge-end'), null)
    const end = await page.evaluate(() => document.querySelector('.kxed-topnav-list').scrollLeft)
    await page.click('[data-kxed-scroll="start"]')
    await page.waitForFunction((from) => document.querySelector('.kxed-topnav-list').scrollLeft < from - 20, end)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
