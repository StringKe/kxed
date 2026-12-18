import {
  DEFAULT_GESTURE_DEDUPE_WINDOW_MS,
  DEFAULT_POINTER_TRIGGERS,
  type AudioUnlockGesture,
  type GesturePointerTriggers,
  type GestureUnlockEvent,
  type GestureUnlockOptions,
  type PointerTriggerTiming,
} from './audio_types.js'

export interface ResolvedGestureConfig {
  readonly pointerTriggers: Readonly<Required<GesturePointerTriggers>>
  readonly capture: boolean
  readonly requireTrusted: boolean
  readonly dedupeWindowMs: number
  readonly now: () => number
}

interface CompanionGestureState {
  at: number
  touchCompanion?: 'touchend' | 'pointerup' | 'touchstart' | 'pointerdown'
  pendingClick: boolean
  awaitingMouseUp: boolean
}

function defaultNow(): number {
  return Date.now()
}

function normalizePointerTriggers(
  base?: GesturePointerTriggers,
  override?: GesturePointerTriggers,
): Readonly<Required<GesturePointerTriggers>> {
  return {
    mouse: override?.mouse ?? base?.mouse ?? DEFAULT_POINTER_TRIGGERS.mouse,
    touch: override?.touch ?? base?.touch ?? DEFAULT_POINTER_TRIGGERS.touch,
    pen: override?.pen ?? base?.pen ?? DEFAULT_POINTER_TRIGGERS.pen,
  }
}

export function normalizeGestureUnlockConfig(
  base?: GestureUnlockOptions,
  override?: GestureUnlockOptions,
): ResolvedGestureConfig {
  const rawWindow = override?.dedupeWindowMs ?? base?.dedupeWindowMs ?? DEFAULT_GESTURE_DEDUPE_WINDOW_MS
  return {
    pointerTriggers: normalizePointerTriggers(base?.pointerTriggers, override?.pointerTriggers),
    capture: override?.capture ?? base?.capture ?? true,
    requireTrusted: override?.requireTrusted ?? base?.requireTrusted ?? false,
    dedupeWindowMs: Number.isFinite(rawWindow) ? Math.max(0, rawWindow) : DEFAULT_GESTURE_DEDUPE_WINDOW_MS,
    now: override?.now ?? base?.now ?? defaultNow,
  }
}

function timingIncludes(timing: PointerTriggerTiming, phase: 'down' | 'up'): boolean {
  return timing === phase || timing === 'both'
}

export function resolveGestureEvents(
  triggers: Readonly<Required<GesturePointerTriggers>>,
): readonly string[] {
  const events: string[] = []
  const timings = [triggers.mouse, triggers.touch, triggers.pen]
  if (timings.some((t) => timingIncludes(t, 'down'))) {
    events.push('pointerdown')
  }
  if (timings.some((t) => timingIncludes(t, 'up'))) {
    events.push('pointerup')
  }
  if (timingIncludes(triggers.touch, 'down')) {
    events.push('touchstart')
  }
  if (timingIncludes(triggers.touch, 'up')) {
    events.push('touchend')
  }
  events.push('click', 'keydown')
  return events
}

function resolvePointerTiming(
  pointerType: string | undefined,
  triggers: Readonly<Required<GesturePointerTriggers>>,
): PointerTriggerTiming {
  if (pointerType === 'mouse') return triggers.mouse
  if (pointerType === 'pen') return triggers.pen
  return triggers.touch
}

function shouldTriggerEvent(
  eventType: string,
  event: GestureUnlockEvent | undefined,
  triggers: Readonly<Required<GesturePointerTriggers>>,
): boolean {
  if (eventType === 'keydown') return event?.repeat !== true
  if (eventType === 'pointerdown' || eventType === 'pointerup') {
    const phase = eventType === 'pointerdown' ? 'down' : 'up'
    if (typeof event?.pointerType === 'string' && event.pointerType.length > 0) {
      return timingIncludes(resolvePointerTiming(event.pointerType, triggers), phase)
    }
    return [triggers.mouse, triggers.touch, triggers.pen].some((t) => timingIncludes(t, phase))
  }
  if (eventType === 'touchstart') return timingIncludes(triggers.touch, 'down')
  if (eventType === 'touchend') return timingIncludes(triggers.touch, 'up')
  return true
}

function appendChangedTouches(target: object[], value: unknown): void {
  if (!value || typeof value !== 'object') return
  const touches = (value as { readonly changedTouches?: ArrayLike<unknown> }).changedTouches
  if (!touches || typeof touches.length !== 'number') return
  for (let i = 0; i < touches.length; i += 1) {
    const item = touches[i]
    if (item && typeof item === 'object') {
      target.push(item)
    }
  }
}

