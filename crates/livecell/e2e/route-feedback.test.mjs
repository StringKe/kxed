import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// /panel 的侧栏有分组标题；回包整体晚到 delay 毫秒，模拟慢网络。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

function slowServer() {
  const control = { delay: 0 }
  control.prepare = (context) =>
    context.route('**/_livecell', async (route) => {
      if (!control.delay || route.request().method() !== 'POST') return route.continue()
      const response = await route.fetch()
      await new Promise((resolve) => setTimeout(resolve, control.delay))
      await route.fulfill({ response })
    })
  return control
}

const current = (page) => page.evaluate(() => [...document.querySelectorAll('.kxed-panel-sidebar a[data-kxed-active]')].map((link) => link.getAttribute('href')))

// 折叠收窄途中分组标题不被挤成竖排：逐个采样每个标题的高度都不超过一行；折叠后只留细分隔线，组间距与组内间距同量级，首组不留空隙。
test('collapsing the sidebar never stacks a group title vertically and leaves only a divider between groups', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.locator('.kxed-panel-sidebar-collapse button').waitFor()
    const wanted = await page.evaluate(() => document.querySelector('.kxed-panel').dataset.kxedSidebar === 'open')
    assert.ok(wanted, 'the sidebar starts expanded')
    const samples = await page.evaluate(async () => {
      const taken = []
      const take = () => taken.push([...document.querySelectorAll('.kxed-panel-sidebar .kxed-nav-group-label')].map((label) => ({ height: label.getBoundingClientRect().height, line: parseFloat(getComputedStyle(label).lineHeight) })))
      document.querySelector('.kxed-panel-sidebar-collapse button').click()
      await new Promise((resolve) => {
        const timer = setInterval(take, 16)
        setTimeout(() => (clearInterval(timer), resolve()), 700)
      })
      return taken.flat()
    })
    assert.ok(samples.length > 20)
    assert.deepEqual(
      samples.filter((sample) => sample.height > sample.line * 1.5),
      [],
      'a title wrapped onto several lines while the sidebar narrowed',
    )
    await page.waitForFunction(() => document.querySelector('.kxed-panel-sidebar').getBoundingClientRect().width < 80)
    const layout = await page.evaluate(() => {
      const groups = [...document.querySelectorAll('.kxed-panel-sidebar .kxed-nav-group')]
      const items = (group) => [...group.querySelectorAll('.kxed-nav-item')].map((item) => item.getBoundingClientRect())
      const first = items(groups[0])
      const second = items(groups[1])
      return {
        headers: groups.map((group) => group.querySelector('.kxed-nav-group-header').getBoundingClientRect().height),
        labelOpacity: getComputedStyle(groups[1].querySelector('.kxed-nav-group-label')).opacity,
        within: first[1].top - first[0].bottom,
        between: second[0].top - first[first.length - 1].bottom,
      }
    })
    assert.equal(layout.headers[0], 0, 'the first group needs no divider band')
    assert.ok(
      layout.headers.slice(1).every((height) => height > 0 && height < 16),
      JSON.stringify(layout),
    )
    assert.equal(layout.labelOpacity, '0')
    assert.ok(layout.between > 0 && layout.between <= layout.within * 3, `groups are ${layout.between}px apart against ${layout.within}px inside a group`)
  })
})

// 点击后当前项立刻是被点的链接；往返超过阈值才换上占位，原内容收起；响应到达后占位与忙碌标记一并撤掉。
test('a sidebar click moves the current item at once, shows the skeleton only after the delay and settles on the new page', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    assert.deepEqual(await current(page), ['/panel'])
    slow.delay = 1500
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    assert.deepEqual(await current(page), ['/overlays'])
    assert.equal(new URL(page.url()).pathname, '/panel', 'the request is still in flight')
    const skeleton = page.locator('.kxed-route-skeleton')
    await skeleton.waitFor()
    assert.equal(await skeleton.getAttribute('aria-hidden'), 'true')
    assert.equal(await page.locator('.kxed-panel-content-inner').isHidden(), true, 'the old content gives way to the skeleton')
    assert.equal(await page.locator('.kxed-panel-sidebar').isVisible(), true, 'the sidebar stays')
    const bar = page.locator('.kxed-route-progress')
    await bar.waitFor()
    const box = await bar.boundingBox()
    assert.ok(box && box.y === 0 && box.height >= 2 && box.width > 0, 'a progress bar sits at the top of the viewport')
    await page.waitForURL((url) => url.pathname === '/overlays')
    await skeleton.waitFor({ state: 'detached' })
    await bar.waitFor({ state: 'detached' })
    assert.equal(await page.locator('[data-livecell-page][data-kxed-leaving]').count(), 0)
  })
})

test('a response inside the delay never flashes a skeleton and settles the immediate progress bar', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.evaluate(() => {
      window.__skeletonSeen = false
      new MutationObserver(() => {
        if (document.querySelector('.kxed-route-skeleton')) window.__skeletonSeen = true
      }).observe(document.body, { childList: true, subtree: true })
    })
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    await page.waitForURL((url) => url.pathname === '/overlays')
    await page.locator('.kxed-route-progress').waitFor({ state: 'detached' })
    assert.equal(await page.evaluate(() => window.__skeletonSeen), false)
  })
})

