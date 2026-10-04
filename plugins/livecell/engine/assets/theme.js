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
})()