function extractGestureObjects(gesture: unknown): object[] {
  if (!gesture || typeof gesture !== 'object') return []
  const objects: object[] = [gesture]
  appendChangedTouches(objects, gesture)
  const nativeEvent = (gesture as { readonly nativeEvent?: unknown }).nativeEvent
  if (nativeEvent && typeof nativeEvent === 'object' && nativeEvent !== gesture) {
    objects.push(nativeEvent)
    appendChangedTouches(objects, nativeEvent)
  }
  return objects
}

function extractGestureMeta(gesture: unknown): { eventType?: string; pointerType?: string } {
  if (!gesture || typeof gesture !== 'object') return {}
  const raw = gesture as GestureUnlockEvent
  const native = raw.nativeEvent && typeof raw.nativeEvent === 'object'
    ? (raw.nativeEvent as GestureUnlockEvent)
    : undefined
  const eventType = typeof native?.type === 'string' && native.type.length > 0
    ? native.type
    : typeof raw.type === 'string' && raw.type.length > 0
      ? raw.type
      : undefined
  const pointerType = typeof native?.pointerType === 'string' && native.pointerType.length > 0
    ? native.pointerType
    : typeof raw.pointerType === 'string' && raw.pointerType.length > 0
      ? raw.pointerType
      : undefined
  return { eventType, pointerType }
}

export function makeGestureConfigKey(config: ResolvedGestureConfig): string {
  const { mouse, touch, pen } = config.pointerTriggers
  return `${mouse}:${touch}:${pen}:${config.capture ? 1 : 0}:${config.requireTrusted ? 1 : 0}:${config.dedupeWindowMs}`
}

/** 对同一次物理手势的冒泡重复、伴生事件与主动解锁共享标识去重，放行后续独立新手势。 */
export class GestureDeduplicator {
  private readonly handledEvents = new WeakSet<object>()
  private readonly unlockedObjects = new WeakSet<object>()
  private activePrimitiveGesture: string | symbol | undefined
  private companion: CompanionGestureState | null = null

  reset(): void {
    this.companion = null
    this.activePrimitiveGesture = undefined
  }

  evaluate(
    eventType: string,
    event: GestureUnlockEvent | undefined,
    config: ResolvedGestureConfig,
  ): 'trigger' | 'duplicate' | 'ignore' {
    const objects = extractGestureObjects(event)
    if (this.hasAnyObject(this.handledEvents, objects)) {
      return 'duplicate'
    }
    if (this.hasAnyObject(this.unlockedObjects, objects)) {
      const now = config.now()
      const pointerType = typeof event?.pointerType === 'string' ? event.pointerType : undefined
      this.addAllObjects(this.handledEvents, objects)
      this.addAllObjects(this.unlockedObjects, objects)
      if (!this.companion && shouldTriggerEvent(eventType, event, config.pointerTriggers)) {
        this.recordTriggeredGesture(eventType, pointerType, now, event?.key)
      }
      return 'duplicate'
    }
    if (config.requireTrusted && event?.isTrusted !== true) {
      return 'ignore'
    }

    const now = config.now()
    const pointerType = typeof event?.pointerType === 'string' ? event.pointerType : undefined
    if (!shouldTriggerEvent(eventType, event, config.pointerTriggers)) {
      this.observeFilteredEvent(eventType, pointerType, now)
      return 'ignore'
    }

    if (this.consumeCompanion(eventType, pointerType, now, config.dedupeWindowMs)) {
      this.addAllObjects(this.handledEvents, objects)
      this.addAllObjects(this.unlockedObjects, objects)
      return 'duplicate'
    }

    this.addAllObjects(this.handledEvents, objects)
    this.recordTriggeredGesture(eventType, pointerType, now, event?.key)
    return 'trigger'
  }

  isDuplicateUnlockGesture(
    gesture: AudioUnlockGesture | undefined,
    now: number,
    dedupeWindowMs: number,
  ): boolean {
    if (gesture === undefined || gesture === null) return false
    if (typeof gesture === 'string' || typeof gesture === 'symbol') {
      return this.activePrimitiveGesture === gesture
    }
    const objects = extractGestureObjects(gesture)
    if (this.hasAnyObject(this.unlockedObjects, objects)) {
      this.addAllObjects(this.unlockedObjects, objects)
      return true
    }
    const { eventType, pointerType } = extractGestureMeta(gesture)
    if (eventType && this.consumeCompanion(eventType, pointerType, now, dedupeWindowMs)) {
      this.addAllObjects(this.handledEvents, objects)
      this.addAllObjects(this.unlockedObjects, objects)
      return true
    }
    return false
  }

