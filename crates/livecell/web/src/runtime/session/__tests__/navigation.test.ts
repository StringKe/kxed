import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { fakeBrowser } from './navigation-browser'
import { defined } from '#tests/defined'
import type { WireMessage } from '#runtime/protocol/index'

it('切页时替换内层页面与通知区，不重放过期的操作', async () => {
  const browser = fakeBrowser()
  new PageSession(new KxedHooks()).start()

  const socket = browser.socket()
  socket.emit('open')
  const connect = defined(socket.sent[0], 'connect 帧')
  socket.respond(reply(connect, 'page-a-1', []))
  await browser.until(() => browser.connected === 1)
  expect(Object.hasOwn(browser.outer.dataset, 'kxedEntering')).toBe(false)

  browser.input.value = 'stale'
  browser.documentEvent('input', browser.input)
  const firstLink = browser.link
  browser.click(firstLink)
  browser.click(firstLink)
  expect(socket.sent.map((message) => message.kind)).toStrictEqual(['connect', 'navigate'])
  expect(browser.outer.dataset.kxedBusy).toBe('true')
  expect(browser.outer.dataset.kxedLeaving).toBe('')

  await new Promise((resolve) => setTimeout(resolve, 8))
  const toB = defined(socket.sent[1], '到 b 的导航帧')
  socket.respond(reply(toB, 'page-b-1', [pageMorph(toB.page, 'page-b-1', 'b'), notificationMorph(''), { kind: 'navigate', url: '/b' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-b-1')

  browser.click(firstLink)
  expect(socket.sent.length).toBe(2)
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 1)
  expect(browser.outer.dataset.kxedEntering).toBe('')
  await browser.until(() => !Object.hasOwn(browser.outer.dataset, 'kxedLeaving'))
  browser.expectSinglePage('page-b-1')
  expect(browser.notifications.html).toBe('<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications"></div>')
  expect(socket.sent.length).toBe(2)

  browser.click(browser.link)
  const toA = defined(socket.sent[2], '回 a 的导航帧')
  socket.respond(reply(toA, 'page-a-2', [pageMorph(toA.page, 'page-a-2', 'a'), notificationMorph('<span data-notification-id="fresh">fresh</span>'), { kind: 'navigate', url: '/a' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-a-2')
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 2)
  browser.expectSinglePage('page-a-2')
  expect(browser.notifications.html.match(/data-notification-id/g)?.length).toBe(1)

  const pushesBeforePopstate = browser.historyUrls.length
  browser.setLocation('/b')
  browser.windowEvent('popstate')
  const popToB = defined(socket.sent[3], 'popstate 的导航帧')
  socket.respond(reply(popToB, 'page-b-2', [pageMorph(popToB.page, 'page-b-2', 'b'), notificationMorph(''), { kind: 'navigate', url: '/b' }]))
  await browser.until(() => browser.outer.dataset.livecellPage === 'page-b-2')
  await browser.flushFrames()
  await browser.until(() => browser.notifications.morphCount === 3)

  browser.expectSinglePage('page-b-2')
  expect(browser.historyUrls.length).toBe(pushesBeforePopstate)
  expect(browser.notifications.html.includes('data-notification-id')).toBe(false)
  expect(browser.notifications.morphCount).toBe(3)
  expect(socket.sent.map((message) => message.kind)).toStrictEqual(['connect', 'navigate', 'navigate', 'navigate'])
  expect(socket.sent.some((message) => message.updates.length > 0)).toBe(false)
  expect(browser.errors.length).toBe(0)
})

it('只改查询参数的链接原地刷新：链接标记忙碌，页面不离场也不重放入场动画', async () => {
  const browser = fakeBrowser()
  new PageSession(new KxedHooks()).start()
  const socket = browser.socket()
  socket.emit('open')
  socket.respond(reply(defined(socket.sent[0], 'connect 帧'), 'page-a-1', []))
  await browser.until(() => browser.connected === 1)

  const sort = browser.link
  sort.href = 'http://example.test/a?sort=name'
  browser.click(sort)
  browser.click(sort)
  expect(socket.sent.map((message) => [message.kind, message.target])).toStrictEqual([
    ['connect', 'connect'],
    ['navigate', '/a?sort=name'],
  ])
  expect(sort.dataset.kxedBusy).toBe('true')
  expect(browser.outer.dataset.kxedBusy).not.toBe('true')
  expect(Object.hasOwn(browser.outer.dataset, 'kxedLeaving')).toBe(false)

  const request = defined(socket.sent[1], '导航帧')
  socket.respond({ ...reply(request, 'page-a-1', [pageMorph(request.page, 'page-a-1', 'a'), { kind: 'navigate', url: '/a?sort=name' }]), revision: 1 })
  await browser.until(() => browser.outer.dataset.livecellRevision === '1')
  await browser.flushFrames()
  await browser.until(() => browser.historyUrls.length === 1)
  expect(Object.hasOwn(browser.outer.dataset, 'kxedEntering')).toBe(false)
  expect(browser.errors.length).toBe(0)
})

function pageMorph(target: string, page: string, route: string) {
  return { kind: 'morph', target, html: `<div id="lc-${page}" data-livecell-id="${page}" data-route="${route}">${route}</div>` }
}

function notificationMorph(body: string) {
  return { kind: 'morph', target: 'livecell-notifications', html: `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications">${body}</div>` }
}

function reply(request: WireMessage, page: string, effects: object[]) {
  return { version: 1, page, connection: `connection-${page}`, csrf: `csrf-${page}`, event_id: request.event_id, revision: 0, returns: [], dispatches: [], assets: [], effects }
}
