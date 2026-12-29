import type { KxedHeatmapPayload } from '#runtime/behavior/contract'

type Point = KxedHeatmapPayload['points'][number]

export const clamp = (value: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, value))

function colorForClick(palette: KxedHeatmapPayload['palette'], weight: number): [string, string] {
  const alpha = (0.25 + 0.6 * weight).toFixed(3)
  if (palette === 'red') return [`rgba(239, 68, 68, ${alpha})`, 'rgba(239, 68, 68, 0)']
  if (palette === 'cool_warm') {
    const rgb = `${Math.round(59 + 180 * weight)},${Math.round(130 - 62 * weight)},${Math.round(246 - 178 * weight)}`
    return [`rgba(${rgb},${alpha})`, `rgba(${rgb},0)`]
  }
  const rgb = weight < 0.35 ? '59, 130, 246' : weight < 0.65 ? '250, 204, 21' : '239, 68, 68'
  return [`rgba(${rgb}, ${alpha})`, `rgba(${rgb}, 0)`]
}

export function drawClicks(ctx2d: CanvasRenderingContext2D, points: Point[], palette: KxedHeatmapPayload['palette'], baseRadius: number) {
  const maxCount = points.reduce((max, p) => Math.max(max, Number(p.count) || 0), 1)
  const radiusScale = Number(baseRadius) > 0 ? Number(baseRadius) : 16
  for (const p of points) {
    const x = Number(p.x) || 0
    const y = Number(p.y) || 0
    const weight = clamp((Number(p.count) || 0) / maxCount, 0, 1)
    const radius = radiusScale * (0.75 + 1.15 * weight)
    const stops = colorForClick(palette, weight)
    const gradient = ctx2d.createRadialGradient(x, y, 0, x, y, radius)
    gradient.addColorStop(0, stops[0])
    gradient.addColorStop(1, stops[1])
    ctx2d.fillStyle = gradient
    ctx2d.beginPath()
    ctx2d.arc(x, y, radius, 0, Math.PI * 2)
    ctx2d.fill()
  }
}

export function drawReach(ctx2d: CanvasRenderingContext2D, segments: KxedHeatmapPayload['segments'], width: number, foldY: number | undefined, colors: { text: string; border: string }) {
  ctx2d.font = '600 14px ui-sans-serif, system-ui, sans-serif'
  ctx2d.textBaseline = 'middle'
  for (const segment of segments) {
    const fromY = Number(segment.fromY) || 0
    const toY = Number(segment.toY) || fromY
    const rate = clamp(Number(segment.rate) || 0, 0, 100)
    const share = rate / 100
    const bandHeight = Math.max(1, toY - fromY)
    ctx2d.fillStyle = `rgba(${Math.round(59 + 180 * share)}, ${Math.round(130 - 62 * share)}, ${Math.round(246 - 178 * share)}, 0.28)`
    ctx2d.fillRect(0, fromY, width, bandHeight)
    ctx2d.fillStyle = colors.text
    const percent = `${rate.toFixed(2)}%`
    ctx2d.fillText(segment.label ? `${segment.label} ${percent}` : percent, 12, fromY + bandHeight / 2)
  }
  if (typeof foldY === 'number' && foldY > 0) {
    ctx2d.save()
    ctx2d.strokeStyle = colors.border
    ctx2d.lineWidth = 2
    ctx2d.setLineDash([8, 6])
    ctx2d.beginPath()
    ctx2d.moveTo(0, foldY)
    ctx2d.lineTo(width, foldY)
    ctx2d.stroke()
    ctx2d.fillStyle = colors.text
    ctx2d.fillText(`Fold ${foldY}px`, Math.max(12, width - 110), Math.max(14, foldY - 12))
    ctx2d.restore()
  }
}

export function findNearestPoint(points: Point[], stageX: number, stageY: number, baseRadius: number) {
  const hitRadius = Math.max(18, (Number(baseRadius) || 16) * 1.4)
  let best: { index: number; point: Point } | null = null
  let bestDistance = hitRadius * hitRadius
  for (const [index, point] of points.entries()) {
    const dx = (Number(point.x) || 0) - stageX
    const dy = (Number(point.y) || 0) - stageY
    const distance = dx * dx + dy * dy
    if (distance <= bestDistance) {
      bestDistance = distance
      best = { index, point }
    }
  }
  return best
}
