import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { closing, currentTab, homeTab, pin, readTabs, remember, tabsKey } from '../../src/components/tabs-bar.ts'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const tab = (path, title = path) => ({ path, href: path, title })

test('the current page is remembered once per path and keeps its query string', () => {
  const root = { dataset: { kxedTabPath: '/orders', kxedTabTitle: 'Orders' } }
  const current = currentTab(root, { pathname: '/orders', search: '?page=2' })
  assert.deepEqual(current, { path: '/orders', href: '/orders?page=2', title: 'Orders' })
  const tabs = remember([tab('/'), tab('/orders', 'Old')], current)
  assert.deepEqual(tabs, [tab('/'), current])
  assert.deepEqual(
    remember(tabs, tab('/users')).map((item) => item.path),
    ['/', '/orders', '/users'],
  )
  assert.equal(currentTab({ dataset: { kxedTabPath: '/orders' } }, { pathname: '/elsewhere', search: '?x=1' }).href, '/orders')
})

test('closing the current tab moves to its right neighbour, else its left one, and the last tab stays', () => {
  const tabs = [tab('/a'), tab('/b'), tab('/c')]
  assert.deepEqual(closing(tabs, '/b', '/b'), { tabs: [tab('/a'), tab('/c')], go: '/c' })
  assert.deepEqual(closing(tabs, '/c', '/c'), { tabs: [tab('/a'), tab('/b')], go: '/b' })
  assert.deepEqual(closing(tabs, '/a', '/c'), { tabs: [tab('/b'), tab('/c')], go: null })
  assert.deepEqual(closing([tab('/a')], '/a', '/a'), { tabs: [tab('/a')], go: null })
})

test('the home tab is pinned first and cannot be closed', () => {
  const home = tab('/', 'Home')
  assert.deepEqual(pin([tab('/a'), tab('/', 'Old')], home), [home, tab('/a')])
  assert.deepEqual(pin([tab('/a')], home), [home, tab('/a')])
  assert.deepEqual(pin([tab('/a')], null), [tab('/a')])
  assert.deepEqual(closing([home, tab('/a')], '/', '/a', '/'), { tabs: [home, tab('/a')], go: null })
  assert.deepEqual(homeTab({ dataset: {} }), null)
  assert.deepEqual(homeTab({ dataset: { kxedTabHome: '/', kxedTabHomeTitle: 'Home' } }), home)
})

test('opened tabs are kept per signed-in viewer and only same-origin paths are read back', () => {
  const previous = globalThis.window
  const stored = [tab('/orders'), { path: '/a', href: '/\\evil.test/', title: 'Backslash' }, { path: '/b', href: '//evil.test/', title: 'Scheme relative' }, { path: '/c', href: 'https://evil.test/', title: 'Absolute' }]
  const store = new Map([[tabsKey('kxed-tabs:admin', 'viewer-a'), JSON.stringify(stored)]])
  globalThis.window = { localStorage: { getItem: (key) => store.get(key) ?? null }, location: { href: 'https://app.test/orders', origin: 'https://app.test' } }
  try {
    assert.deepEqual(readTabs(tabsKey('kxed-tabs:admin', 'viewer-a')), [tab('/orders')])
    assert.deepEqual(readTabs(tabsKey('kxed-tabs:admin', 'viewer-b')), [], 'another account on the same device sees none of them')
    assert.deepEqual(readTabs(tabsKey('kxed-tabs:admin', undefined)), [], 'a page without a viewer does not read signed-in tabs')
  } finally {
    globalThis.window = previous
  }
})

const BAR = `
  <div id="bar" class="kxed-panel-tabs" data-kxed-tabs-key="kxed-tabs:admin" data-kxed-tab-path="/" data-kxed-tab-title="Home" x-data="kxedTabsBar()">
    <nav aria-label="Opened pages"><ul class="kxed-panel-tabs-list" x-ref="list"></ul></nav>
    <span id="kxed-panel-tabs-close" class="kxed-sr-only">Close</span>
    <button id="others" type="button" x-ref="others" x-on:click="closeOthers()">Close others</button>
  </div>`

const SEEDED = () => {
  if (!sessionStorage.getItem('seeded')) {
    sessionStorage.setItem('seeded', '1')
    localStorage.setItem(
      'kxed-tabs:admin',
      JSON.stringify([
        { path: '/orders', href: '/orders?page=2', title: 'Orders' },
        { path: '/x', href: '//evil.test/', title: 'Evil' },
      ]),
    )
  }
}

test('kxedTabsBar lists stored pages plus the current one and closes tabs without leaving the page', async () => {
  const opened = await openPage(browser, BAR, { init: SEEDED })
  const { page } = opened
  try {
    const titles = () => page.locator('.kxed-panel-tab-link').allTextContents()
    assert.deepEqual(await titles(), ['Orders', 'Home'])
    assert.equal(await page.getAttribute('.kxed-panel-tab-link >> nth=0', 'href'), '/orders?page=2')
    assert.equal(await page.getAttribute('.kxed-panel-tab-link >> nth=1', 'aria-current'), 'page')
    assert.equal(await page.getAttribute('.kxed-panel-tab-close >> nth=0', 'aria-labelledby'), 'kxed-panel-tabs-close kxed-panel-tab-0')
    assert.equal(await page.isVisible('#others'), true)
    await page.click('.kxed-panel-tab-close >> nth=0')
    await nextFrame(page)
    assert.deepEqual(await titles(), ['Home'])
    assert.equal(await page.locator('.kxed-panel-tab-close').count(), 0)
    assert.equal(await page.isVisible('#others'), false)
    assert.equal(new URL(page.url()).pathname, '/')
    assert.deepEqual(JSON.parse(await page.evaluate(() => localStorage.getItem('kxed-tabs:admin'))), [{ path: '/', href: '/', title: 'Home' }])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('kxedTabsBar keeps the home tab first without a close button', async () => {
  const bar = BAR.replace('data-kxed-tab-path="/" data-kxed-tab-title="Home"', 'data-kxed-tab-path="/orders" data-kxed-tab-title="Orders" data-kxed-tab-home="/" data-kxed-tab-home-title="Home"')
  const opened = await openPage(browser, bar, { init: SEEDED })
  const { page } = opened
  try {
    assert.deepEqual(await page.locator('.kxed-panel-tab-link').allTextContents(), ['Home', 'Orders'])
    assert.equal(await page.getAttribute('.kxed-panel-tab >> nth=0', 'data-kxed-pinned'), 'true')
    assert.equal(await page.locator('.kxed-panel-tab >> nth=0').locator('.kxed-panel-tab-close').count(), 0)
    assert.equal(await page.locator('.kxed-panel-tab-close').count(), 1)
    assert.equal(await page.isVisible('#others'), false)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('kxedTabsBar closeOthers keeps only the current page', async () => {
  const opened = await openPage(browser, BAR, { init: SEEDED })
  const { page } = opened
  try {
    await page.click('#others')
    await nextFrame(page)
    assert.deepEqual(await page.locator('.kxed-panel-tab-link').allTextContents(), ['Home'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
