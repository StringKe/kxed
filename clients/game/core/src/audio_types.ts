import type { PlatformAdapter, VisibilitySource } from '@kxed/solid'

export type AudioTrack = 'bgm' | 'sfx' | 'voice'

export type AudioUnlockState = 'locked' | 'unlocking' | 'unlocked'

export type PointerTriggerTiming = 'down' | 'up' | 'both' | 'none'

export interface GesturePointerTriggers {
  /** 鼠标指针触发时机，默认 `'down'`。 */
  mouse?: PointerTriggerTiming
  /** 触摸指针触发时机，默认 `'up'`。 */
  touch?: PointerTriggerTiming
  /** 触控笔指针触发时机，默认 `'up'`。 */
  pen?: PointerTriggerTiming
}

export interface GestureUnlockOptions {
  /** 指针触发时机配置；默认鼠标按下（`'down'`）、触摸与笔抬起（`'up'`）。 */
  pointerTriggers?: GesturePointerTriggers
  /** 是否在捕获阶段注册手势监听，默认 `false`。 */
  capture?: boolean
  /** 仅接受 `event.isTrusted === true` 的浏览器可信手势，默认 `false`。 */
  requireTrusted?: boolean
  /** 同一次手势的兼容伴生事件去重时间窗（毫秒），默认 `500`。 */
  dedupeWindowMs?: number
  /** 自定义毫秒时钟源（用于确定性测试），默认 `() => Date.now()`。 */
  now?: () => number
}

/** 可用于托管手势监听与主动 `unlock()` 共享同手势去重的原生事件、`Touch` 或自定义标识。 */
export type AudioUnlockGesture = GestureUnlockEvent | object | string | symbol

export interface AudioUnlockOptions {
  /** 处于 `unlocking` 且后端仍未 running 时放弃旧尝试并重新发起，默认 `false`。 */
  restartIfPending?: boolean
  /** 触发本次解锁的原生事件（含 `Touch`、`TouchEvent`、`PointerEvent`、`KeyboardEvent` 或带 `nativeEvent` 的包装事件）或手势标识；与托管监听共享去重。 */
  gesture?: AudioUnlockGesture | undefined
}

export interface TrackState {
  volume: number
  muted: boolean
}

export interface AudioStoreState {
  masterVolume: number
  masterMuted: boolean
  hostMuted: boolean
  suspendedByVisibility: boolean
  unlockState: AudioUnlockState
  tracks: Record<AudioTrack, TrackState>
}

export interface PlayOptions {
  track?: AudioTrack
  loop?: boolean
  volume?: number
  rate?: number
}

export interface AudioPlayRequest {
  track: AudioTrack
  /** 调用方给的单声部音量（0 到 1），不含主音量、静音和分轨增益；增益由 `setMasterGain`、`setTrackGain` 推送，后端自行相乘。 */
  volume: number
  loop: boolean
  rate: number
}

export interface AudioBackendAdapter {
  unlock?(): void | boolean | Promise<void | boolean>
  play(id: string, request: AudioPlayRequest): void | string
  stop?(idOrHandle: string): void
  stopTrack?(track: AudioTrack): void
  setTrackGain(track: AudioTrack, gain: number): void
  setMasterGain(gain: number): void
  suspend?(): void
  resume?(): void | boolean | Promise<void | boolean>
  isUnlocked?(): boolean
  subscribeInterruption?(onInterrupted: () => void): () => void
}

export interface AudioControllerOptions {
  backend?: AudioBackendAdapter
  platform?: Pick<PlatformAdapter, 'visibility'>
  visibility?: VisibilitySource
  autoSuspendOnHidden?: boolean
  initialMasterVolume?: number
  initialTracks?: Partial<Record<AudioTrack, Partial<TrackState>>>
  /** 默认手势解锁配置，可被 `bindGestureUnlock(target, options)` 覆盖。 */
  gestureUnlock?: GestureUnlockOptions
}

