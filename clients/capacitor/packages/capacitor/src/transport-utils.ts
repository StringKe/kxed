import {
  cancelledError,
  disconnected,
  offlineError,
  RpcError,
  type CallOptions,
  type ErrorBody,
  type Frame,
} from './types.js'

export interface StreamInbox {
  push: (frame: Frame) => void
  fail: (error: RpcError) => void
  shift: () => Promise<Frame>
  close: () => void
}

export function createStreamInbox(): StreamInbox {
  const frames: Frame[] = []
  const waiters: Array<{ resolve: (frame: Frame) => void; reject: (err: unknown) => void }> = []
  let failure: RpcError | undefined
  let closed = false

  return {
    push(frame) {
      if (closed) return
      const waiter = waiters.shift()
      if (waiter) waiter.resolve(frame)
      else frames.push(frame)
    },
    fail(error) {
      if (closed) return
      failure = error
      closed = true
      while (waiters.length > 0) {
        waiters.shift()!.reject(error)
      }
    },
    shift() {
      const queued = frames.shift()
      if (queued) return Promise.resolve(queued)
      if (failure) return Promise.reject(failure)
      if (closed) return Promise.resolve({ kind: 'done' })
      return new Promise((resolve, reject) => {
        waiters.push({ resolve, reject })
      })
    },
    close() {
      if (closed) return
      closed = true
      while (waiters.length > 0) {
        waiters.shift()!.resolve({ kind: 'done' })
      }
    },
  }
}

export function normalizeHeaders(
  base: Record<string, string> | undefined,
  call: Record<string, string> | undefined,
): Record<string, string> {
  const merged: Record<string, string> = {}
  for (const [key, value] of [...Object.entries(base ?? {}), ...Object.entries(call ?? {})]) {
    const lower = key.toLowerCase()
    for (const existing of Object.keys(merged)) {
      if (existing.toLowerCase() === lower) {
        delete merged[existing]
      }
    }
    if (lower === 'last-event-id' && value === '') continue
    merged[key] = value
  }
  return merged
}

export function findHeader(headers: Record<string, string>, targetLower: string): string | null {
  for (const [key, value] of Object.entries(headers)) {
    if (key.toLowerCase() === targetLower) return value
  }
  return null
}

export function buildRpcCallHeaders(
  baseHeaders: Record<string, string> | undefined,
  defaultApiVersion: number | undefined,
  callOptions: CallOptions,
): {
  headers: Record<string, string>
  idempotencyKey: string | null
  confirmation: string | null
  apiVersion: number | null
  lastEventId: string | null
} {
  const headers = normalizeHeaders(baseHeaders, callOptions.headers)
  const rawApi = findHeader(headers, 'x-kxed-api')
  let apiVersion: number | null = defaultApiVersion ?? null
  if (rawApi !== null) {
    const parsed = Number(rawApi)
    if (Number.isInteger(parsed)) {
      apiVersion = parsed
    }
  } else if (apiVersion !== null) {
    headers['x-kxed-api'] = String(apiVersion)
  }
  return {
    headers,
    idempotencyKey: findHeader(headers, 'idempotency-key'),
    confirmation: findHeader(headers, 'x-password-confirmation'),
    apiVersion,
    lastEventId: findHeader(headers, 'last-event-id'),
  }
}

export function toRpcError(error: unknown): RpcError {
  if (error instanceof RpcError) return error
  if (typeof error === 'object' && error !== null) {
    const record = error as Record<string, unknown>
    const status = typeof record.status === 'number' ? record.status : 0
    const body: ErrorBody = {
      status,
      error: typeof record.error === 'string' ? record.error : typeof record.code === 'string' ? record.code : undefined,
      code: typeof record.code === 'string' ? record.code : typeof record.error === 'string' ? record.error : undefined,
      message: typeof record.message === 'string' ? record.message : String(error),
      details:
        typeof record.details === 'object' && record.details !== null
          ? (record.details as Record<string, string>)
          : undefined,
      fields:
        typeof record.fields === 'object' && record.fields !== null
          ? (record.fields as Record<string, string[]>)
          : undefined,
      retry_after: typeof record.retry_after === 'number' ? record.retry_after : undefined,
    }
    if (typeof record.data === 'object' && record.data !== null) {
      const data = record.data as ErrorBody
      const resolvedStatus = data.status ?? status
      return new RpcError(resolvedStatus, { ...body, ...data, status: resolvedStatus })
    }
    if (status === 503 && body.details?.reason === 'offline') {
      return offlineError(body.message)
    }
    if (status === 499 || body.code === 'rpc_cancelled') {
      return cancelledError(body.message)
    }
    if (status > 0 || body.error || body.code) {
      return new RpcError(status, body)
    }
  }
  return disconnected(error)
}

export function isUpgradeRequired(error: RpcError): boolean {
  return error.status === 426 || error.code === 'rpc_upgrade_required'
}
