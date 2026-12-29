import type { Browser } from 'playwright-core'
import { readFileSync } from 'node:fs'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage, type OpenedPage } from '#tests/real-browser'

interface Frame {
  left: number
  top: number
  height: number
  width: number
  opacity: number
}

// open 里挂到页面 window 上的读数与定格函数。
declare function read(id: string): Frame
declare function seek(id: string, progress: number): void

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'notification', 'notification-theme']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const item = (key: string) => `<section id="${key}" class="kxed-notification" data-livecell-key="notification:${key}"><span>Saved ${key}</span></section>`
// 通知的两种容器：只有 runtime 样式时直接放在栈里，SDUI 渲染时外面多一层分区。
const LAYOUTS = {
  stack: (items: string) => `<section class="kxed-notifications">${items}</section>`,
  region: (items: string) => `<section class="kxed-notifications kxed-notification-stack"><div class="kxed-notification-region">${items}</div></section>`,
}
type Layout = keyof typeof LAYOUTS
const area = (layout: Layout, ...keys: string[]) => `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications">${LAYOUTS[layout](keys.map(item).join(''))}</div>`

async function open(layout: Layout, body = area(layout, 'a', 'b', 'c')) {
  const opened = await openPage(browser, body, {
    head: `<style>${sheets.map(css).join('\n')}</style>`,
    application: '<script defer src="/notifications.js"></script>',
    files: { '/notifications.js': { type: 'text/javascript', body: await bundle('src/runtime/ui/__tests__/notification-entry.ts') } },
    viewport: { width: 1000, height: 600 },
  })
  await opened.page.waitForFunction(() => typeof window.morphNotifications === 'function')
  await opened.page.evaluate(() => {
    for (const animation of document.getAnimations()) animation.finish()
    Object.assign(window, {
      read(id: string) {
        const node = window.element(`#${id}`)
        const box = node.getBoundingClientRect()
        return { left: box.left, top: box.top, height: box.height, width: box.width, opacity: Number(getComputedStyle(node).opacity) }
      },
      // 把离场停在给定进度（0 到 1）。
      seek(id: string, progress: number) {
        for (const animation of window.element(`#${id}`).getAnimations()) {
          animation.pause()
          animation.currentTime = progress * Number(window.defined(animation.effect).getComputedTiming().duration)
        }
      },
    })
  })
  return opened
}

