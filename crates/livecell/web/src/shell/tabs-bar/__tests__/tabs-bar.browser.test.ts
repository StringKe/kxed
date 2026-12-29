import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it, vi } from 'vite-plus/test'
import { closing, currentTab, homeTab, pin, readTabs, remember, tabsKey } from '../tabs-bar'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const tab = (path: string, title = path) => ({ path, href: path, title })

it('当前页按路径只记一条，并保留查询串', () => {
  const root = fake<HTMLElement>({ dataset: { kxedTabPath: '/orders', kxedTabTitle: 'Orders' } })
  const current = currentTab(root, { pathname: '/orders', search: '?page=2' })
  expect(current).toStrictEqual({ path: '/orders', href: '/orders?page=2', title: 'Orders' })
  const tabs = remember([tab('/'), tab('/orders', 'Old')], current)
  expect(tabs).toStrictEqual([tab('/'), current])
  expect(remember(tabs, tab('/users')).map((item) => item.path)).toStrictEqual(['/', '/orders', '/users'])
  expect(currentTab(fake<HTMLElement>({ dataset: { kxedTabPath: '/orders' } }), { pathname: '/elsewhere', search: '?x=1' }).href).toBe('/orders')
})

it('关闭当前标签页时跳到右邻，没有右邻跳左邻，最后一个标签页保留', () => {
  const tabs = [tab('/a'), tab('/b'), tab('/c')]
  expect(closing(tabs, '/b', '/b')).toStrictEqual({ tabs: [tab('/a'), tab('/c')], go: '/c' })
  expect(closing(tabs, '/c', '/c')).toStrictEqual({ tabs: [tab('/a'), tab('/b')], go: '/b' })
  expect(closing(tabs, '/a', '/c')).toStrictEqual({ tabs: [tab('/b'), tab('/c')], go: null })
  expect(closing([tab('/a')], '/a', '/a')).toStrictEqual({ tabs: [tab('/a')], go: null })
})

it('首页标签固定在第一个，且不能关闭', () => {
  const home = tab('/', 'Home')
  expect(pin([tab('/a'), tab('/', 'Old')], home)).toStrictEqual([home, tab('/a')])
  expect(pin([tab('/a')], home)).toStrictEqual([home, tab('/a')])
  expect(pin([tab('/a')], null)).toStrictEqual([tab('/a')])
  expect(closing([home, tab('/a')], '/', '/a', '/')).toStrictEqual({ tabs: [home, tab('/a')], go: null })
  expect(homeTab(fake<HTMLElement>({ dataset: {} }))).toStrictEqual(null)
  expect(homeTab(fake<HTMLElement>({ dataset: { kxedTabHome: '/', kxedTabHomeTitle: 'Home' } }))).toStrictEqual(home)
})

it('已打开的标签页按登录账户分开保存，读回时只接受同源路径', () => {
  const previous = globalThis.window
  const stored = [tab('/orders'), { path: '/a', href: '/\\evil.test/', title: 'Backslash' }, { path: '/b', href: '//evil.test/', title: 'Scheme relative' }, { path: '/c', href: 'https://evil.test/', title: 'Absolute' }]
  const store = new Map([[tabsKey('kxed-tabs:admin', 'viewer-a'), JSON.stringify(stored)]])
  vi.stubGlobal('window', { localStorage: { getItem: (key: string) => store.get(key) ?? null }, location: { href: 'https://app.test/orders', origin: 'https://app.test' } })
  try {
    expect(readTabs(tabsKey('kxed-tabs:admin', 'viewer-a'))).toStrictEqual([tab('/orders')])
    expect(readTabs(tabsKey('kxed-tabs:admin', 'viewer-b')), '同一设备的另一个账户看不到这些标签页').toStrictEqual([])
    expect(readTabs(tabsKey('kxed-tabs:admin', undefined)), '没有账户身份的页面读不到登录用户的标签页').toStrictEqual([])
  } finally {
    vi.stubGlobal('window', previous)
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

it('kxedTabsBar 列出已存页面与当前页，关闭标签页时不离开当前页', async () => {
  const opened = await openPage(browser, BAR, { init: SEEDED })
  const { page } = opened
  try {
    const titles = () => page.locator('.kxed-panel-tab-link').allTextContents()
    expect(await titles()).toStrictEqual(['Orders', 'Home'])
    expect(await page.getAttribute('.kxed-panel-tab-link >> nth=0', 'href')).toBe('/orders?page=2')
    expect(await page.getAttribute('.kxed-panel-tab-link >> nth=1', 'aria-current')).toBe('page')
    expect(await page.getAttribute('.kxed-panel-tab-close >> nth=0', 'aria-labelledby')).toBe('kxed-panel-tabs-close kxed-panel-tab-0')
    expect(await page.isVisible('#others')).toBe(true)
    await page.click('.kxed-panel-tab-close >> nth=0')
    await nextFrame(page)
    expect(await titles()).toStrictEqual(['Home'])
    expect(await page.locator('.kxed-panel-tab-close').count()).toBe(0)
    expect(await page.isVisible('#others')).toBe(false)
    expect(new URL(page.url()).pathname).toBe('/')
    expect(JSON.parse(defined(await page.evaluate(() => localStorage.getItem('kxed-tabs:admin')), '已存标签页'))).toStrictEqual([{ path: '/', href: '/', title: 'Home' }])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('用键盘关闭标签页后列表重建，焦点落在补位的标签上', async () => {
  const opened = await openPage(browser, BAR, { init: SEEDED })
  const { page } = opened
  try {
    await page.getByRole('button', { name: 'Close Orders' }).focus()
    await page.keyboard.press('Enter')
    const home = page.getByRole('link', { name: 'Home' })
    await expect.poll(() => home.evaluate((node) => node === document.activeElement)).toBe(true)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('kxedTabsBar 把首页标签固定在第一个且不带关闭按钮', async () => {
  const bar = BAR.replace('data-kxed-tab-path="/" data-kxed-tab-title="Home"', 'data-kxed-tab-path="/orders" data-kxed-tab-title="Orders" data-kxed-tab-home="/" data-kxed-tab-home-title="Home"')
  const opened = await openPage(browser, bar, { init: SEEDED })
  const { page } = opened
  try {
    expect(await page.locator('.kxed-panel-tab-link').allTextContents()).toStrictEqual(['Home', 'Orders'])
    expect(await page.getAttribute('.kxed-panel-tab >> nth=0', 'data-kxed-pinned')).toBe('true')
    expect(await page.locator('.kxed-panel-tab >> nth=0').locator('.kxed-panel-tab-close').count()).toBe(0)
    expect(await page.locator('.kxed-panel-tab-close').count()).toBe(1)
    expect(await page.isVisible('#others')).toBe(false)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('kxedTabsBar 的 closeOthers 只保留当前页', async () => {
  const opened = await openPage(browser, BAR, { init: SEEDED })
  const { page } = opened
  try {
    await page.click('#others')
    await nextFrame(page)
    expect(await page.locator('.kxed-panel-tab-link').allTextContents()).toStrictEqual(['Home'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
