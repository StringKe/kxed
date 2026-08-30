import type { DispatchRequest, KxedCall, KxedCallOptions, KxedCapabilities, KxedMutationOptions, KxedMutationRequest, KxedQueryRequest, KxedRequestBrowser, KxedResult, KxedUploadOptions, MutationPolicy, WireCall, WireUpdate } from '../protocol'
import type { KxedHooks } from '../extensions'
import { UploadTransport } from '../transports/upload'

export interface KxedRequestHost {
  capabilities(): Promise<KxedCapabilities>
  dispatch(request: DispatchRequest): Promise<KxedResult>
}

export class KxedRequests implements KxedRequestBrowser {
  private readonly uploads = new UploadTransport()

  constructor(
    private readonly host: KxedRequestHost,
    private readonly hooks: KxedHooks,
  ) {}

  get() {
    return this.host.capabilities()
  }

  query(request: KxedQueryRequest) {
    return this.dispatch({ kind: 'query', transport: 'query', updates: [], calls: this.calls(request.calls) })
  }

  post(request: KxedMutationRequest) {
    return this.mutate(request, 'post')
  }

  websocket(request: KxedMutationRequest) {
    return this.mutate(request, 'websocket')
  }

  call(method: string, params: readonly unknown[] = [], options: KxedCallOptions = {}) {
    return this.mutate({ calls: [{ method, params, metadata: options.metadata }] }, options.transport || 'auto')
  }

  update(path: string, value: unknown, options: KxedMutationOptions = {}) {
    return this.mutate({ updates: [{ path, value }] }, options.transport || 'auto')
  }

  batch(request: KxedMutationRequest, options: KxedMutationOptions = {}) {
    return this.mutate(request, options.transport || 'auto')
  }

  async upload(field: string, files: FileList | readonly File[], options: KxedUploadOptions = {}) {
    if (!field) throw new Error('Livewire upload field is required')
    const selected = Array.from(files)
    if (selected.length === 0) throw new Error('Livewire upload requires at least one file')
    this.hooks.emit('upload.started', { field, files: selected })
    try {
      const uploaded = []
      for (const file of selected) uploaded.push(await this.uploads.upload(field, file, options.signal, (detail) => this.hooks.emit('upload.progress', detail)))
      const value = options.multiple ? uploaded : uploaded[0]
      const result = await this.update(field, value)
      this.hooks.emit('upload.completed', { field, files: uploaded, result })
      return result
    } catch (error) {
      this.hooks.emit('upload.failed', { field, error })
      throw error
    }
  }

  private mutate(request: KxedMutationRequest, transport: MutationPolicy) {
    return this.dispatch({ kind: 'event', transport, updates: this.updates(request.updates || []), calls: this.calls(request.calls || []) })
  }

  private dispatch(request: DispatchRequest) {
    if (request.calls.length + request.updates.length === 0) return Promise.reject(new Error('Livewire request must contain an update or call'))
    return this.host.dispatch(request)
  }

  private calls(calls: readonly KxedCall[]): WireCall[] {
    return calls.map((call) => ({ method: call.method, params: [...(call.params || [])], metadata: { ...call.metadata } }))
  }

  private updates(updates: readonly WireUpdate[]): WireUpdate[] {
    return updates.map((update) => ({ path: update.path, value: update.value }))
  }
}
