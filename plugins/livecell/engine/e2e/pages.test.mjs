import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, horizontalOverflow, launch, open } from './support.mjs'

// livecell-foundation 注册的全部 Livecell 页面；/private 需要授权，单独在交互用例里断言 403。
const PAGES = ['/', '/a', '/b', '/users', '/detail', '/editors', '/events', '/panel', '/widgets', '/overlays', '/plan', '/sizes', '/notes', '/notes/create', '/notes/1', '/notes/1/edit']
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

for (const mode of MODES) {
  for (const path of PAGES) {
    test.concurrent(`${path} in ${mode.name} connects without errors, overflow or axe violations`, async () => {
      const opened = await open(browser, path, mode)
      try {
        assert.deepEqual(await opened.failures(), [])
        assert.ok((await horizontalOverflow(opened.page)) <= 0, `${path} scrolls horizontally at ${mode.viewport.width}px`)
        assert.deepEqual(await axe(opened.page), [])
      } finally {
        await opened.close()
      }
    })
  }
}
