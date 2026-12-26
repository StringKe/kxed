import { assetRegistry, ASSET_LOAD_TIMEOUT_MS, bundleHash, isComponentBundle } from './registry'
import type { ModalDialog } from '../dom/modal-dialog'
import type { AlpineRuntime, ComponentBundle } from '../globals'
import { noticeText } from '../dom/notice-text'
import { showVersionMismatchNotice } from '../client/failure-notice'

export function prepareCarriers(scope: Element | null, trigger: HTMLElement, dialog: ModalDialog) {
  if (!scope?.querySelector) return true
  let ready = true
  const sync = (bundle: ComponentBundle, commit?: (scope: Element) => void) => {
    if (commit) return commit(scope)
    ready = false
    void ensureBundle(bundle).catch(() => {})
  }
  if (scope.querySelector('[data-livecell-mask], [data-livecell-pin]')) sync('form-widgets', window.Kxed?.syncCarriers)
  if (scope.querySelector('input[data-kxed-range-part]:read-write')) sync('sdui-components', window.Kxed?.syncDateRanges)
  if (ready) return true
  const text = noticeText('command-failed', trigger)
  dialog.show(text.title, text.message, [{ label: text.dismiss, className: 'kxed-color-primary' }], trigger)
  return false
}

const SDUI_PICKERS = '[data-livecell-date-range],[data-livecell-custom-select],[data-livecell-color-picker],[data-livecell-date-picker],[data-livecell-time-picker],.kxed-select-panel,.kxed-tree-select'
const resumeComponents = new Map<ComponentBundle, () => void>()

export function componentsReady(bundle: ComponentBundle) {
  resumeComponents.get(bundle)?.()
  resumeComponents.delete(bundle)
}

function componentOwner(data: string): ComponentBundle {
  if (/^kxed(Picker|TagsInput)\b/.test(data)) return 'form-widgets'
  return /^kxedRichtext\b/.test(data) ? 'richtext' : 'sdui-components'
}

export function deferMissingComponents(alpine: AlpineRuntime) {
  if (!alpine.deferInit) return
  for (const bundle of ['form-widgets', 'sdui-components', 'richtext'] as const) {
    const hash = bundleHash(bundle)
    if (!hash) continue
    const failed = document.head?.querySelector?.(`script[data-kxed-asset="script:file:assets/kxed-${bundle}.js:${hash}"]:not([data-kxed-ready])`)
    const pickers = bundle === 'sdui-components' && !window.Kxed?.syncDateRanges ? document.querySelectorAll(SDUI_PICKERS) : []
    if (!failed && !pickers.length) continue
    const ready = new Promise<void>((resolve) => resumeComponents.set(bundle, resolve))
    const retry = () => void ensureBundle(bundle).catch(() => showVersionMismatchNotice())
    const controller = new AbortController()
    const options = { signal: controller.signal }
    const retryOn = (root: Element) => {
      root.addEventListener('focusin', retry, options)
      root.addEventListener('pointerdown', retry, options)
    }
    for (const picker of pickers) retryOn(picker)
    for (const root of failed ? document.querySelectorAll('[x-data^="kxed"]') : []) {
      if (componentOwner(root.getAttribute('x-data')!) !== bundle) continue
      alpine.deferInit(root, ready)
      retryOn(root)
    }
    void ready.then(() => controller.abort())
  }
}

export async function ensureBundle(name: 'upload' | 'clients' | ComponentBundle) {
  const root = document.querySelector('[data-livecell-endpoint]')
  const file = `kxed-${name}.js`
  const endpoint = root?.getAttribute('data-livecell-endpoint')
  const hash = bundleHash(name)
  if (!endpoint || !hash) throw new Error(`Missing Livecell ${name} script`)
  const url = `assets/${hash}/${file}`
  const key = `script:file:assets/${file}:${hash}`
  const script = document.head.querySelector(`script[data-kxed-asset="${key}"]`)
  if (script && !script.hasAttribute('data-kxed-ready') && document.readyState !== 'complete') {
    await new Promise<void>((resolve) => {
      const done = () => {
        clearTimeout(timeout)
        window.removeEventListener('load', done)
        script.removeEventListener('load', done)
        script.removeEventListener('error', done)
        resolve()
      }
      const timeout = setTimeout(done, ASSET_LOAD_TIMEOUT_MS)
      script.addEventListener('load', done, { once: true })
      script.addEventListener('error', done, { once: true })
      window.addEventListener('load', done, { once: true })
    })
  }
  const order = isComponentBundle(name) ? 'before_alpine' : 'application'
  await assetRegistry.install([{ kind: 'script', source: { kind: 'file', url }, key, defer: true, module: false, order }], endpoint)
}
