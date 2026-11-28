// kxed.dev 的实时示例：页面里有后端示例时让 Livecell 挂载页面，推送从打开页面起生效；
// 标签页转到后台时通知服务端停掉本页的流，回到前台再订阅并立刻取一份快照。
;(function () {
  var ATTACH = 'site_attach'
  var PAUSE = 'site_pause'
  var RESUME = 'site_resume'
  var attached = false
  var paused = false
  var held = { raw: null, at: 0 }
  var latest = null

  // 没连上或还没收到成员表时显示「--」，不显示 0：0 会被读成真的没人。
  function unknown() {
    latest = null
    show('site-viewers-site', '--')
    show('site-viewers-page', '--')
    setPresenceState('connecting')
  }

  function viewers(members) {
    latest = members
    show('site-viewers-site', String(members.site.length))
    show('site-viewers-page', String(members.page.length))
    setPresenceState('online')
  }

  function setPresenceState(state) {
    document.querySelectorAll('.site-viewers').forEach(function (node) {
      node.setAttribute('data-state', state)
    })
  }

  var presence = window.KxedPresence.create({
    onReject: unknown,
    hooks: {
      close: unknown,
      members: viewers,
    },
  })

  function show(name, value) {
    document.querySelectorAll('[data-' + name + ']').forEach(function (node) {
      if (node.textContent !== value) node.textContent = value
    })
  }

  function send(target, failed) {
    if (!window.$kxed || typeof window.$kxed.send !== 'function') return false
    Promise.resolve(window.$kxed.send(target)).catch(failed || function () {})
    return true
  }

  function attach() {
    if (attached || document.visibilityState === 'hidden' || !document.querySelector('[data-site-attach]')) return
    attached = send(ATTACH, function () { attached = false })
  }

  function tick() {
    document.querySelectorAll('[data-site-clock]').forEach(function (node) {
      var info = clock(node.dataset.siteClock)
      if (!info) return
      if (node.textContent !== info.text) node.textContent = info.text
      var box = node.closest('.site-cron-box')
      if (box) box.style.setProperty('--cron-scale', String(Math.round(((60 - info.next) / 60) * 1000) / 1000))
    })
  }

  function clock(raw) {
    var snapshot
    try {
      snapshot = JSON.parse(raw)
    } catch (error) {
      return null
    }
    if (held.raw !== raw) held = { raw: raw, at: Date.now() }
    var passed = Math.floor((Date.now() - held.at) / 1000)
    var next = (((snapshot.next - passed) % 60) + 60) % 60 || 60
    var last = snapshot.fired === null ? '进程启动后还没触发过' : '上次触发在 ' + (snapshot.fired + passed) + ' 秒前'
    return {
      next: next,
      text: last + '，累计触发 ' + snapshot.count + ' 次，' + next + ' 秒后再次触发。',
    }
  }

  var resumeTimer = 0
  document.addEventListener('visibilitychange', function () {
    var hidden = document.visibilityState === 'hidden'
    window.clearTimeout(resumeTimer)
    if (!attached) return attach()
    if (hidden === paused) return
    paused = hidden
    if (hidden) {
      send(PAUSE)
    } else {
      tick()
      resumeTimer = window.setTimeout(function () {
        if (!paused) send(RESUME)
      }, 0)
    }
  })

  window.addEventListener('kxed:page.changed', function () {
    presence.stop()
    presence.start()
    attach()
  })
  window.addEventListener('kxed:morph.updated', function () {
    if (latest) viewers(latest)
    tick()
  })
  window.addEventListener('load', function () {
    presence.start()
    attach()
    tick()
  })
  window.addEventListener('pagehide', presence.stop)
  window.setInterval(tick, 1000)
})()
