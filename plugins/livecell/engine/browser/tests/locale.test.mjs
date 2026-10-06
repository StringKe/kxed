import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { switchLocale } from '../client/locale.ts'

function boot(reply) {
  const requests = []
  const reloads = []
  globalThis.document = { documentElement: { lang: 'en' } }
  globalThis.window = { location: { reload: () => reloads.push(true) } }
  globalThis.fetch = async (url, init) => {
    requests.push({ url, init })
    return { ok: reply.status === 200, status: reply.status, json: async () => reply.body }
  }
  return { requests, reloads }
}

test('a switch posts the locale, updates <html lang> and remounts in place', async () => {
  const { requests, reloads } = boot({ status: 200, body: { locale: 'zh-CN', remount: true } })
  let remounts = 0
  const locale = await switchLocale('/_livecell/', 'zh-cn', async () => {
    remounts += 1
    return true
  })
  assert.equal(locale, 'zh-CN')
  assert.equal(requests[0].url, '/_livecell/locale')
  assert.equal(requests[0].init.method, 'POST')
  assert.deepEqual(JSON.parse(requests[0].init.body), { locale: 'zh-cn' })
  assert.equal(document.documentElement.lang, 'zh-CN')
  assert.equal(remounts, 1)
  assert.equal(reloads.length, 0)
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

  const failed = boot({ status: 200, body: { locale: 'fr', remount: true } })
  await switchLocale('/_livecell', 'fr', async () => false)
  assert.equal(failed.reloads.length, 1)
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
