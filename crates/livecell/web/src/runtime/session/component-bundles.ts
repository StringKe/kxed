import { bundleHash, componentBundles } from '#runtime/transport/asset-registry'
import { ensureBundle } from '#runtime/transport/bundles'
import type { ModalDialog } from '#runtime/ui/modal-dialog'
import type { AlpineRuntime } from '#runtime/behavior/globals'
import { noticeText } from '#runtime/ui/notice-text'
import { showVersionMismatchNotice } from './failure-notice'

export function prepareCarriers(scope: Element | null, trigger: HTMLElement, dialog: ModalDialog) {
  if (!scope?.querySelector) return true
  let ready = true
  for (const { name, carriers, syncCarriers } of componentBundles) {
    if (!carriers || !scope.querySelector(carriers)) continue
    const commit = syncCarriers?.()
    if (commit) {
      commit(scope)
      continue
    }
    ready = false
    void ensureBundle(name).catch(() => {})
  }
  if (ready) return true
  const text = noticeText('command-failed', trigger)
  dialog.show(text.title, text.message, [{ label: text.dismiss, className: 'kxed-color-primary' }], trigger)
  return false
}

const resumeComponents = new Map<string, () => void>()

export function componentsReady(bundle: string) {
  resumeComponents.get(bundle)?.()
  resumeComponents.delete(bundle)
}

export function deferMissingComponents(alpine: AlpineRuntime) {
  if (!alpine.deferInit) return
  for (const bundle of componentBundles) {
    const hash = bundleHash(bundle.name)
    if (!hash) continue
    const failed = document.head?.querySelector?.(`script[data-kxed-asset="script:file:assets/kxed-${bundle.name}.js:${hash}"]:not([data-kxed-ready])`)
    const widgets = bundle.widgets && !bundle.syncCarriers?.() ? document.querySelectorAll(bundle.widgets) : []
    if (!failed && !widgets.length) continue
    const ready = new Promise<void>((resolve) => resumeComponents.set(bundle.name, resolve))
    const retry = () => void ensureBundle(bundle.name).catch(() => showVersionMismatchNotice())
    const controller = new AbortController()
    const options = { signal: controller.signal }
    const retryOn = (root: Element) => {
      root.addEventListener('focusin', retry, options)
      root.addEventListener('pointerdown', retry, options)
    }
    for (const widget of widgets) retryOn(widget)
    for (const root of failed ? document.querySelectorAll('[x-data^="kxed"]') : []) {
      const data = root.getAttribute('x-data')!
      if (componentBundles.find((owner) => owner.components.test(data)) !== bundle) continue
      alpine.deferInit(root, ready)
      retryOn(root)
    }
    void ready.then(() => controller.abort())
  }
}