export interface GestureUnlockEvent {
  readonly type?: string
  readonly pointerType?: string
  readonly isTrusted?: boolean
  readonly repeat?: boolean
  readonly changedTouches?: ArrayLike<object>
  readonly nativeEvent?: object
}

export interface GestureListenerOptions {
  passive?: boolean
  capture?: boolean
}

export interface GestureUnlockTarget {
  addEventListener(
    type: string,
    listener: (event?: GestureUnlockEvent) => void,
    options?: GestureListenerOptions,
  ): void
  removeEventListener(
    type: string,
    listener: (event?: GestureUnlockEvent) => void,
    options?: boolean | { capture?: boolean },
  ): void
}

export const ALL_TRACKS: readonly AudioTrack[] = ['bgm', 'sfx', 'voice']
export const DEFAULT_POINTER_TRIGGERS: Readonly<Required<GesturePointerTriggers>> = {
  mouse: 'down',
  touch: 'up',
  pen: 'up',
}
export const DEFAULT_GESTURE_DEDUPE_WINDOW_MS = 500

export function clampVolume(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.min(1, Math.max(0, value))
}

export function isPromiseLike<T>(value: unknown): value is PromiseLike<T> {
  return (
    (typeof value === 'object' || typeof value === 'function')
    && value !== null
    && typeof (value as { then?: unknown }).then === 'function'
  )
}

export function createInitialAudioState(
  options: AudioControllerOptions,
  suspendedByVisibility: boolean,
): AudioStoreState {
  return {
    masterVolume: clampVolume(options.initialMasterVolume ?? 1),
    masterMuted: false,
    hostMuted: false,
    suspendedByVisibility,
    unlockState: 'locked',
    tracks: {
      bgm: {
        volume: clampVolume(options.initialTracks?.bgm?.volume ?? 1),
        muted: options.initialTracks?.bgm?.muted ?? false,
      },
      sfx: {
        volume: clampVolume(options.initialTracks?.sfx?.volume ?? 1),
        muted: options.initialTracks?.sfx?.muted ?? false,
      },
      voice: {
        volume: clampVolume(options.initialTracks?.voice?.volume ?? 1),
        muted: options.initialTracks?.voice?.muted ?? false,
      },
    },
  }
}

function createTrackedTrackState(
  getStoreTrack: () => TrackState,
  getSnapshotTrack: () => TrackState,
): TrackState {
  return {
    get volume() {
      void getStoreTrack().volume
      return getSnapshotTrack().volume
    },
    get muted() {
      void getStoreTrack().muted
      return getSnapshotTrack().muted
    },
  }
}

/** 保留 Solid 浏览器端细粒度订阅，同时以影子状态兜底非浏览器运行时 no-op store。 */
export function createTrackedAudioState(
  storeState: AudioStoreState,
  snapshot: AudioStoreState,
): AudioStoreState {
  const trackedTracks: Record<AudioTrack, TrackState> = {
    bgm: createTrackedTrackState(() => storeState.tracks.bgm, () => snapshot.tracks.bgm),
    sfx: createTrackedTrackState(() => storeState.tracks.sfx, () => snapshot.tracks.sfx),
    voice: createTrackedTrackState(() => storeState.tracks.voice, () => snapshot.tracks.voice),
  }

  return {
    get masterVolume() {
      void storeState.masterVolume
      return snapshot.masterVolume
    },
    get masterMuted() {
      void storeState.masterMuted
      return snapshot.masterMuted
    },
    get hostMuted() {
      void storeState.hostMuted
      return snapshot.hostMuted
    },
    get suspendedByVisibility() {
      void storeState.suspendedByVisibility
      return snapshot.suspendedByVisibility
    },
    get unlockState() {
      void storeState.unlockState
      return snapshot.unlockState
    },
    get tracks() {
      void storeState.tracks
      return trackedTracks
    },
  }
}
