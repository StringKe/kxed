;(function () {
  var root = document.documentElement
  var dark = window.matchMedia('(prefers-color-scheme: dark)')
  var host = null
  try {
    if (window.parent !== window) host = window.parent.document.documentElement
  } catch {}

  function preferred() {
    try {
      var stored = window.localStorage.getItem('kxed-theme')
      if (stored === 'light' || stored === 'dark') return stored
    } catch {}
    return dark.matches ? 'dark' : 'light'
  }

  // 嵌在后台里时以外层页面为准，后台的默认配色与手动切换都已落在那个属性上；单独打开时才自己判断。
  function apply() {
    var mode = host && host.getAttribute('data-kxed-theme')
    root.setAttribute('data-kxed-theme', mode === 'light' || mode === 'dark' ? mode : preferred())
  }

  apply()
  dark.addEventListener('change', apply)
  window.addEventListener('storage', function (event) {
    if (event.key === 'kxed-theme' || event.key === null) apply()
  })
  if (host) new MutationObserver(apply).observe(host, { attributes: true, attributeFilter: ['data-kxed-theme'] })
})()
