import { expect, it, vi } from 'vite-plus/test'
import { switchLocale } from '../locale'
import { defined } from '#tests/defined'

interface SentInit {
  method: string
  body: string
}

function boot(reply: { status: number; body: unknown }) {
  const requests: { url: string; init: SentInit }[] = []
  const reloads: boolean[] = []
  const attributes = new Map<string, string>()
  const root = { attributes, setAttribute: (name: string, value: string) => attributes.set(name, value) }
  vi.stubGlobal('document', { documentElement: { lang: 'en', dir: 'ltr' }, querySelector: (selector: string) => (selector === '[data-livecell-page]' ? root : null) })
  vi.stubGlobal('window', { location: { reload: () => reloads.push(true) } })
  vi.stubGlobal('fetch', async (url: string, init: SentInit) => {
    requests.push({ url, init })
    return { ok: reply.status === 200, status: reply.status, json: async () => reply.body }
  })
  return { requests, reloads, root }
}

it('切换语言时提交 locale、更新 <html lang> 与 <html dir>，并原地重挂载', async () => {
  const notices = { 'expired-title': '页面已失效', 'leave-stay': '留在此页' }
  const { requests, reloads, root } = boot({ status: 200, body: { locale: 'ar', dir: 'rtl', remount: true, notices } })
  let remounts = 0
  const locale = await switchLocale('/_livecell/', 'ar', async () => {
    remounts += 1
    return true
  })
  expect(locale).toBe('ar')
  const sent = defined(requests[0], '切换请求')
  expect(sent.url).toBe('/_livecell/locale')
  expect(sent.init.method).toBe('POST')
  expect(JSON.parse(sent.init.body)).toStrictEqual({ locale: 'ar' })
  expect(document.documentElement.lang).toBe('ar')
  expect(document.documentElement.dir).toBe('rtl')
  expect(remounts).toBe(1)
  expect(reloads.length).toBe(0)
  // 重挂不重画 page root：提示文案随响应换成新语言。
  expect(root.attributes.get('data-livecell-expired-title')).toBe('页面已失效')
  expect(root.attributes.get('data-livecell-leave-stay')).toBe('留在此页')
})

it('没有启用 recovery 或重挂载失败时整页重载', async () => {
  const disabled = boot({ status: 200, body: { locale: 'fr', remount: false } })
  let remounts = 0
  await switchLocale('/_livecell', 'fr', async () => {
    remounts += 1
    return true
  })
  expect(remounts).toBe(0)
  expect(disabled.reloads.length).toBe(1)

  const failed = boot({ status: 200, body: { locale: 'fr', remount: true, notices: { 'expired-title': 'Page expirée' } } })
  await switchLocale('/_livecell', 'fr', async () => false)
  expect(failed.reloads.length).toBe(1)
  expect(failed.root.attributes.size, '重载后页面自己渲染文案').toBe(0)
})

it('locale 被拒绝时页面保持原样', async () => {
  const { reloads } = boot({ status: 422, body: null })
  await expect(switchLocale('/_livecell', 'xx', async () => true)).rejects.toThrow(/HTTP 422/)
  expect(document.documentElement.lang).toBe('en')
  expect(reloads.length).toBe(0)
})
