//#region browser/api.d.ts
type RequestMode = 'get' | 'query' | 'post' | 'websocket';
type MutationPolicy = 'auto' | 'post' | 'websocket';
type CommandKind = 'connect' | 'event' | 'query' | 'navigate' | 'drop' | 'remount';
interface KxedLimits {
  operations: number;
  request_bytes: number;
  store_bytes: number;
}
interface KxedRemountedDetail {
  restored: number;
  truncated: string[];
}
interface KxedRestoreTruncatedDetail {
  paths: string[];
}
interface KxedOfflineDetail {
  attempts: number;
}
interface KxedBrowser {
  readonly request: KxedRequestBrowser;
  send(target: string, payload?: Record<string, unknown>): Promise<KxedResult>;
  navigate(url: string): Promise<KxedResult>;
  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose;
  hook(name: string, handler: KxedHookHandler, options?: KxedHookOptions): KxedDispose;
  directive(name: string, events: string[], handler: KxedDirectiveHandler): KxedDispose;
  use(plugin: KxedPlugin): KxedDispose;
}
interface KxedRequestBrowser {
  get(): Promise<KxedCapabilities>;
  query(request: KxedQueryRequest): Promise<KxedResult>;
  post(request: KxedMutationRequest): Promise<KxedResult>;
  websocket(request: KxedMutationRequest): Promise<KxedResult>;
  call(method: string, params?: readonly unknown[], options?: KxedCallOptions): Promise<KxedResult>;
  update(path: string, value: unknown, options?: KxedMutationOptions): Promise<KxedResult>;
  batch(request: KxedMutationRequest, options?: KxedMutationOptions): Promise<KxedResult>;
  upload(field: string, files: FileList | readonly File[], options?: KxedUploadOptions): Promise<KxedResult>;
}
interface KxedCapabilities {
  protocol: number;
  transport: RequestMode[];
  limits?: KxedLimits;
}
interface KxedCall {
  method: string;
  params?: readonly unknown[];
  metadata?: Readonly<Record<string, unknown>>;
}
interface KxedUpdate {
  path: string;
  value: unknown;
}
interface KxedQueryRequest {
  calls: readonly KxedCall[];
}
interface KxedMutationRequest {
  updates?: readonly KxedUpdate[];
  calls?: readonly KxedCall[];
}
interface KxedCallOptions {
  metadata?: Readonly<Record<string, unknown>>;
  transport?: MutationPolicy;
}
interface KxedMutationOptions {
  transport?: MutationPolicy;
}
interface KxedUploadOptions {
  multiple?: boolean;
  signal?: AbortSignal;
}
interface KxedUploadedFile {
  token: string;
  name: string;
  content_type: string;
  size: number;
}
interface KxedPlugin {
  name: string;
  setup(kxed: KxedBrowser): void | KxedDispose;
}
interface KxedResult {
  value: unknown;
  returns: unknown[];
  revision: number;
}
interface KxedCommandError extends Error {
  code: string;
  operationIndex: number;
  target: string;
  returns: unknown[];
  revision: number;
}
interface KxedHookOptions {
  priority?: number;
}
type KxedHookHandler = (detail: unknown) => void;
type KxedDirectiveHandler = (element: HTMLElement, event: Event, expression: string) => void;
type KxedDispose = () => void;
interface AlpineMorphOptions {
  key(element: Element): string | null;
  lookahead?: boolean;
}
interface AlpineRuntime {
  morph(target: Element, html: string, options?: AlpineMorphOptions): void;
  magic(name: string, factory: () => KxedBrowser): void;
}
declare global {
  interface Window {
    $kxed: KxedBrowser;
    Alpine: AlpineRuntime;
  }
}
//#endregion
export { AlpineMorphOptions, AlpineRuntime, CommandKind, KxedBrowser, KxedCall, KxedCallOptions, KxedCapabilities, KxedCommandError, KxedDirectiveHandler, KxedDispose, KxedHookHandler, KxedHookOptions, KxedLimits, KxedMutationOptions, KxedMutationRequest, KxedOfflineDetail, KxedPlugin, KxedQueryRequest, KxedRemountedDetail, KxedRequestBrowser, KxedRestoreTruncatedDetail, KxedResult, KxedUpdate, KxedUploadOptions, KxedUploadedFile, MutationPolicy, RequestMode };