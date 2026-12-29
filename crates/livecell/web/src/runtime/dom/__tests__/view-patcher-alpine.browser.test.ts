import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

// window.Kxed.viewPatcher 是公开接口，页面可以把返回值存进 Alpine 组件状态。
it('存进 Alpine 组件状态的 patcher 仍能应用补丁', async () => {
  const opened = await openPage(browser, '<div id="view-root"><p><!--kx:t-->0<!--/kx:t--></p></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const root = window.element('#view-root')
      const state = window.defined(window.Alpine.reactive?.bind(window.Alpine))({ patcher: window.defined(window.Kxed?.viewPatcher)(root) })
      const applied = state.patcher.applyBatch([{ op: 'SetText', id: 0, text: '7' }], 1)
      const text = root.textContent
      state.patcher.handleMessage({ type: 'full_sync', html: '<p>synced</p>', seq: 5 })
      return { applied, text, synced: root.textContent, seq: state.patcher.lastAppliedSeq }
    })
    expect(result).toStrictEqual({ applied: { ok: true, seq: 1 }, text: '7', synced: 'synced', seq: 5 })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
