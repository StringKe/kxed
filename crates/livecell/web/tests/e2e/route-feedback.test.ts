import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, BrowserContext, Page } from 'playwright-core'
import { MODES, launch, open, within } from './support'

type ProbeWindow = typeof window & { __skeletonSeen: boolean; __ran: string[] }

// /panel 的侧栏有分组标题；回包整体晚到 delay 毫秒，模拟慢网络。
const [LIGHT] = MODES
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

function slowServer() {
  const control = {
    delay: 0,
    prepare: (context: BrowserContext) =>
      context.route('**/_livecell', async (route) => {
        if (!control.delay || route.request().method() !== 'POST') return route.continue()
        const response = await route.fetch()
        await new Promise((resolve) => setTimeout(resolve, control.delay))
        await route.fulfill({ response })
      }),
  }
  return control
}

const current = (page: Page) => page.evaluate(() => [...document.querySelectorAll('.kxed-panel-sidebar a[data-kxed-active]')].map((link) => link.getAttribute('href')))

// 折叠收窄途中分组标题不被挤成竖排：逐个采样每个标题的高度都不超过一行；折叠后只留细分隔线，组间距与组内间距同量级，首组不留空隙。
it('折叠侧栏时分组标题不会挤成竖排，折叠后组间只留分隔线', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.locator('.kxed-panel-sidebar-collapse button').waitFor()
    const wanted = await page.evaluate(() => window.element('.kxed-panel').dataset.kxedSidebar === 'open')
    expect(wanted, '侧栏起始是展开的').toBeTruthy()
    const samples = await page.evaluate(async () => {
      const taken: { height: number; line: number }[][] = []
      const take = () => taken.push([...document.querySelectorAll('.kxed-panel-sidebar .kxed-nav-group-label')].map((label) => ({ height: label.getBoundingClientRect().height, line: parseFloat(getComputedStyle(label).lineHeight) })))
      window.element('.kxed-panel-sidebar-collapse button').click()
      await new Promise<void>((resolve) => {
        const timer = setInterval(take, 16)
        setTimeout(() => (clearInterval(timer), resolve()), 700)
      })
      return taken.flat()
    })
    expect(samples.length > 20).toBeTruthy()
    expect(
      samples.filter((sample) => sample.height > sample.line * 1.5),
      '侧栏收窄途中有标题折成了多行',
    ).toStrictEqual([])
    await page.waitForFunction(() => window.element('.kxed-panel-sidebar').getBoundingClientRect().width < 80)
    const layout = await page.evaluate(() => {
      const groups = [...document.querySelectorAll('.kxed-panel-sidebar .kxed-nav-group')]
      const items = (group: Element) => [...group.querySelectorAll('.kxed-nav-item')].map((item) => item.getBoundingClientRect())
      const first = items(window.defined(groups[0]))
      const second = items(window.defined(groups[1]))
      return {
        headers: groups.map((group) => window.element('.kxed-nav-group-header', group).getBoundingClientRect().height),
        labelOpacity: getComputedStyle(window.element('.kxed-nav-group-label', window.defined(groups[1]))).opacity,
        within: window.defined(first[1]).top - window.defined(first[0]).bottom,
        between: window.defined(second[0]).top - window.defined(first[first.length - 1]).bottom,
      }
    })
    expect(layout.headers[0], '首组不需要分隔带').toBe(0)
    expect(
      layout.headers.slice(1).every((height) => height > 0 && height < 16),
      JSON.stringify(layout),
    ).toBeTruthy()
    expect(layout.labelOpacity).toBe('0')
    expect(layout.between > 0 && layout.between <= layout.within * 3, `组间距 ${layout.between}px，组内间距 ${layout.within}px`).toBeTruthy()
  })
})

// 点击后当前项立刻是被点的链接；往返超过阈值才换上占位，原内容收起；响应到达后占位与忙碌标记一并撤掉。
it('点击侧栏链接后当前项立即移动，超过延迟才出占位，响应到达后落到新页面', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    expect(await current(page)).toStrictEqual(['/panel'])
    slow.delay = 1500
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    expect(await current(page)).toStrictEqual(['/overlays'])
    expect(new URL(page.url()).pathname, '请求仍在途中').toBe('/panel')
    const skeleton = page.locator('.kxed-route-skeleton')
    await skeleton.waitFor()
    expect(await skeleton.getAttribute('aria-hidden')).toBe('true')
    expect(await page.locator('.kxed-panel-content-inner').isHidden(), '原内容让位给占位').toBe(true)
    expect(await page.locator('.kxed-panel-sidebar').isVisible(), '侧栏保留').toBe(true)
    const bar = page.locator('.kxed-route-progress')
    await bar.waitFor()
    const box = await bar.boundingBox()
    expect(box?.y === 0 && box.height >= 2 && box.width > 0, '进度条贴在视口顶部').toBeTruthy()
    await page.waitForURL((url) => url.pathname === '/overlays')
    await skeleton.waitFor({ state: 'detached' })
    await bar.waitFor({ state: 'detached' })
    expect(await page.locator('[data-livecell-page][data-kxed-leaving]').count()).toBe(0)
  })
})

it('响应在延迟内到达时不闪占位，立即出现的进度条正常收尾', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.evaluate(() => {
      ;(window as ProbeWindow).__skeletonSeen = false
      new MutationObserver(() => {
        if (document.querySelector('.kxed-route-skeleton')) (window as ProbeWindow).__skeletonSeen = true
      }).observe(document.body, { childList: true, subtree: true })
    })
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    await page.waitForURL((url) => url.pathname === '/overlays')
    await page.locator('.kxed-route-progress').waitFor({ state: 'detached' })
    expect(await page.evaluate(() => (window as ProbeWindow).__skeletonSeen)).toBe(false)
  })
})

