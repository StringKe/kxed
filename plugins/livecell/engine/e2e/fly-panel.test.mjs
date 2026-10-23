import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// Panel 顶栏挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser

async function signIn(username, tenant = 'acme') {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL(`**/t/${tenant}/**`), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function createOrder(page, reference) {
  await page.goto(`${BASE}/t/acme/orders/create`)
  await page.locator('input[name$="reference"]').fill(reference)
  await page.locator('input[name$="title"]').fill(`Search check ${reference}`)
  await page.locator('input[name$="amount"]').fill('7')
  await page.getByRole('button', { name: 'Create', exact: true }).click()
  await page.waitForURL((url) => !url.pathname.endsWith('/create'))
}

function searchBox(page) {
  return page.getByRole('combobox', { name: 'Search records' })
}

describe('fly-tenant panel topbar', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('global search finds an order by reference and opens it from the keyboard', async () => {
    const { page, close } = await signIn('alice')
    try {
      const reference = `FIND-${Date.now()}`
      await createOrder(page, reference)
      // 首页注册在 `/t/{tenant}`，带结尾斜杠的地址不是同一条路由。
      await page.goto(`${BASE}/t/acme`)
      const box = searchBox(page)
      await box.fill('F')
      await page.getByText('Keep typing to search').waitFor()
      await box.fill(reference)
      const results = page.getByRole('listbox')
      await results.getByText('Orders', { exact: true }).waitFor()
      const hit = results.getByRole('option', { name: reference })
      await hit.waitFor()
      assert.equal(await results.getByRole('option').count(), 1)
      await box.press('ArrowDown')
      await Promise.all([page.waitForURL(/\/t\/acme\/orders\/\d+$/), box.press('Enter')])
      await page.getByRole('heading', { name: reference }).waitFor()
    } finally {
      await close()
    }
  })

  test('another tenant finds nothing and is told so', async () => {
    const admin = await signIn('alice')
    const reference = `HIDDEN-${Date.now()}`
    try {
      await createOrder(admin.page, reference)
    } finally {
      await admin.close()
    }
    const { page, close } = await signIn('carol', 'globex')
    try {
      await searchBox(page).fill(reference)
      const results = page.getByRole('listbox')
      await results.getByText('No results').waitFor()
      assert.equal(await results.getByRole('option').count(), 0)
      assert.equal(await results.getByText('Orders', { exact: true }).count(), 0)
    } finally {
      await close()
    }
  })

  test('the bell opens the seeded welcome notification and mark all as read clears the count', async () => {
    // 种子给每个账户写一条欢迎站内信；只有这个用例动 carol 的站内信。
    const { page, close } = await signIn('carol', 'globex')
    try {
      const bell = page.getByRole('button', { name: /^Notifications, \d+ unread$/ })
      await bell.waitFor()
      await bell.click()
      const drawer = page.getByRole('dialog', { name: 'Notifications' })
      await drawer.getByText('Welcome to the order back office').waitFor()
      await drawer.getByText('Unread', { exact: true }).first().waitFor()
      await drawer.getByRole('button', { name: 'Mark all as read' }).click()
      await page.getByRole('button', { name: 'Notifications', exact: true }).waitFor()
      // 按钮留在原处变为不可用，焦点不会因为它被移除而落到 body；它的 aria-disabled 由 runtime 忙碌态在命令结束时复原，所以看 data-kxed-disabled。
      const readAll = drawer.getByRole('button', { name: 'Mark all as read' })
      assert.equal(await readAll.getAttribute('data-kxed-disabled'), '')
      assert.equal(await readAll.getAttribute('data-livecell-click'), null)
      assert.equal(await drawer.getByText('Unread', { exact: true }).count(), 0)
      await page.keyboard.press('Escape')
      await drawer.waitFor({ state: 'hidden' })
      assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Notifications')
      await page.reload()
      await page.getByRole('button', { name: 'Notifications', exact: true }).waitFor()
    } finally {
      await close()
    }
  })

  test('escape closes the result panel and keeps the term', async () => {
    const { page, close } = await signIn('bob')
    try {
      const box = searchBox(page)
      await box.fill('no-such-order-anywhere')
      const results = page.getByRole('listbox')
      await results.getByText('No results').waitFor()
      await box.press('Escape')
      await results.waitFor({ state: 'hidden' })
      assert.equal(await box.inputValue(), 'no-such-order-anywhere')
    } finally {
      await close()
    }
  })
})
