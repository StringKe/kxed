import { eventDelay } from './event-timing'
import { fieldValue } from './field-value'

export interface DomAction {
  method: string
  params: unknown[]
  metadata: Record<string, unknown>
  value?: boolean
  key?: string | null
  prevent?: boolean
  self?: boolean
  debounce?: number
  throttle?: number | null
}

export function readAction(element: HTMLElement, trigger: string, event: Event) {
  const raw = element.getAttribute(`data-livecell-on-${trigger}`)
  const action: DomAction = JSON.parse(raw || '{}')
  if (!action || typeof action.method !== 'string' || !action.method.trim() || !Array.isArray(action.params) || !action.metadata || typeof action.metadata !== 'object' || Array.isArray(action.metadata)) throw new Error('Invalid Livecell event action')
  if (action.self && event.target !== element) return null
  if (action.key != null && (!('key' in event) || event.key !== action.key)) return null
  const params = [...action.params]
  if (action.value) {
    const target = event.target
    if (!(target instanceof HTMLInputElement || target instanceof HTMLSelectElement || target instanceof HTMLTextAreaElement)) throw new Error('Livecell event value requires a form control')
    const value = fieldValue(target)
    if (value === undefined) throw new Error('Livecell event value requires a form control')
    params.push(value)
  }
  return {
    ...action,
    params,
    debounce: eventDelay(action.debounce),
    throttle: action.throttle == null ? undefined : eventDelay(action.throttle),
  }
}

export function composing(event: Event) {
  return ('isComposing' in event && event.isComposing === true) || ('keyCode' in event && event.keyCode === 229)
}
