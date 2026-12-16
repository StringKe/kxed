/// 默认暗色模式的首屏阻塞主题脚本（本地无偏好时生效 `dark`，用户显式选择 `light`/`dark`/`system` 后跟随偏好）。
pub(crate) const THEME_SCRIPT_DARK: &str = r#";(function () {
  var root = document.documentElement
  var mode = 'dark'
  try {
    var stored = window.localStorage.getItem('kxed-theme')
    if (stored === 'light' || stored === 'dark') {
      mode = stored
    } else if (stored === 'system') {
      mode = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
    }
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
  // 鼠标点显示键时焦点留在输入框，键盘 Tab 仍能聚焦到它。
  document.addEventListener('mousedown', function (event) {
    var target = event.target
    if (target && typeof target.closest === 'function' && target.closest('[data-kxed-password-toggle]')) event.preventDefault()
  })
})()
"#;

/// 默认浅色模式的首屏阻塞主题脚本（本地无偏好时生效 `light`，用户显式选择 `light`/`dark`/`system` 后跟随偏好）。
pub(crate) const THEME_SCRIPT_LIGHT: &str = r#";(function () {
  var root = document.documentElement
  var mode = 'light'
  try {
    var stored = window.localStorage.getItem('kxed-theme')
    if (stored === 'light' || stored === 'dark') {
      mode = stored
    } else if (stored === 'system') {
      mode = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
    }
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
  // 鼠标点显示键时焦点留在输入框，键盘 Tab 仍能聚焦到它。
  document.addEventListener('mousedown', function (event) {
    var target = event.target
    if (target && typeof target.closest === 'function' && target.closest('[data-kxed-password-toggle]')) event.preventDefault()
  })
})()
"#;
