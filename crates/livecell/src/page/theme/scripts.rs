macro_rules! theme_script_with_default {
    ($mode:literal) => {
        concat!(
            r#";(function () {
  var root = document.documentElement
  var mode = '"#,
            $mode,
            r#"'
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
"#,
        )
    };
}

/// 默认暗色模式的首屏阻塞主题脚本（本地无偏好时生效 `dark`，用户显式选择 `light`/`dark`/`system` 后跟随偏好）。
pub(crate) const THEME_SCRIPT_DARK: &str = theme_script_with_default!("dark");

/// 默认浅色模式的首屏阻塞主题脚本（本地无偏好时生效 `light`，用户显式选择 `light`/`dark`/`system` 后跟随偏好）。
pub(crate) const THEME_SCRIPT_LIGHT: &str = theme_script_with_default!("light");
