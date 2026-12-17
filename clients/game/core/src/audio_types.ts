import type { PlatformAdapter, VisibilitySource } from '@kxed/solid'

export type AudioTrack = 'bgm' | 'sfx' | 'voice'

export type AudioUnlockState = 'locked' | 'unlocking' | 'unlocked'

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
  volume: number
  loop: boolean
  rate: number
}

export interface AudioBackendAdapter {
  unlock?(): void | boolean | Promise<void | boolean>
  play(id: string, request: AudioPlayRequest): void | string
  stop?(idOrHandle: string): void
  stopTrack?(track: AudioTrack): void
  setTrackGain?(track: AudioTrack, gain: number): void
  setMasterGain?(gain: number): void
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
}

export interface GestureUnlockTarget {
  addEventListener(type: string, listener: () => void, options?: { passive?: boolean }): void
  removeEventListener(type: string, listener: () => void): void
}

export const ALL_TRACKS: readonly AudioTrack[] = ['bgm', 'sfx', 'voice']
export const GESTURE_EVENTS = ['pointerdown', 'touchstart', 'touchend', 'click', 'keydown'] as const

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
