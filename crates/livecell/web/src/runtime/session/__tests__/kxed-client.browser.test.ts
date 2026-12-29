import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { AlpineRuntime } from '#runtime/behavior/globals'
import { launchBrowser, openPage } from '#tests/real-browser'

interface ProbeAlpine extends AlpineRuntime {
  $data: (element: Element) => unknown
}

// runtime 在 $kxed.request 上另挂了内部用的 abortUploads，公开接口 KxedRequestBrowser 不含它。
type ProbeRequest = Window['$kxed']['request'] & { abortUploads: () => void }

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

for (const [when, body] of [
  ['在 x-init 里赋值', `<div x-data="{ client: null }" x-init="client = $kxed"><div id="holder" x-data="{ request: null }" x-init="request = $kxed.request"></div></div>`],
  ['在 x-data 里声明', `<div id="holder" x-data="{ client: $kxed, request: $kxed.request }"></div>`],
]) {
  it(`$kxed 与 $kxed.request ${when}、存为 Alpine 状态后照常可用`, async () => {
    const opened = await openPage(browser, body)
    try {
      expect(await opened.failures()).toStrictEqual([])
      const result = await opened.page.evaluate(async () => {
        const { client, request } = (window.Alpine as ProbeAlpine).$data(window.element('#holder')) as { client: Window['$kxed']; request: ProbeRequest }
        const enqueued: string[] = []
        const failure = (run: () => Promise<unknown>) =>
          run().then(
            () => null,
            (error: Error) => error.message,
          )
        client.hook('message.enqueued', (detail) => enqueued.push((detail as { target: string }).target))
        void client.send('save')
        void client.request.call('publish')
        void request.call('archive')
        request.abortUploads()
        return {
          enqueued,
          theme: client.theme.mode,
          empty: await failure(() => request.batch({})),
          upload: await failure(() => request.upload('', [])),
          uploadOnly: await failure(() => request.uploadOnly('photo', [])),
          importImage: await failure(() => request.importImage('', 'https://example.test/a.png')),
        }
      })
      expect(result).toStrictEqual({
        enqueued: ['save', 'publish', 'archive'],
        theme: 'system',
        empty: 'Livecell request must contain an update or call',
        upload: 'Livecell upload field is required',
        uploadOnly: 'Livecell upload requires at least one file',
        importImage: 'Livecell upload field is required',
      })
    } finally {
      await opened.close()
    }
  })
}
