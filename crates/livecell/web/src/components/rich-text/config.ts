// 服务端渲染字段时写在根元素 data-kxed-richtext 上的配置。任何一项变化都会重建编辑器。
export interface RichTextConfig {
  target: string
  preset: 'preserve' | 'jodit'
  // 应用级与字段级合并后的 Jodit 原生选项。
  options: Record<string, unknown>
  // null 用 Jodit 自己的工具栏，空数组不要工具栏。
  tools: string[] | null
  contentCss: string
  lang: string
  dir: string
  // Jodit 界面语言，如 zh_cn。
  language: string
  maxBytes: number
  imageUrl?: string
  accept?: string
  imageMaxBytes?: number
  importImages: boolean
  linkTargets?: LinkTargets
  edition: Edition
  assets: { ace: string[]; beautify: string[] }
  text: Text
}

export interface LinkTargets {
  label: string
  attribute: string
  options: [value: string, label: string][]
}

export interface EditorSource {
  script: string
  style?: string
}

export interface Edition extends EditorSource {
  kind: 'free' | 'pro' | 'cloud'
  license?: string
  timeoutMs?: number
  fallback?: EditorSource | null
}

export const TEXT_KEYS = [
  'richMode',
  'htmlMode',
  'tidy',
  'phoneWidth',
  'desktopWidth',
  'images',
  'imageAlt',
  'line',
  'imageReady',
  'imagePending',
  'imageUploading',
  'imageImporting',
  'imageFailed',
  'retry',
  'replace',
  'remove',
  'removeLink',
  'uploadFailed',
  'importFailed',
  'tooLarge',
  'unsupported',
  'badImageKey',
  'unfinishedImages',
  'tooLong',
  'characters',
  'cloudFailed',
  'loadFailed',
  'sourceKeys',
] as const

export type Text = Record<(typeof TEXT_KEYS)[number], string>

export const fill = (template: string, values: Record<string, string | number>) => template.replace(/\{(\w+)\}/g, (match, key) => String(values[key] ?? match))
