import { decodeWireResponse, type WireDispatch, type WireEffect, type WireResponse } from '../protocol'

export { decodeWireResponse }

export function isServerResponse(response: unknown): response is WireResponse {
  try {
    decodeWireResponse(response)
    return true
  } catch {
    return false
  }
}

export function dispatchServerEvents(dispatches: WireDispatch[], element: HTMLElement) {
  for (const dispatch of dispatches) {
    const target: EventTarget = dispatch.self ? element : window
    target.dispatchEvent(new CustomEvent(dispatch.name, { detail: dispatch.params }))
  }
}

export function recoverNavigationLocation(effects: WireEffect[]) {
  const effect = effects.find((candidate): candidate is Extract<WireEffect, { kind: 'navigate'; url: string }> => candidate.kind === 'navigate' && 'url' in candidate)
  if (!effect) throw new Error('Missing Livewire navigation recovery URL')
  const target = new URL(effect.url, window.location.href)
  if (target.origin !== window.location.origin || target.hash) throw new Error('Unsafe Livewire navigation recovery URL')
  window.location.assign(target.href)
}
