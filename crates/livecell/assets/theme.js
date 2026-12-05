;(function () {
  var root = document.documentElement
  var mode = 'light'
  try {
    if (window.matchMedia('(prefers-color-scheme: dark)').matches) mode = 'dark'
  } catch (error) {}
  try {
    var stored = window.localStorage.getItem('kxed-theme')
    if (stored === 'light' || stored === 'dark') mode = stored
  } catch (error) {}
  root.setAttribute('data-kxed-theme', mode)
  document.addEventListener('click', function (event) {
    var target = event.target
    if (!target || typeof target.closest !== 'function') return
    var btn = target.closest('[data-kxed-password-toggle]')
    if (!btn) return
    var id = btn.getAttribute('data-kxed-password-toggle')
    var input = id ? document.getElementById(id) : null
    if (!input) return
    var showing = input.type === 'password'
    input.type = showing ? 'text' : 'password'
    var label = btn.getAttribute(showing ? 'data-kxed-hide-label' : 'data-kxed-show-label') || (showing ? 'Hide' : 'Show')
    btn.setAttribute('aria-pressed', showing ? 'true' : 'false')
    btn.setAttribute('aria-label', label)
    btn.setAttribute('title', label)
  })
})()
