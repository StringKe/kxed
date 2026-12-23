// 存储里本站图片写成 media:<key>，编辑器里是真实地址。两个方向都只做字符串替换，没改过的内容逐字节不变。
export const KEY = /^[A-Za-z0-9._/-]+$/

export interface Media {
  url: (key: string) => string
  toDisplay: (stored: string) => string
  toStored: (display: string) => string
  local: (url: string) => boolean
}

const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

export function media(template = ''): Media {
  const [prefix, suffix = ''] = template.split('{token}')
  const usable = template.includes('{token}') && prefix !== ''
  const url = (key: string) => (usable ? prefix + key + suffix : 'media:' + key)
  const forms = usable ? [...new Set([prefix + '\0' + suffix, prefix.replaceAll('&', '&amp;') + '\0' + suffix.replaceAll('&', '&amp;')])] : []
  // 地址前面不能紧挨着地址字符，否则外站链接路径里的同名片段也会被替换。
  const patterns = forms.map((form) => {
    const [head, tail] = form.split('\0')
    return new RegExp(`(?<![\\w./%-])${escapeRegExp(head)}([A-Za-z0-9._/-]+?)${tail ? escapeRegExp(tail) : '(?![A-Za-z0-9._/-])'}`, 'g')
  })
  return {
    url,
    toDisplay: (stored) => (usable ? stored.replace(/(?<![\w-])media:([A-Za-z0-9._/-]+)/g, (_, key: string) => url(key)) : stored),
    toStored: (display) => patterns.reduce((text, pattern) => text.replace(pattern, 'media:$1'), display),
    local: (address) => address.startsWith('media:') || (usable && address.startsWith(prefix)),
  }
}
