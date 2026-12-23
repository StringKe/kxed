import { loadScript } from './loader'
import { readSource, writeSource } from './source'
import type { Surface } from './surface'

// 「整理格式」：点了才重新缩进，脚本到这时才下载。
export async function tidy(surface: Surface) {
  for (const url of surface.jodit.o.beautifyHTMLCDNUrlsJS) await loadScript(url)
  // 下载期间可能已经离开代码框、锁定字段或重建了编辑器。
  const view = surface.mode === 'html' && !surface.jodit.isInDestruct && !surface.jodit.o.readonly ? surface.source() : null
  if (!view) return
  const beautify = (window as unknown as { html_beautify?: (html: string, options: object) => string }).html_beautify
  if (!beautify) throw new Error('html_beautify is not defined')
  surface.rewritten()
  writeSource(view, beautify(readSource(view), { indent_size: 2, wrap_line_length: 0, preserve_newlines: true, max_preserve_newlines: 1 }))
}
