import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { arrowStep, edgeState } from '#runtime/behavior/scroll-edges'
import { visibleCount } from '../topnav'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('visibleCount 在全部放得下时保留所有条目，否则给「更多」入口留出位置', () => {
  expect(visibleCount([100, 100, 100], 4, 80, 308)).toBe(3)
  expect(visibleCount([100, 100, 100], 4, 80, 307)).toBe(2)
  expect(visibleCount([100, 100, 100], 4, 80, 300)).toBe(2)
  expect(visibleCount([100, 100, 100], 4, 80, 90)).toBe(0)
  expect(visibleCount([], 4, 80, 0)).toBe(0)
})

it('edgeState 在两种书写方向下报告被裁掉的一侧，arrowStep 按方向给出滚动步长', () => {
  expect(edgeState(0, 100, 300)).toStrictEqual({ start: false, end: true })
  expect(edgeState(80, 100, 300)).toStrictEqual({ start: true, end: true })
  expect(edgeState(200, 100, 300)).toStrictEqual({ start: true, end: false })
  expect(edgeState(-80, 100, 300)).toStrictEqual({ start: true, end: true })
  expect(edgeState(0, 300, 300)).toStrictEqual({ start: false, end: false })
  expect(arrowStep('end', false, 200)).toBe(150)
  expect(arrowStep('start', false, 200)).toBe(-150)
  expect(arrowStep('end', true, 200)).toBe(-150)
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

const state = (page: Page) =>
  page.evaluate(() => ({
    shown: [...document.querySelectorAll<HTMLElement>('.kxed-topnav-list > .kxed-topnav-entry:not(.kxed-topnav-more)')].filter((item) => !item.hidden).length,
    more: !window.element('.kxed-topnav-more').hidden,
    rows: [...document.querySelectorAll<HTMLElement>('[data-kxed-overflow]')].filter((item) => !item.hidden).map((item) => item.getAttribute('data-kxed-overflow')),
    trail: window.element('.kxed-topnav-trigger').getAttribute('data-kxed-trail'),
  }))

it('kxedTopnav 把放不下的条目移进「更多」下拉，有空间时移回来', async () => {
  const opened = await openPage(browser, NAV, { head: STYLE, viewport: { width: 900, height: 600 } })
  const { page } = opened
  try {
    expect(await state(page)).toStrictEqual({ shown: 3, more: true, rows: ['3', '4'], trail: 'true' })
    await page.addStyleTag({ content: 'nav { width: 700px; }' })
    await nextFrame(page)
    await page.waitForFunction(() => window.element('.kxed-topnav-more').hidden)
    expect(await state(page)).toStrictEqual({ shown: 5, more: false, rows: [], trail: null })
    await page.addStyleTag({ content: 'nav { width: 300px; }' })
    await page.waitForFunction(() => !window.element('.kxed-topnav-more').hidden)
    expect(await state(page)).toStrictEqual({ shown: 1, more: true, rows: ['1', '2', '3', '4'], trail: 'true' })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('窄行里 kxedTopnav 不用「更多」下拉，改为显示滚动边缘状态，箭头按钮滚动该行', async () => {
  const opened = await openPage(browser, NAV.replace('<ul class="kxed-topnav-list">', '<button data-kxed-scroll="start" type="button"></button><ul class="kxed-topnav-list" style="overflow-x:auto">'), { head: STYLE, viewport: { width: 400, height: 600 } })
  const { page } = opened
  try {
    await page.waitForFunction(() => window.element('#nav').getAttribute('data-kxed-edge-end') === 'true')
    expect((await state(page)).more).toBe(false)
    expect(await page.getAttribute('#nav', 'data-kxed-edge-start')).toBe(null)
    await page.evaluate(() => window.element('.kxed-topnav-list').scrollTo({ left: 1000 }))
    await page.waitForFunction(() => window.element('#nav').getAttribute('data-kxed-edge-start') === 'true')
    expect(await page.getAttribute('#nav', 'data-kxed-edge-end')).toBe(null)
    const end = await page.evaluate(() => window.element('.kxed-topnav-list').scrollLeft)
    await page.click('[data-kxed-scroll="start"]')
    await page.waitForFunction((from) => window.element('.kxed-topnav-list').scrollLeft < from - 20, end)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
