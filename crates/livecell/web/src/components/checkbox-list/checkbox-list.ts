import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

export interface CheckboxBulkOptions {
  field: string
  values: string[]
  selectAllLabel: string
  deselectAllLabel: string
}

interface CheckboxBulkState {
  allSelected(): boolean
  label(): string
  toggle(): void
}

// CheckboxList 全选/取消全选控制器，避免在模板里写 Alpine CSP 不支持的 IIFE 与箭头函数。
export function checkboxBulk(options: CheckboxBulkOptions): Component<CheckboxBulkState> {
  const current = (host: AlpineMagics): string[] => {
    const raw = host.$get?.(options.field)
    return Array.isArray(raw) ? raw.map(String) : []
  }
  return {
    allSelected() {
      const cur = current(this)
      return options.values.length > 0 && options.values.every((value) => cur.includes(value))
    },
    label() {
      return this.allSelected() ? options.deselectAllLabel : options.selectAllLabel
    },
    toggle() {
      const cur = current(this)
      const all = options.values.length > 0 && options.values.every((value) => cur.includes(value))
      const next = all ? cur.filter((value) => !options.values.includes(value)) : Array.from(new Set([...cur, ...options.values]))
      this.$set?.(options.field, next)
    },
  }
}