  recordUnlockedGesture(gesture: AudioUnlockGesture | undefined, now: number): void {
    if (gesture === undefined || gesture === null) {
      this.activePrimitiveGesture = undefined
      return
    }
    if (typeof gesture === 'string' || typeof gesture === 'symbol') {
      this.activePrimitiveGesture = gesture
      this.companion = null
      return
    }
    this.activePrimitiveGesture = undefined
    const objects = extractGestureObjects(gesture)
    const alreadyHandledByManaged = this.hasAnyObject(this.handledEvents, objects)
    this.addAllObjects(this.unlockedObjects, objects)
    if (alreadyHandledByManaged) return
    const { eventType, pointerType } = extractGestureMeta(gesture)
    if (eventType) {
      this.recordTriggeredGesture(eventType, pointerType, now)
    } else {
      this.companion = null
    }
  }

  private hasAnyObject(set: WeakSet<object>, objects: readonly object[]): boolean {
    for (const item of objects) {
      if (set.has(item)) return true
    }
    return false
  }

  private addAllObjects(set: WeakSet<object>, objects: readonly object[]): void {
    for (const item of objects) {
      set.add(item)
    }
  }

  private observeFilteredEvent(eventType: string, pointerType: string | undefined, now: number): void {
    if (eventType === 'pointerdown' && pointerType !== 'mouse') {
      // 新的非鼠标按下意味着下一次触碰开始，清除上一次抬起遗留的伴生去重状态。
      if (this.companion && !this.companion.awaitingMouseUp) {
        this.companion = null
      }
      return
    }
    if (eventType === 'pointerup' && pointerType === 'mouse' && this.companion?.awaitingMouseUp) {
      // 鼠标长按后抬起会紧跟合成 click，刷新时刻确保同一次点击的 click 被去重。
      this.companion.at = now
      this.companion.awaitingMouseUp = false
    }
  }

  private consumeCompanion(
    eventType: string,
    pointerType: string | undefined,
    now: number,
    windowMs: number,
  ): boolean {
    const state = this.companion
    if (!state) return false

    const withinWindow = now - state.at <= windowMs
    if (!withinWindow) {
      if (!state.awaitingMouseUp) {
        this.companion = null
      }
      return false
    }

    if (eventType === 'click' && state.pendingClick) {
      this.companion = null
      return true
    }

    if (state.touchCompanion === eventType) {
      const matchesTouchPointer = (eventType === 'pointerup' || eventType === 'pointerdown')
        ? pointerType === 'touch'
        : true
      if (matchesTouchPointer) {
        state.touchCompanion = undefined
        state.at = now
        return true
      }
    }

    return false
  }

  private recordTriggeredGesture(
    eventType: string,
    pointerType: string | undefined,
    now: number,
    key?: string,
  ): void {
    if (eventType === 'keydown' && (key === 'Enter' || key === ' ')) {
      // 聚焦按钮上按 Enter 或空格会合成一次 click，登记后与 keydown 视为同一手势。
      this.companion = { at: now, pendingClick: true, awaitingMouseUp: false }
    } else if (eventType === 'touchend') {
      this.companion = { at: now, touchCompanion: 'pointerup', pendingClick: true, awaitingMouseUp: false }
    } else if (eventType === 'pointerup' && pointerType === 'touch') {
      this.companion = { at: now, touchCompanion: 'touchend', pendingClick: true, awaitingMouseUp: false }
    } else if (eventType === 'pointerup') {
      this.companion = { at: now, pendingClick: true, awaitingMouseUp: false }
    } else if (eventType === 'touchstart') {
      this.companion = { at: now, touchCompanion: 'pointerdown', pendingClick: true, awaitingMouseUp: false }
    } else if (eventType === 'pointerdown' && pointerType === 'touch') {
      this.companion = { at: now, touchCompanion: 'touchstart', pendingClick: true, awaitingMouseUp: false }
    } else if (eventType === 'pointerdown' && (!pointerType || pointerType === 'mouse')) {
      this.companion = { at: now, pendingClick: true, awaitingMouseUp: true }
    } else if (eventType === 'pointerdown') {
      this.companion = { at: now, pendingClick: true, awaitingMouseUp: false }
    } else {
      this.companion = null
    }
  }
}
