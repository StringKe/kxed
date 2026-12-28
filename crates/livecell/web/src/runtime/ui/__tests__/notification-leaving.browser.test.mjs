import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

const css = (name) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'notification', 'notification-theme']
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const item = (key) => `<section id="${key}" class="kxed-notification" data-livecell-key="notification:${key}"><span>Saved ${key}</span></section>`
// 通知的两种容器：只有 runtime 样式时直接放在栈里，SDUI 渲染时外面多一层分区。
const LAYOUTS = {
  stack: (items) => `<section class="kxed-notifications">${items}</section>`,
  region: (items) => `<section class="kxed-notifications kxed-notification-stack"><div class="kxed-notification-region">${items}</div></section>`,
}
const area = (layout, ...keys) => `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications">${LAYOUTS[layout](keys.map(item).join(''))}</div>`

async function open(layout) {
  const opened = await openPage(browser, area(layout, 'a', 'b', 'c'), {
    head: `<style>${sheets.map(css).join('\n')}</style>`,
    application: '<script defer src="/notifications.js"></script>',
    files: { '/notifications.js': { type: 'text/javascript', body: await bundle('src/runtime/ui/__tests__/notification-entry.mjs') } },
    viewport: { width: 1000, height: 600 },
  })
  await opened.page.waitForFunction(() => typeof window.morphNotifications === 'function')
  await opened.page.evaluate(() => {
    for (const animation of document.getAnimations()) animation.finish()
    window.read = (id) => {
      const node = document.getElementById(id)
      const box = node.getBoundingClientRect()
      return { left: box.left, top: box.top, height: box.height, width: box.width, opacity: Number(getComputedStyle(node).opacity) }
    }
    // 把离场停在给定进度（0 到 1）。
    window.seek = (id, progress) => {
      for (const animation of document.getElementById(id).getAnimations()) {
        animation.pause()
        animation.currentTime = progress * animation.effect.getComputedTiming().duration
      }
    }
  })
  return opened
}

for (const layout of Object.keys(LAYOUTS)) {
  test(`a dismissed notification slides out as one piece while the next one closes the gap (${layout})`, async () => {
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
      assert.deepEqual({ ...frames[0].a, height: 0 }, { ...before.a, height: 0 }, 'leaving starts where the notification was')
      assert.ok(Math.abs(frames[0].b.top - before.b.top) < 1, 'the next notification does not jump when leaving starts')
      for (const { progress, a } of frames) {
        const moved = (a.left - before.a.left) / before.a.width
        // 滑到只剩左侧色条露在视口边缘时，整条已经淡掉。
        if (moved > 0.9) assert.ok(a.opacity < 0.15, `opacity ${a.opacity} with ${moved} of the width gone at ${progress}`)
      }
      const tops = frames.map(({ b }) => b.top)
      assert.deepEqual(
        tops,
        tops.toSorted((x, y) => y - x),
        'the next notification only moves up',
      )

      await page.evaluate(() => {
        for (const animation of document.getElementById('a').getAnimations()) animation.finish()
      })
      await page.waitForFunction(() => !document.getElementById('a'))
      const settled = await page.evaluate(() => read('b').top)
      assert.equal(settled, before.a.top)
      assert.ok(tops.at(-1) - settled < 1, `removal moves the next notification by ${tops.at(-1) - settled}px`)
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  })
}

test('dismissing a second notification does not disturb the one already leaving', async () => {
  const opened = await open('region')
  try {
    const [first, second] = await opened.page.evaluate(
      ([one, two]) => {
        window.morphNotifications(one)
        seek('a', 0.3)
        const first = read('a')
        window.morphNotifications(two)
        for (const id of ['a', 'b']) for (const animation of document.getElementById(id).getAnimations()) animation.pause()
        return [first, read('a')]
      },
      [area('region', 'b', 'c'), area('region', 'c')],
    )
    assert.deepEqual(second, first)
  } finally {
    await opened.close()
  }
})
