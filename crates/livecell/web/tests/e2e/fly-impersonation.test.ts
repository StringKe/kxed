import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { expectAccessible, horizontalOverflow, launch, login, openFlyPage, signIn } from './support'

// 模拟登录挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// olivia 是运维租户 ops 的 operator，模拟 acme 的成员 bob；进入和退出模拟都会换掉会话，这些用例各自真实登录，不改业务数据。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const BANNER = '.kxed-fly-impersonating > .kxed-alert'
let browser: Browser

async function signInOperator(page: Page, returnTo?: string) {
  const redirect = await login(page, 'olivia', returnTo)
  const expected = returnTo ?? '/t/ops/users'
  expect(redirect.headers().location).toBe(expected)
  expect(new URL(page.url()).pathname).toBe(expected)
}

async function actAsBob(viewport: ViewportSize) {
  const { page, close } = await openFlyPage(browser, { viewport })
  await signInOperator(page)
  await page.getByRole('row').filter({ hasText: 'bob' }).first().waitFor()
  const confirm = await page.evaluate(() => {
    const row = [...document.querySelectorAll('tr')].find((tr) => tr.textContent.includes('bob'))
    return row?.querySelector('a[href*="/account/impersonate"]')?.getAttribute('href')
  })
  expect(confirm, '用户页提供模拟 bob 的入口').toBeTruthy()
  await page.goto(`${BASE}${confirm}`)
  return { page, close }
}

describe('fly-tenant 模拟登录', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('显式指定返回订单页时照办，operator 仍然无权访问', async () => {
    const { page, close } = await openFlyPage(browser)
    try {
      await signInOperator(page, '/t/ops/orders')
      await page.getByRole('heading', { name: 'Access denied' }).waitFor()
      for (const path of ['login', 'register', 'tenant?tenant=ops']) {
        const home = await page.goto(`${BASE}/account/${path}`)
        expect(home?.status()).toBe(200)
        expect(new URL(page.url()).pathname, path).toBe('/t/ops/users')
      }
    } finally {
      await close()
    }
  })

  it('账户工作区与确认页没有给出有效返回路径时回到 operator 首页', async () => {
    // 只打开这几个页面，不提交，所以用共用的会话。
    const { page, close } = await signIn(browser, 'olivia')
    try {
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
          expect(response?.status()).toBe(200)
          expect(await back.getAttribute('href'), url.href).toBe(expected)
        }
      }
    } finally {
      await close()
    }
  })

  it('确认页以及进入、退出模拟后都落在 operator 能用的页面', async () => {
    const { page, close } = await actAsBob({ width: 1440, height: 900 })
    try {
      const back = await page.getByRole('link', { name: 'Back to panel', exact: true }).getAttribute('href')
      expect(back, '返回链接不指向 operator 租户首页').not.toBe('/t/ops/orders')
      await expectAccessible(page)
      await Promise.all([page.waitForURL('**/account/profile'), page.locator('form button[type="submit"]').click()])
      await page.locator('.kxed-alert').filter({ hasText: 'You are acting as' }).waitFor()
      await expectAccessible(page)

      await page.goto(`${BASE}/account/stop-impersonating`)
      await Promise.all([page.waitForURL('**/account/profile'), page.locator('form button[type="submit"]').click()])
      expect(await page.locator('.kxed-alert').filter({ hasText: 'You are acting as' }).count()).toBe(0)
      expect(await page.locator('input[name="display_name"]').inputValue()).toBe('Olivia')
      const panel = page.getByRole('link', { name: 'Back to panel', exact: true })
      expect(await panel.getAttribute('href')).toBe('/t/ops/users')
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
    it(`${viewport.width}px 宽下面板横幅的文字可读，并与页面内容分开`, async () => {
      const { page, close } = await actAsBob(viewport)
      try {
        await Promise.all([page.waitForURL('**/account/profile'), page.locator('form button[type="submit"]').click()])
        await Promise.all([page.waitForURL('**/t/acme/**'), page.getByRole('button', { name: /Switch to Acme/ }).click()])
        const banner = page.locator(BANNER)
        await banner.waitFor()
        const boxes = await page.evaluate((selector) => {
          const alert = window.element(selector)
          const box = (node: Element | null) => window.defined(node, '横幅里的元素').getBoundingClientRect().toJSON() as DOMRect
          return {
            alert: box(alert),
            title: box(alert.querySelector('.kxed-alert-title')),
            actions: box(alert.querySelector('.kxed-alert-actions')),
            next: box(alert.nextElementSibling),
          }
        }, BANNER)
        const summary = JSON.stringify({ viewport, boxes })
        expect(boxes.next.top - boxes.alert.bottom >= 8, `横幅与页面内容留有间距: ${summary}`).toBeTruthy()
        expect(boxes.title.width >= boxes.alert.width * 0.6, `横幅文字没有被挤窄: ${summary}`).toBeTruthy()
        if (viewport.width < 576) expect(boxes.actions.top >= boxes.title.bottom, `操作换到文字下方: ${summary}`).toBeTruthy()
        expect(boxes.alert.right <= viewport.width, summary).toBeTruthy()
        expect(await horizontalOverflow(page), summary).toBe(0)
      } finally {
        await close()
      }
    })
  }
})
