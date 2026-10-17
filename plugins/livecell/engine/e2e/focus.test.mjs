import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, launch, open, within } from './support.mjs'

// 缺省焦点环是 livecell.css 里特指度为 0 的基础规则：组件自己写的内偏移在 Fly 页面里照样生效，
// 不挂 Fly 的普通链接也有焦点环。只有键盘移动焦点才稳定触发 :focus-visible，所以一律按 Tab 找目标。
const [LIGHT] = MODES
const TAB_LIMIT = 60
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

function focusedRing(page, selector) {
  return page.evaluate((target) => {
    const element = document.activeElement
    if (!element?.matches(target)) return null
    const style = getComputedStyle(element)
    return { style: style.outlineStyle, offset: style.outlineOffset }
  }, selector)
}

async function tabTo(page, selector) {
  for (let step = 0; step < TAB_LIMIT; step += 1) {
    await page.keyboard.press('Tab')
    const ring = await focusedRing(page, selector)
    if (ring) return ring
  }
  throw new Error(`Tab never reached ${selector}`)
}

const token = (page, name) => page.evaluate((property) => getComputedStyle(document.documentElement).getPropertyValue(property).trim(), name)

test('a Fly navigation item keeps its inset focus ring', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    const ring = await tabTo(page, '.kxed-nav-item')
    assert.deepEqual(ring, { style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

test('a tab keeps its inset focus ring', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    const ring = await tabTo(page, '.kxed-tab')
    assert.deepEqual(ring, { style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

test('a menu item reached with the arrow keys keeps its inset focus ring', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await tabTo(page, '.kxed-menu-trigger')
    await page.keyboard.press('Enter')
    await page.waitForFunction(() => document.activeElement?.closest('.kxed-menu-panel'))
    await page.keyboard.press('ArrowDown')
    await page.waitForFunction(() => document.activeElement?.matches('.kxed-menu-panel .kxed-menu-item'))
    const ring = await focusedRing(page, '.kxed-menu-panel .kxed-menu-item')
    assert.deepEqual(ring, { style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

const USER_MENU_ITEM = '.kxed-user-menu-panel .kxed-user-menu-items > [role="menuitem"]'

async function openUserMenu(page) {
  await tabTo(page, '.kxed-user-menu-trigger')
  await page.keyboard.press('Enter')
  await page.waitForFunction((item) => document.activeElement?.matches(item), USER_MENU_ITEM)
}

test('the user menu moves focus with the arrow keys and keeps an inset focus ring', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openUserMenu(page)
    const first = await page.evaluate(() => document.activeElement.textContent)
    await page.keyboard.press('ArrowDown')
    await page.waitForFunction(([item, text]) => document.activeElement?.matches(item) && document.activeElement.textContent !== text, [USER_MENU_ITEM, first])
    const ring = await focusedRing(page, USER_MENU_ITEM)
    assert.deepEqual(ring, { style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

test('Escape closes the user menu and returns focus to its trigger', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openUserMenu(page)
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => document.activeElement?.matches('.kxed-user-menu-trigger'))
    assert.equal(await page.evaluate(() => document.activeElement.getAttribute('aria-expanded')), 'false')
  })
})

// foundation 的 /panel 顶栏挂着提交式租户切换器：Acme 是当前租户，条目是提交到 /tenants/switch 的 POST 表单。
const TENANT_ITEM = '.kxed-tenant-switcher-panel [role="menuitem"]'
const focusedTenant = (page, name) => page.waitForFunction(([item, text]) => document.activeElement?.matches(item) && document.activeElement.textContent === text, [TENANT_ITEM, name])

async function openTenantSwitcher(page) {
  await tabTo(page, '.kxed-tenant-switcher-trigger')
  await page.keyboard.press('Enter')
  await focusedTenant(page, 'Acme')
}

test('the tenant switcher roams with the arrow keys, keeps a valid menu tree and returns focus on Escape', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openTenantSwitcher(page)
    await page.keyboard.press('ArrowDown')
    await focusedTenant(page, 'Globex')
    assert.deepEqual(await focusedRing(page, TENANT_ITEM), { style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
    assert.deepEqual(await axe(page), [])
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => document.activeElement?.matches('.kxed-tenant-switcher-trigger'))
    assert.equal(await page.evaluate(() => document.activeElement.getAttribute('aria-expanded')), 'false')
  })
})

test('choosing a tenant posts it with the CSRF token to the switch endpoint', async () => {
  const endpoint = (context) => context.route('**/tenants/switch', (route) => route.fulfill({ status: 200, contentType: 'text/html', body: '<!doctype html><title>Switched</title>' }))
  await within(await open(browser, '/panel', LIGHT, endpoint), async (page) => {
    await openTenantSwitcher(page)
    await page.keyboard.press('ArrowDown')
    await focusedTenant(page, 'Globex')
    const [request] = await Promise.all([page.waitForRequest('**/tenants/switch'), page.keyboard.press('Enter')])
    assert.equal(request.method(), 'POST')
    assert.deepEqual(Object.fromEntries(new URLSearchParams(request.postData())), { csrf: 'foundation-demo', tenant: 'globex' })
    await page.waitForURL('**/tenants/switch')
  })
})

test('the user menu keeps a valid menu tree while open', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openUserMenu(page)
    assert.deepEqual(await axe(page), [])
  })
})

test('a focused modal panel draws no focus ring of its own', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Save', exact: true }).focus()
    await page.keyboard.press('Enter')
    await page.getByRole('dialog', { name: 'Save profile' }).waitFor()
    const style = await page.evaluate(() => {
      const panel = document.querySelector('.kxed-modal:not([hidden]) .kxed-modal-panel[tabindex]')
      panel.focus()
      return document.activeElement === panel ? getComputedStyle(panel).outlineStyle : null
    })
    assert.equal(style, 'none')
  })
})

test('a plain link outside Fly shows the default focus ring', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const ring = await tabTo(page, 'a[href="/b"]')
    assert.deepEqual(ring, { style: 'solid', offset: await token(page, '--kxed-focus-offset') })
  })
})
