import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { MODES, axe, horizontalOverflow, launch, open } from './support'

// livecell-foundation 注册的全部 Livecell 页面；/private 需要授权，单独在交互用例里断言 403。
const PAGES = ['/', '/a', '/b', '/users', '/detail', '/editors', '/events', '/panel', '/widgets', '/overlays', '/plan', '/sizes', '/notes', '/notes/create', '/notes/1', '/notes/1/edit']
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

for (const mode of MODES) {
  for (const path of PAGES) {
    it.concurrent(`${path} 在 ${mode.name} 模式下连接后没有报错、横向溢出与 axe 违规`, async () => {
      const opened = await open(browser, path, mode)
      try {
        expect(await opened.failures()).toStrictEqual([])
        expect((await horizontalOverflow(opened.page)) <= 0, `${path} 在 ${mode.viewport.width}px 宽下横向滚动`).toBeTruthy()
        expect(await axe(opened.page)).toStrictEqual([])
      } finally {
        await opened.close()
      }
    })
  }
}

const NARROW = { ...MODES[0], name: '320', viewport: { width: 320, height: 800 } }

for (const path of PAGES) {
  it.concurrent(`${path} 在 320px 宽下没有横向溢出`, async () => {
    const opened = await open(browser, path, NARROW)
    try {
      expect(await horizontalOverflow(opened.page), path).toBeLessThanOrEqual(0)
    } finally {
      await opened.close()
    }
  })
}
