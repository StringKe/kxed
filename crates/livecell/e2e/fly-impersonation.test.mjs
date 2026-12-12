import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { horizontalOverflow, launch } from './support.mjs'

// 模拟登录挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// olivia 是运维租户 ops 的 operator，模拟 acme 的成员 bob；每条用例在自己的浏览器上下文里进入并退出模拟，不改业务数据。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const BANNER = '.kxed-fly-impersonating > .kxed-alert'
let browser

async function signInOperator(page, returnTo) {
  const login = new URL('/account/login', BASE)
  if (returnTo) login.searchParams.set('return_to', returnTo)
  await page.goto(login.href)
  await page.locator('input[name="username"]').fill('olivia')
  await page.locator('input[name="password"]').fill(PASSWORD)
  const [redirect] = await Promise.all([page.waitForResponse((response) => response.request().method() === 'POST' && new URL(response.url()).pathname === '/account/login'), page.waitForURL((url) => !url.pathname.startsWith('/account/login')), page.locator('form button[type="submit"]').click()])
  assert.equal(redirect.status(), 303)
  const expected = returnTo ?? '/t/ops/users'
  assert.equal(redirect.headers().location, expected)
  assert.equal(new URL(page.url()).pathname, expected)
}

async function actAsBob(viewport) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  const page = await context.newPage()
  await signInOperator(page)
  await page.getByRole('row').filter({ hasText: 'bob' }).first().waitFor()
  const confirm = await page.evaluate(() => {
    const row = [...document.querySelectorAll('tr')].find((tr) => tr.textContent.includes('bob'))
    return row?.querySelector('a[href*="/account/impersonate"]')?.getAttribute('href')
  })
  assert.ok(confirm, 'the users page offers acting as bob')
  await page.goto(`${BASE}${confirm}`)
  return { context, page, close: () => context.close() }
}

describe('fly-tenant impersonation', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('an explicit return to orders is honored and still denied to the operator', async () => {
    const context = await browser.newContext({ locale: 'en' })
    try {
      const page = await context.newPage()
      await signInOperator(page, '/t/ops/orders')
      await page.getByRole('heading', { name: 'Access denied' }).waitFor()
      for (const path of ['login', 'register', 'tenant?tenant=ops']) {
        const home = await page.goto(`${BASE}/account/${path}`)
        assert.equal(home.status(), 200)
        assert.equal(new URL(page.url()).pathname, '/t/ops/users', path)
      }
    } finally {
      await context.close()
    }
  })

  test('the account workspace and confirmation pages use the operator home unless a valid return path is given', async () => {
    const context = await browser.newContext({ locale: 'en' })
    try {
      const page = await context.newPage()
      await signInOperator(page)
      const back = page.getByRole('link', { name: 'Back to panel', exact: true })
      for (const section of ['profile', 'sessions', 'logout']) {
        for (const [target, expected] of [
          [null, '/t/ops/users'],
          ['/t/ops/tenants?scope=all', '/t/ops/tenants?scope=all'],
          ['/t/ops/orders', '/t/ops/orders'],
          ['//example.invalid/blocked', '/t/ops/users'],
        ]) {
          const url = new URL(`/account/${section}`, BASE)
          if (target) url.searchParams.set('return_to', target)
          const response = await page.goto(url.href)
          assert.equal(response.status(), 200)
          assert.equal(await back.getAttribute('href'), expected, url.href)
        }
      }
    } finally {
      await context.close()
    }
  })

  test('the confirm page, entering and leaving land on pages the operator can use', async () => {
    const { page, close } = await actAsBob({ width: 1440, height: 900 })
    try {
      const back = await page.getByRole('link', { name: 'Back to panel', exact: true }).getAttribute('href')
      assert.notEqual(back, '/t/ops/orders', 'the back link does not lead to the operator tenant home')
      await Promise.all([page.waitForURL('**/account/profile'), page.locator('form button[type="submit"]').click()])
      await page.locator('.kxed-alert').filter({ hasText: 'You are acting as' }).waitFor()

      await page.goto(`${BASE}/account/stop-impersonating`)
      await Promise.all([page.waitForURL('**/account/profile'), page.locator('form button[type="submit"]').click()])
      assert.equal(await page.locator('.kxed-alert').filter({ hasText: 'You are acting as' }).count(), 0)
      assert.equal(await page.locator('input[name="display_name"]').inputValue(), 'Olivia')
      const panel = page.getByRole('link', { name: 'Back to panel', exact: true })
      assert.equal(await panel.getAttribute('href'), '/t/ops/users')
      await Promise.all([page.waitForURL('**/t/ops/users'), panel.click()])
      await page.getByRole('row').filter({ hasText: 'bob' }).first().waitFor()
    } finally {
      await close()
    }
  })

  for (const viewport of [
    { width: 1440, height: 900 },
    { width: 375, height: 812 },
  ]) {
    test(`the panel banner keeps its text readable and apart from the page at ${viewport.width}px`, async () => {
      const { page, close } = await actAsBob(viewport)
      try {
        await Promise.all([page.waitForURL('**/account/profile'), page.locator('form button[type="submit"]').click()])
        await Promise.all([page.waitForURL('**/t/acme/**'), page.getByRole('button', { name: /Switch to Acme/ }).click()])
        const banner = page.locator(BANNER)
        await banner.waitFor()
        const boxes = await page.evaluate((selector) => {
          const alert = document.querySelector(selector)
          const box = (node) => node?.getBoundingClientRect().toJSON()
          return {
            alert: box(alert),
            title: box(alert.querySelector('.kxed-alert-title')),
            actions: box(alert.querySelector('.kxed-alert-actions')),
            next: box(alert.nextElementSibling),
          }
        }, BANNER)
        const summary = JSON.stringify({ viewport, boxes })
        assert.ok(boxes.next.top - boxes.alert.bottom >= 8, `the banner is spaced from the page: ${summary}`)
        assert.ok(boxes.title.width >= boxes.alert.width * 0.6, `the banner text is not squeezed: ${summary}`)
        if (viewport.width < 640) assert.ok(boxes.actions.top >= boxes.title.bottom, `the action wraps below the text: ${summary}`)
        assert.ok(boxes.alert.right <= viewport.width, summary)
        assert.equal(await horizontalOverflow(page), 0, summary)
      } finally {
        await close()
      }
    })
  }
})
