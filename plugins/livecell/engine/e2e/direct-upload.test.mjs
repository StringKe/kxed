import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// Page A 的 Attachment 是 `FileUpload::direct()`：字节直接 PUT 到签名 URL（示例的同源演示存储），
// 不经过 /_livecell/upload；进度事件随 PUT 推进，回报换来的 token 写进字段后文件出现在列表里。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

test('a direct upload puts the bytes to storage, reports progress and lists the file', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const requests = []
    page.on('request', (request) => requests.push(`${request.method()} ${new URL(request.url()).pathname}`))
    await page.evaluate(() => {
      window.__directProgress = []
      window.addEventListener('kxed:upload.progress', (event) => window.__directProgress.push(event.detail.percent))
    })
    const field = page.locator('[data-livecell-field="attachment"]')
    const input = field.locator('input[type="file"][data-livecell-upload-direct]')
    assert.equal(await input.count(), 1, 'the attachment picker is marked for direct upload')
    await input.setInputFiles({ name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.alloc(256 * 1024, 'k') })
    // 被拒的描述符同样画成带文件名的条目，排除 kxed-file-rejected 才说明回报的 token 通过了 verify_token。
    await field.locator('.kxed-file-item:not(.kxed-file-rejected)', { hasText: 'notes.txt' }).waitFor({ timeout: 10_000 })

    const progress = await page.evaluate(() => window.__directProgress)
    assert.ok(progress.length > 0, 'progress events fire while the PUT is sent')
    assert.equal(progress.at(-1), 100)
    assert.ok(
      progress.every((percent, index) => index === 0 || percent >= progress[index - 1]),
      `progress only grows: ${progress}`,
    )
    assert.ok(requests.includes('POST /_livecell/upload/direct'), requests.join('\n'))
    assert.ok(
      requests.some((request) => request.startsWith('PUT /demo-storage/uploads/')),
      requests.join('\n'),
    )
    assert.ok(requests.includes('POST /_livecell/upload/direct/complete'), requests.join('\n'))
    assert.ok(!requests.includes('POST /_livecell/upload'), 'the bytes never go through the relay endpoint')
  })
})
