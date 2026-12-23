import { loadScript } from './loader'
import { readSource, writeSource, type SourceView } from './source'

// 「整理格式」：点了才重新缩进，脚本到这时才下载。
export async function tidy(view: SourceView, scripts: readonly string[]) {
  for (const url of scripts) await loadScript(url)
  const beautify = (window as unknown as { html_beautify?: (html: string, options: object) => string }).html_beautify
  if (!beautify) throw new Error('html_beautify is not defined')
  writeSource(view, beautify(readSource(view), { indent_size: 2, wrap_line_length: 0, preserve_newlines: true, max_preserve_newlines: 1 }))
}