test('a link declaring a skeleton shape gets that shape while its page loads', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    slow.delay = 1500
    const link = page.locator('.kxed-panel-sidebar a[href="/detail"]')
    await link.evaluate((element) => element.setAttribute('data-kxed-skeleton', 'dashboard'))
    await link.click()
    await page.locator('.kxed-route-skeleton .kxed-sk-stat').first().waitFor()
    assert.equal(await page.locator('.kxed-route-skeleton .kxed-sk-stat').count(), 4)
    await page.waitForURL((url) => url.pathname === '/detail')
  })
})

// 折叠途中文字先淡出：侧栏收到一半宽以内时，任何分组标题与条目文字都已看不见，不会露出被截断的字。
test('collapsing hides every label before the sidebar gets narrow enough to cut it', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.locator('.kxed-panel-sidebar-collapse button').waitFor()
    const cut = await page.evaluate(async () => {
      const side = document.querySelector('.kxed-panel-sidebar')
      const labels = [...side.querySelectorAll('.kxed-nav-group-label, .kxed-nav-item-label')]
      const seen = []
      document.querySelector('.kxed-panel-sidebar-collapse button').click()
      await new Promise((resolve) => {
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
    assert.deepEqual(cut, [])
  })
})

// 视口跨过窄屏断点是自动换形态：抽屉开合与折叠偏好分开，桌面侧栏的栏宽、分组标题与文字都不播过渡，只有用户点折叠键才动。
test('crossing the narrow breakpoint leaves the fold preference alone and plays no sidebar transition', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await page.locator('.kxed-panel-sidebar-collapse button').waitFor()
    await page.waitForFunction(() => document.querySelector('.kxed-panel').dataset.kxedSidebarReady === 'true')
    await page.evaluate(() => {
      window.__ran = []
      document.addEventListener('transitionrun', (event) => !event.target.matches('.kxed-panel-sidebar') && window.__ran.push(`${event.propertyName} ${event.target.className}`), true)
    })
    const state = () => page.evaluate(() => [document.querySelector('.kxed-panel').dataset.kxedSidebar, document.querySelector('.kxed-panel').dataset.kxedDrawer])
    await page.setViewportSize({ width: 390, height: 844 })
    await page.waitForFunction(() => document.querySelector('.kxed-panel').dataset.kxedDrawer === 'closed')
    assert.deepEqual(await state(), ['open', 'closed'], 'a closed drawer is not a collapsed sidebar')
    await page.setViewportSize({ width: 1440, height: 900 })
    await page.waitForTimeout(150)
    assert.deepEqual(await state(), ['open', 'closed'])
    assert.deepEqual(await page.evaluate(() => window.__ran), [])
    await page.waitForFunction(() => document.querySelector('.kxed-panel').dataset.kxedSidebarReady === 'true')
    await page.locator('.kxed-panel-sidebar-collapse button').click()
    await page.waitForFunction(() => window.__ran.length > 0)
    assert.deepEqual(await state(), ['collapsed', 'closed'], 'a click on the toggle still animates the fold')
  })
})

// 减少动态效果：占位照常出现，呼吸动画的时长归零。
test('under reduced motion the skeleton appears without its pulse', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    slow.delay = 1500
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    const line = page.locator('.kxed-route-skeleton .kxed-sk-line').first()
    await line.waitFor()
    assert.equal(await line.evaluate((element) => getComputedStyle(element).animationDuration), '0s')
    await page.waitForURL((url) => url.pathname === '/overlays')
  })
})

// 占位块带流动的高光，进度条在动画期内推进：两次采样之间宽度单调增加。
test('the skeleton blocks shimmer and the progress bar keeps advancing while the request is in flight', async () => {
  const slow = slowServer()
  await within(await open(browser, '/panel', LIGHT, slow.prepare), async (page) => {
    slow.delay = 1500
    await page.locator('.kxed-panel-sidebar a[href="/overlays"]').click()
    const line = page.locator('.kxed-route-skeleton .kxed-sk-line').first()
    await line.waitFor()
    assert.equal(await line.evaluate((element) => getComputedStyle(element).animationName), 'kxed-shimmer')
    const width = () => page.locator('.kxed-route-progress').evaluate((element) => element.getBoundingClientRect().width)
    const first = await width()
    await page.waitForTimeout(250)
    assert.ok((await width()) > first, 'the bar advances')
    await page.waitForURL((url) => url.pathname === '/overlays')
  })
})

// 只改查询串的链接是页内刷新：忙碌在链接上，整页不离开、不出占位。
test('a query-only link refreshes in place without leaving the page or showing a skeleton', async () => {
  const slow = slowServer()
  await within(await open(browser, '/users', LIGHT, slow.prepare), async (page) => {
    slow.delay = 1500
    const sort = page.locator('.kxed-table a[data-livecell-navigate][href*="sort"]').first()
    await sort.click()
    await page.waitForFunction(() => document.querySelector('.kxed-table a[data-kxed-busy="true"]'))
    await page.waitForTimeout(400)
    assert.equal(await sort.getAttribute('data-kxed-busy'), 'true')
    assert.equal(await page.locator('.kxed-route-skeleton').count(), 0)
    assert.equal(await page.locator('[data-livecell-page][data-kxed-leaving]').count(), 0)
    await page.waitForFunction(() => !document.querySelector('.kxed-table a[data-kxed-busy="true"]'))
  })
})
