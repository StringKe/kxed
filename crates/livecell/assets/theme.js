;(function () {
  var root = document.documentElement
  var mode = 'light'
  try {
    if (window.matchMedia('(prefers-color-scheme: dark)').matches) mode = 'dark'
  } catch {}
  try {
    var stored = window.localStorage.getItem('kxed-theme')
    if (stored === 'light' || stored === 'dark') mode = stored
  } catch {}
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
  // 原生账户表单（登录、改密、二次验证、退出等）不加载 Livecell runtime，由首屏同步脚本拦截连点重复提交，避免旧会话 CSRF 失效后误报 403。
  if (!window.__kxedSubmitGuardInstalled) {
    window.__kxedSubmitGuardInstalled = true
    var SUBMIT_GUARD = 'form[data-kxed-submit-guard], form.kxed-account-form'
    var SUBMIT_BUTTON = 'button[type="submit"], button:not([type]), input[type="submit"]'
    document.addEventListener('submit', function (event) {
      if (event.defaultPrevented) return
      var target = event.target
      if (!target || typeof target.closest !== 'function') return
      var form = target.tagName === 'FORM' ? target : target.closest(SUBMIT_GUARD)
      if (!form || typeof form.matches !== 'function' || !form.matches(SUBMIT_GUARD)) return
      if (form.hasAttribute('data-livecell-submit') || form.hasAttribute('data-livecell-on-submit')) return
      if (form.getAttribute('data-kxed-submitting') === 'true') {
        event.preventDefault()
        return
      }
      form.setAttribute('data-kxed-submitting', 'true')
      var submitter = event.submitter
      var button = submitter && typeof submitter.matches === 'function' && submitter.matches(SUBMIT_BUTTON) ? submitter : form.querySelector(SUBMIT_BUTTON)
      if (button) {
        button.setAttribute('aria-busy', 'true')
        if (!button.hasAttribute('aria-disabled')) {
          button.setAttribute('aria-disabled', 'true')
          button.setAttribute('data-kxed-submit-guard-disabled', 'true')
        }
        button.setAttribute('data-kxed-submit-guard-busy', 'true')
      }
    })
    window.addEventListener('pageshow', function (event) {
      if (!event.persisted) return
      var forms = document.querySelectorAll('form[data-kxed-submitting="true"]')
      for (var i = 0; i < forms.length; i += 1) {
        var form = forms[i]
        form.removeAttribute('data-kxed-submitting')
        var buttons = form.querySelectorAll('[data-kxed-submit-guard-busy="true"]')
        for (var j = 0; j < buttons.length; j += 1) {
          var button = buttons[j]
          button.removeAttribute('aria-busy')
          button.removeAttribute('data-kxed-submit-guard-busy')
          if (button.getAttribute('data-kxed-submit-guard-disabled') === 'true') {
            button.removeAttribute('aria-disabled')
            button.removeAttribute('data-kxed-submit-guard-disabled')
          }
        }
      }
    })
  }
})()
