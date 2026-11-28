// `/live/ws` 上的在线人数：每条连接独立维护成员表、心跳与重连定时器。
// 服务端满额推送 {"rejected":"busy"} 后关闭或未收到成员表即断开均计为一次失败，按指数退避最多重试 5 次，待页面重新可见时恢复。
;(function (root) {
  var HEARTBEAT = 25000
  var HIDDEN_GRACE = 60000
  var MAX_FAILURES = 5
  var MAX_BACKOFF = 30000
  var TOPICS = { site: 'presence.site', page: 'presence.page.' }

  function kindOf(topic) {
    if (topic === TOPICS.site) return 'site'
    return typeof topic === 'string' && topic.indexOf(TOPICS.page) === 0 ? 'page' : null
  }

  function create(options) {
    var win = options.window || root
    var document = options.document || (win && win.document)
    var WebSocketCtor = win && win.WebSocket
    var hooks = options.hooks || {}
    var onReject = options.onReject || function () {}
    var mounted = false
    var session = null
    var retryTimer = 0
    var hideTimer = 0
    var failures = 0

    function visible() {
      return !document || document.visibilityState !== 'hidden'
    }

    function clearRetry() {
      win.clearTimeout(retryTimer)
      retryTimer = 0
    }

    function start() {
      mounted = true
      clearRetry()
      if (!visible() || typeof WebSocketCtor !== 'function') return
      open()
    }

    function stop() {
      mounted = false
      clearRetry()
      win.clearTimeout(hideTimer)
      hideTimer = 0
      drop()
    }

    // 主动断开前先清空 session 引用，避免前一条连接的 onclose 误清理或重连新连接。
    function drop() {
      var old = session
      session = null
      if (old) {
        win.clearInterval(old.beat)
        if (old.ws.readyState === WebSocketCtor.OPEN || old.ws.readyState === WebSocketCtor.CONNECTING) old.ws.close()
      }
    }

    function retry() {
      if (!mounted || !visible()) return
      retryTimer = win.setTimeout(function () {
        retryTimer = 0
        open()
      }, Math.min(MAX_BACKOFF, 1000 * Math.pow(2, failures)))
    }

    function open() {
      if (session || !visible() || typeof WebSocketCtor !== 'function') return
      var scheme = win.location.protocol === 'https:' ? 'wss:' : 'ws:'
      var socket = new WebSocketCtor(scheme + '//' + win.location.host + '/live/ws')
      var current = { ws: socket, beat: 0, started: false, rejected: false, members: { site: [], page: [] } }
      session = current
      socket.onopen = function () {
        socket.send(JSON.stringify({ page: win.location.pathname }))
        current.beat = win.setInterval(function () {
          if (socket.readyState === WebSocketCtor.OPEN) socket.send('{"ping":1}')
        }, HEARTBEAT)
      }
      socket.onmessage = function (event) {
        handle(current, event)
      }
      socket.onclose = function () {
        win.clearInterval(current.beat)
        if (session !== current) return
        session = null
        if (!current.started || current.rejected) failures += 1
        if (hooks.close) hooks.close(current)
        if (failures < MAX_FAILURES) retry()
      }
    }

    function handle(current, event) {
      var frame
      try {
        frame = JSON.parse(event.data)
      } catch (error) {
        return
      }
      if (frame && frame.rejected) {
        current.rejected = true
        onReject(frame.rejected)
        if (current.ws.readyState === WebSocketCtor.OPEN) current.ws.close()
        return
      }
      var kind = kindOf(frame && frame.topic)
      if (!kind) return
      if (frame.type === 'presence_state') {
        // 只有收到成员表才算连上：升级成功后马上被关的连接仍按失败退避。
        current.started = true
        failures = 0
        current.members[kind] = frame.members.map(function (member) {
          return String(member.id)
        })
      } else if (frame.type === 'presence_diff') {
        var set = new Set(current.members[kind])
        frame.leaves.forEach(function (member) {
          set.delete(String(member.id))
        })
        frame.joins.forEach(function (member) {
          set.add(String(member.id))
        })
        current.members[kind] = Array.from(set)
      } else {
        return
      }
      if (hooks.members) hooks.members(current.members)
    }

    if (document && document.addEventListener) {
      document.addEventListener('visibilitychange', function () {
        if (document.visibilityState === 'hidden') {
          // 后台先停重试；一分钟后仍不可见就关掉连接，不靠重连把容器一直叫醒。
          clearRetry()
          win.clearTimeout(hideTimer)
          hideTimer = win.setTimeout(drop, HIDDEN_GRACE)
          return
        }
        win.clearTimeout(hideTimer)
        hideTimer = 0
        failures = 0
        start()
      })
    }

    return {
      start: start,
      stop: stop,
      failures: function () {
        return failures
      },
    }
  }

  root.KxedPresence = { create: create }

  if (typeof module === 'object' && module && module.exports) module.exports = { create: create }
})(typeof window !== 'undefined' ? window : globalThis)