for (const layout of Object.keys(LAYOUTS) as Layout[]) {
  it(`关掉的通知整块滑出，同时下一条上移补位（${layout}）`, async () => {
    const opened = await open(layout)
    const { page } = opened
    try {
      const { before, frames } = await page.evaluate(
        (html) => {
          const before = { a: read('a'), b: read('b') }
          window.morphNotifications(html)
          const frames = [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.999].map((progress) => {
            seek('a', progress)
            return { progress, a: read('a'), b: read('b') }
          })
          return { before, frames }
        },
        area(layout, 'b', 'c'),
      )

      // 起点高度取整数像素，允许不到 1px 的差。
      const start = defined(frames[0], '离场首帧')
      expect({ ...start.a, height: 0 }, '离场从通知原来的位置开始').toStrictEqual({ ...before.a, height: 0 })
      expect(Math.abs(start.b.top - before.b.top) < 1, '离场开始时下一条通知不跳动').toBeTruthy()
      for (const { progress, a } of frames) {
        const moved = (a.left - before.a.left) / before.a.width
        // 滑到只剩左侧色条露在视口边缘时，整条已经淡掉。
        if (moved > 0.9) expect(a.opacity < 0.15, `进度 ${progress} 时已移出 ${moved} 个宽度，opacity 为 ${a.opacity}`).toBeTruthy()
      }
      const tops = frames.map(({ b }) => b.top)
      expect(tops, '下一条通知只向上移').toStrictEqual(tops.toSorted((x, y) => y - x))

      await page.evaluate(() => {
        for (const animation of window.element('#a').getAnimations()) animation.finish()
      })
      await page.waitForFunction(() => !document.getElementById('a'))
      const settled = await page.evaluate(() => read('b').top)
      expect(settled).toBe(before.a.top)
      const last = defined(tops.at(-1), '末帧位置')
      expect(last - settled < 1, `移除节点时下一条通知移动了 ${last - settled}px`).toBeTruthy()
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  })
}

it('关掉第二条通知时，不打扰已经在离场的那一条', async () => {
  const opened = await open('region')
  try {
    const [first, second] = await opened.page.evaluate(
      ([one, two]) => {
        window.morphNotifications(one)
        seek('a', 0.3)
        const first = read('a')
        window.morphNotifications(two)
        for (const id of ['a', 'b']) for (const animation of window.element(`#${id}`).getAnimations()) animation.pause()
        return [first, read('a')]
      },
      [area('region', 'b', 'c'), area('region', 'c')] as const,
    )
    expect(second).toStrictEqual(first)
  } finally {
    await opened.close()
  }
})

// 下面几条走真实的关闭路径：点关闭键或计时到点，经 runtime 的点击委托，再由服务端 morph 删掉通知。
// 标记照 src/sdui/notification/render.rs 的输出。
const note = (id: string, text = `Saved ${id}`, ms?: number) =>
  `<div class="kxed-notification kxed-notification-themed" data-livecell-key="notification:${id}" data-notification-id="${id}" data-level="info" data-read="false"${ms === undefined ? '' : ` x-data="kxedNotification({ms: ${ms}})"`}>` +
  `<div class="kxed-notification-main"><div class="kxed-notification-content"><p class="kxed-notification-body">${text}</p></div></div>` +
  `<button type="button" class="kxed-close-button kxed-notification-close" data-kxed-size="md" aria-label="Close" data-kxed-notification-dismiss="" data-livecell-click="$notifications.close" data-livecell-params="[{&quot;id&quot;:&quot;${id}&quot;}]"><span class="kxed-close-icon" aria-hidden="true"></span></button></div>`
const served = (...items: string[]) =>
  `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications"><div class="kxed-notifications kxed-notification-stack" data-position="top-end" data-livecell-key="notifications">` +
  `<section class="kxed-notification-region" role="alert" aria-live="assertive" data-livecell-key="notifications:alert"></section>` +
  `<section class="kxed-notification-region" role="status" aria-live="polite" data-livecell-key="notifications:status">${items.join('')}</section></div></div>`
const closed = '[data-notification-id="a"]'

// morph 掉通知 a，读它紧接着的状态与正在播的动画。
const removeFirst = (page: OpenedPage['page']) =>
  page.evaluate(
    ([html, selector]) => {
      window.morphNotifications(html)
      const node = document.querySelector<HTMLElement>(selector)
      return { state: node?.dataset.state, animations: (node?.getAnimations() ?? []).map((animation) => (animation instanceof CSSAnimation ? animation.animationName : '')) }
    },
    [served(note('b')), closed] as const,
  )

async function expectLeaves(page: OpenedPage['page']) {
  const leaving = await removeFirst(page)
  expect(leaving.state).toBe('leaving')
  expect(leaving.animations).toContain('kxed-notification-out')
  await page.locator(closed).waitFor({ state: 'detached', timeout: 4_000 })
}

it('点关闭键后通知播放离场动画，结束后移出 DOM', async () => {
  const opened = await open('region', served(note('a'), note('b')))
  try {
    await opened.page.click(`${closed} button`)
    await expectLeaves(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('计时到点自动消失的通知同样移出 DOM', async () => {
  const opened = await open('region', served(note('b')))
  try {
    await opened.page.evaluate(
      async (html) => {
        // 注册在 runtime 的点击委托之后：收到时关闭键的点击已经处理完。
        const clicked = new Promise((resolve) => document.addEventListener('click', resolve, { once: true }))
        window.morphNotifications(html)
        await clicked
      },
      served(note('a', 'Saved a', 300), note('b')),
    )
    await expectLeaves(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('关闭之后服务端再给出同样文字的通知，页面上只有一条', async () => {
  const opened = await open('region', served(note('a')))
  const { page } = opened
  try {
    await page.click(`${closed} button`)
    await removeFirst(page)
    await page.locator(closed).waitFor({ state: 'hidden', timeout: 4_000 })
    await page.evaluate((html) => window.morphNotifications(html), served(note('b'), note('d', 'Saved a')))
    await expect.poll(() => page.getByText('Saved a', { exact: true }).count(), { timeout: 4_000 }).toBe(1)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('减少动态效果时关掉的通知直接移出 DOM', async () => {
  const opened = await open('region', served(note('a'), note('b')))
  const { page } = opened
  try {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.click(`${closed} button`)
    await removeFirst(page)
    await page.locator(closed).waitFor({ state: 'detached', timeout: 4_000 })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
