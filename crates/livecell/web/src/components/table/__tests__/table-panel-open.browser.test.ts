import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

// 服务端不渲染 open，勾选列后的重绘不能把用户展开的面板收起。
it('列设置面板展开后，服务端重绘不收起它', async () => {
  const opened = await openPage(browser, '<div id="host"></div>')
  try {
    const open = await opened.page.evaluate(() => {
      const host = window.element('#host')
      const inner = '<details class="kxed-table-column-toggle"><summary>Columns</summary><div><input type="checkbox"></div></details>'
      host.innerHTML = inner
      const details = window.element<HTMLDetailsElement>('details', host)
      details.open = true
      window.defined(window.Kxed?.patchDomTree)(host, `<div id="host">${inner}</div>`)
      return { same: host.querySelector('details') === details, open: details.open }
    })
    expect(open).toStrictEqual({ same: true, open: true })
  } finally {
    await opened.close()
  }
})
