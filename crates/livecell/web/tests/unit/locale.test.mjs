import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { switchLocale } from '../../src/client/locale.ts'

function boot(reply) {
  const requests = []
  const reloads = []
  const root = { attributes: new Map(), setAttribute: (name, value) => root.attributes.set(name, value) }
  globalThis.document = { documentElement: { lang: 'en', dir: 'ltr' }, querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null) }
  globalThis.window = { location: { reload: () => reloads.push(true) } }
  globalThis.fetch = async (url, init) => {
    requests.push({ url, init })
    return { ok: reply.status === 200, status: reply.status, json: async () => reply.body }
  }
  return { requests, reloads, root }
}

test('a switch posts the locale, updates <html lang> and <html dir>, and remounts in place', async () => {
  const notices = { 'expired-title': '页面已失效', 'leave-stay': '留在此页' }
  const { requests, reloads, root } = boot({ status: 200, body: { locale: 'ar', dir: 'rtl', remount: true, notices } })
  let remounts = 0
  const locale = await switchLocale('/_livecell/', 'ar', async () => {
    remounts += 1
    return true
  })
  assert.equal(locale, 'ar')
  assert.equal(requests[0].url, '/_livecell/locale')
  assert.equal(requests[0].init.method, 'POST')
  assert.deepEqual(JSON.parse(requests[0].init.body), { locale: 'ar' })
  assert.equal(document.documentElement.lang, 'ar')
  assert.equal(document.documentElement.dir, 'rtl')
  assert.equal(remounts, 1)
  assert.equal(reloads.length, 0)
  // 重挂不重画 page root：提示文案随响应换成新语言。
  assert.equal(root.attributes.get('data-livecell-expired-title'), '页面已失效')
  assert.equal(root.attributes.get('data-livecell-leave-stay'), '留在此页')
})

test('without recovery or after a failed remount the page reloads', async () => {
  const disabled = boot({ status: 200, body: { locale: 'fr', remount: false } })
  let remounts = 0
  await switchLocale('/_livecell', 'fr', async () => {
    remounts += 1
    return true
  })
  assert.equal(remounts, 0)
  assert.equal(disabled.reloads.length, 1)

  const failed = boot({ status: 200, body: { locale: 'fr', remount: true, notices: { 'expired-title': 'Page expirée' } } })
  await switchLocale('/_livecell', 'fr', async () => false)
  assert.equal(failed.reloads.length, 1)
  assert.equal(failed.root.attributes.size, 0, 'the reload renders the copy itself')
})

test('a rejected locale leaves the page untouched', async () => {
  const { reloads } = boot({ status: 422, body: null })
  await assert.rejects(
    switchLocale('/_livecell', 'xx', async () => true),
    /HTTP 422/,
  )
  assert.equal(document.documentElement.lang, 'en')
  assert.equal(reloads.length, 0)
})
