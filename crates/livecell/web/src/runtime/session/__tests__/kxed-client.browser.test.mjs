import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

for (const [when, body] of [
  ['assigned in x-init', `<div x-data="{ client: null }" x-init="client = $kxed"><div id="holder" x-data="{ request: null }" x-init="request = $kxed.request"></div></div>`],
  ['declared in x-data', `<div id="holder" x-data="{ client: $kxed, request: $kxed.request }"></div>`],
]) {
  test(`$kxed and $kxed.request keep working as Alpine state ${when}`, async () => {
    const opened = await openPage(browser, body)
    try {
      assert.deepEqual(await opened.failures(), [])
      const result = await opened.page.evaluate(async () => {
        const { client, request } = window.Alpine.$data(document.querySelector('#holder'))
        const enqueued = []
        const failure = (run) =>
          run().then(
            () => null,
            (error) => error.message,
          )
        client.hook('message.enqueued', (detail) => enqueued.push(detail.target))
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
      assert.deepEqual(result, {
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
