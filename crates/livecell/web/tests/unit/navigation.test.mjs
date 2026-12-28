import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { fakeBrowser } from './support/navigation-browser.mjs'

test('navigation replaces the inner page and notifications without replaying stale work', async () => {
  const browser = fakeBrowser()
  new PageSession(new KxedHooks()).start()

  const socket = browser.socket()
  socket.emit('open')
  const connect = socket.sent[0]
  socket.respond(reply(connect, 'page-a-1', []))
  await browser.until(() => browser.connected === 1)
  assert.equal(Object.hasOwn(browser.outer.dataset, 'kxedEntering'), false)

  browser.input.value = 'stale'
  browser.documentEvent('input', browser.input)
  const firstLink = browser.link
  browser.click(firstLink)
  browser.click(firstLink)
  assert.deepEqual(
    socket.sent.map((message) => message.kind),
    ['connect', 'navigate'],
  )
  assert.equal(browser.outer.dataset.kxedBusy, 'true')
  assert.equal(browser.outer.dataset.kxedLeaving, '')

  await new Promise((resolve) => setTimeout(resolve, 8))
  const toB = socket.sent[1]
  socket.respond(reply(toB, 'page-b-1', [pageMorph(toB.page, 'page-b-1', 'b'), notificationMorph(''), { kind: 'navigate', url: '/b' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-b-1')

  browser.click(firstLink)
  assert.equal(socket.sent.length, 2)
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 1)
  assert.equal(browser.outer.dataset.kxedEntering, '')
  await browser.until(() => !Object.hasOwn(browser.outer.dataset, 'kxedLeaving'))
  browser.assertSinglePage('page-b-1')
  assert.equal(browser.notifications.html, '<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications"></div>')
  assert.equal(socket.sent.length, 2)

  browser.click(browser.link)
  const toA = socket.sent[2]
  socket.respond(reply(toA, 'page-a-2', [pageMorph(toA.page, 'page-a-2', 'a'), notificationMorph('<span data-notification-id="fresh">fresh</span>'), { kind: 'navigate', url: '/a' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-a-2')
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 2)
  browser.assertSinglePage('page-a-2')
  assert.equal(browser.notifications.html.match(/data-notification-id/g)?.length, 1)

  const pushesBeforePopstate = browser.historyUrls.length
  browser.setLocation('/b')
  browser.windowEvent('popstate')
  const popToB = socket.sent[3]
  socket.respond(reply(popToB, 'page-b-2', [pageMorph(popToB.page, 'page-b-2', 'b'), notificationMorph(''), { kind: 'navigate', url: '/b' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-b-2')
  await browser.flushFrames()
  await browser.until(() => browser.notifications.morphCount === 3)

  browser.assertSinglePage('page-b-2')
  assert.equal(browser.historyUrls.length, pushesBeforePopstate)
  assert.equal(browser.notifications.html.includes('data-notification-id'), false)
  assert.equal(browser.notifications.morphCount, 3)
  assert.deepEqual(
    socket.sent.map((message) => message.kind),
    ['connect', 'navigate', 'navigate', 'navigate'],
  )
  assert.equal(
    socket.sent.some((message) => message.updates.length > 0),
    false,
  )
  assert.equal(browser.errors.length, 0)
})

test('a query-only link refreshes in place: the link is busy, the page does not leave or replay its entrance', async () => {
  const browser = fakeBrowser()
  new PageSession(new KxedHooks()).start()
  const socket = browser.socket()
  socket.emit('open')
  socket.respond(reply(socket.sent[0], 'page-a-1', []))
  await browser.until(() => browser.connected === 1)

  const sort = browser.link
  sort.href = 'http://example.test/a?sort=name'
  browser.click(sort)
  browser.click(sort)
  assert.deepEqual(
    socket.sent.map((message) => [message.kind, message.target]),
    [
      ['connect', 'connect'],
      ['navigate', '/a?sort=name'],
    ],
  )
  assert.equal(sort.dataset.kxedBusy, 'true')
  assert.notEqual(browser.outer.dataset.kxedBusy, 'true')
  assert.equal(Object.hasOwn(browser.outer.dataset, 'kxedLeaving'), false)

  const request = socket.sent[1]
  socket.respond({ ...reply(request, 'page-a-1', [pageMorph(request.page, 'page-a-1', 'a'), { kind: 'navigate', url: '/a?sort=name' }]), revision: 1 })
  await browser.until(() => browser.outer.dataset.livecellRevision === '1')
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 1)
  assert.equal(Object.hasOwn(browser.outer.dataset, 'kxedEntering'), false)
  assert.equal(browser.errors.length, 0)
})

function pageMorph(target, page, route) {
  return { kind: 'morph', target, html: `<div id="lc-${page}" data-livecell-id="${page}" data-route="${route}">${route}</div>` }
}

function notificationMorph(body) {
  return { kind: 'morph', target: 'livecell-notifications', html: `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications">${body}</div>` }
}

function reply(request, page, effects) {
  return { version: 1, page, connection: `connection-${page}`, csrf: `csrf-${page}`, event_id: request.event_id, revision: 0, returns: [], dispatches: [], assets: [], effects }
}
