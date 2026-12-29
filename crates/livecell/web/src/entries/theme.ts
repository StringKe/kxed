import { installSubmitGuard } from '#runtime/behavior/affordances'
import { DEFAULT_THEME_ATTRIBUTE, preferredThemeMode, THEME_ATTRIBUTE } from '#runtime/behavior/theme'

// 首屏脚本：在 <head> 里同步执行，首次绘制前写好配色。账户页与结果页不加载 runtime，密码显隐和防重复提交也由它负责。
const root = document.documentElement

// 页面可能由没有主题的 Layout 渲染，默认配色只写在宿主交来的脚本标签上；搬到 <html> 后 runtime 才读得到。
const declared = document.currentScript?.getAttribute(DEFAULT_THEME_ATTRIBUTE)
if (declared && !root.hasAttribute(DEFAULT_THEME_ATTRIBUTE)) root.setAttribute(DEFAULT_THEME_ATTRIBUTE, declared)
root.setAttribute(THEME_ATTRIBUTE, preferredThemeMode())

const passwordToggle = (event: Event) => (event.target instanceof Element ? event.target.closest('[data-kxed-password-toggle]') : null)

document.addEventListener('click', (event) => {
  const button = passwordToggle(event)
  const input = button && document.getElementById(button.getAttribute('data-kxed-password-toggle') ?? '')
  if (!button || !(input instanceof HTMLInputElement)) return
  const showing = input.type === 'password'
  input.type = showing ? 'text' : 'password'
  button.setAttribute('aria-pressed', String(showing))
})

// 鼠标点显示键时焦点留在输入框，键盘 Tab 仍能聚焦到它。
document.addEventListener('mousedown', (event) => {
  if (passwordToggle(event)) event.preventDefault()
})

// 只读的勾选、单选与开关保持可聚焦，浏览器不认它们的 readonly：在捕获阶段取消改值的默认动作，键盘与点标签也走这里。
document.addEventListener(
  'click',
  (event) => {
    if (event.target instanceof HTMLInputElement && event.target.dataset.kxedReadonly) event.preventDefault()
  },
  true,
)

installSubmitGuard()