it('链接声明了占位形状时，页面加载期间用该形状', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    slow.delay = 1500
    const link = page.locator('.kxed-panel-sidebar a[href="/detail"]')
    await link.evaluate((element) => element.setAttribute('data-kxed-skeleton', 'dashboard'))
    await link.click()
    await page.locator('.kxed-route-skeleton .kxed-sk-stat').first().waitFor()
    expect(await page.locator('.kxed-route-skeleton .kxed-sk-stat').count()).toBe(4)
    await page.waitForURL((url) => url.pathname === '/detail')
  })
})

// 折叠途中文字先淡出：侧栏收到一半宽以内时，任何分组标题与条目文字都已看不见，不会露出被截断的字。
it('折叠时所有文字在侧栏窄到截断它之前就已隐藏', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.locator('.kxed-panel-sidebar-collapse button').waitFor()
    const cut = await page.evaluate(async () => {
      const side = window.element('.kxed-panel-sidebar')
      const labels = [...side.querySelectorAll('.kxed-nav-group-label, .kxed-nav-item-label')]
      const seen: [number, string][] = []
      window.element('.kxed-panel-sidebar-collapse button').click()
      await new Promise<void>((resolve) => {
        const started = performance.now()
        const frame = () => {
          const width = side.getBoundingClientRect().width
          for (const label of labels) if (width < 160 && Number(getComputedStyle(label).opacity) > 0.5) seen.push([Math.round(width), label.textContent.trim()])
          if (performance.now() - started < 600) requestAnimationFrame(frame)
          else resolve()
        }
        frame()
      })
      return seen
    })
    expect(cut).toStrictEqual([])
  })
})

// 视口跨过窄屏断点是自动换形态：抽屉开合与折叠偏好分开，桌面侧栏的栏宽、分组标题与文字都不播过渡，只有用户点折叠键才动。
it('跨过窄屏断点时不改折叠偏好，也不播侧栏过渡', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.locator('.kxed-panel-sidebar-collapse button').waitFor()
    await page.waitForFunction(() => window.element('.kxed-panel').dataset.kxedSidebarReady === 'true')
    await page.evaluate(() => {
      ;(window as ProbeWindow).__ran = []
      document.addEventListener('transitionrun', (event) => !(event.target as Element).matches('.kxed-panel-sidebar') && (window as ProbeWindow).__ran.push(`${event.propertyName} ${(event.target as Element).className}`), true)
    })
    const state = () => page.evaluate(() => [window.element('.kxed-panel').dataset.kxedSidebar, window.element('.kxed-panel').dataset.kxedDrawer])
    await page.setViewportSize({ width: 390, height: 844 })
    await page.waitForFunction(() => window.element('.kxed-panel').dataset.kxedDrawer === 'closed')
    expect(await state(), '收起的抽屉不等于折叠的侧栏').toStrictEqual(['open', 'closed'])
    await page.setViewportSize({ width: 1440, height: 900 })
    await page.waitForTimeout(150)
    expect(await state()).toStrictEqual(['open', 'closed'])
    expect(await page.evaluate(() => (window as ProbeWindow).__ran)).toStrictEqual([])
    await page.waitForFunction(() => window.element('.kxed-panel').dataset.kxedSidebarReady === 'true')
    await page.locator('.kxed-panel-sidebar-collapse button').click()
    await page.waitForFunction(() => (window as ProbeWindow).__ran.length > 0)
    expect(await state(), '点折叠键仍播放折叠动画').toStrictEqual(['collapsed', 'closed'])
  })
})

// 减少动态效果：占位照常出现，呼吸动画的时长归零。
it('减少动态效果时占位照常出现，呼吸动画时长为零', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    slow.delay = 1500
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    const line = page.locator('.kxed-route-skeleton .kxed-sk-line').first()
    await line.waitFor()
    expect(await line.evaluate((element) => getComputedStyle(element).animationDuration)).toBe('0s')
    await page.waitForURL((url) => url.pathname === '/overlays')
  })
})

// 占位块带流动的高光，进度条在动画期内推进：两次采样之间宽度单调增加。
it('请求在途时占位块有流动高光，进度条持续推进', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    slow.delay = 1500
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    const line = page.locator('.kxed-route-skeleton .kxed-sk-line').first()
    await line.waitFor()
    expect(await line.evaluate((element) => getComputedStyle(element).animationName)).toBe('kxed-shimmer')
    const width = () => page.locator('.kxed-route-progress').evaluate((element) => element.getBoundingClientRect().width)
    const first = await width()
    await page.waitForTimeout(250)
    expect((await width()) > first, '进度条在推进').toBeTruthy()
    await page.waitForURL((url) => url.pathname === '/overlays')
  })
})

// 只改查询串的链接是页内刷新：忙碌在链接上，整页不离开、不出占位。
it('只改查询串的链接原地刷新，不离开页面、不出占位', async () => {
  const slow = slowServer()
  await within(await open(browser, '/users', LIGHT, slow.prepare), async (page) => {
    slow.delay = 1500
    const sort = page.locator('.kxed-table a[data-livecell-navigate][href*="sort"]').first()
    await sort.click()
    await page.waitForFunction(() => document.querySelector('.kxed-table a[data-kxed-busy="true"]'))
    await page.waitForTimeout(400)
    expect(await sort.getAttribute('data-kxed-busy')).toBe('true')
    expect(await page.locator('.kxed-route-skeleton').count()).toBe(0)
    expect(await page.locator('[data-livecell-page][data-kxed-leaving]').count()).toBe(0)
    await page.waitForFunction(() => !document.querySelector('.kxed-table a[data-kxed-busy="true"]'))
  })
})
