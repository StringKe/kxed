import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

// window.Kxed.viewPatcher 是公开接口，页面可以把返回值存进 Alpine 组件状态。
test('a patcher kept in Alpine component state still applies patches', async () => {
  const opened = await openPage(browser, '<div id="view-root"><p><!--kx:t-->0<!--/kx:t--></p></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const root = document.getElementById('view-root')
      const state = window.Alpine.reactive({ patcher: window.Kxed.viewPatcher(root) })
      const applied = state.patcher.applyBatch([{ op: 'SetText', id: 0, text: '7' }], 1)
      const text = root.textContent
      state.patcher.handleMessage({ type: 'full_sync', html: '<p>synced</p>', seq: 5 })
      return { applied, text, synced: root.textContent, seq: state.patcher.lastAppliedSeq }
    })
    assert.deepEqual(result, { applied: { ok: true, seq: 1 }, text: '7', synced: 'synced', seq: 5 })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
