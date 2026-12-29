import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { MODES, launch, open, within } from './support'

type ProbeWindow = typeof window & { __directProgress: number[] }

// Page A 的 Attachment 是 `FileUpload::direct()`：字节直接 PUT 到签名 URL（示例的同源演示存储），不经过 /_livecell/upload；进度事件随 PUT 推进，回报换来的 token 写进字段后文件出现在列表里。
const [LIGHT] = MODES
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

it('直传把字节 PUT 到存储、上报进度并把文件列出来', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const requests: string[] = []
    page.on('request', (request) => requests.push(`${request.method()} ${new URL(request.url()).pathname}`))
    await page.evaluate(() => {
      ;(window as ProbeWindow).__directProgress = []
      window.addEventListener('kxed:upload.progress', (event) => (window as ProbeWindow).__directProgress.push((event as CustomEvent<{ percent: number }>).detail.percent))
    })
    const field = page.locator('[data-livecell-field="attachment"]')
    const input = field.locator('input[type="file"][data-livecell-upload-direct]')
    expect(await input.count(), '附件选择框标记为直传').toBe(1)
    await input.setInputFiles({ name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.alloc(256 * 1024, 'k') })
    // 选中即出现的占位行也带 kxed-file-item，要排除它才是等到传完；被拒的描述符同样画成带文件名的条目，排除 kxed-file-rejected 才说明回报的 token 通过了 verify_token。
    await field.locator('.kxed-file-item:not(.kxed-file-rejected, .kxed-upload-pending-item)', { hasText: 'notes.txt' }).waitFor({ timeout: 10_000 })

    const progress = await page.evaluate(() => (window as ProbeWindow).__directProgress)
    expect(progress.length > 0, 'PUT 发送期间触发进度事件').toBeTruthy()
    expect(progress.at(-1)).toBe(100)
    expect(
      progress.every((percent, index) => index === 0 || percent >= progress[index - 1]),
      `进度只增不减: ${progress.join()}`,
    ).toBeTruthy()
    expect(requests.includes('POST /_livecell/upload/direct'), requests.join('\n')).toBeTruthy()
    expect(
      requests.some((request) => request.startsWith('PUT /demo-storage/uploads/')),
      requests.join('\n'),
    ).toBeTruthy()
    expect(requests.includes('POST /_livecell/upload/direct/complete'), requests.join('\n')).toBeTruthy()
    expect(!requests.includes('POST /_livecell/upload'), '字节不经过中转端点').toBeTruthy()
  })
})
