import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, test } from 'vitest'
import { axisMax, Chart, segments } from './chart'

afterEach(cleanup)

const T0 = Date.parse('2026-12-26T18:00:00Z')
const times = [0, 1, 2, 3].map((i) => T0 + i * 10_000)
const format = (v: number) => `${v} u`

test('a null breaks the line into runs', () => {
  expect(segments([1, 2, null, null, 3, null, 4, 5])).toEqual([[0, 1], [4], [6, 7]])
  expect(segments([null, null])).toEqual([])
})

test('the axis reaches the highest value or the limit, never less than asked', () => {
  const lines = [{ label: 'a', color: '--series-1', values: [1, 90, null] }]
  expect(axisMax(100, lines)).toBe(100)
  expect(axisMax(50, lines)).toBe(90)
  expect(axisMax(50, lines, { label: 'limit', value: 120 })).toBe(120)
})

test('lines are drawn per run, with ticks from zero to the top', () => {
  const lines = [{ label: 'Games', color: '--series-2', values: [null, 10, 20, null] }, { label: 'PC', color: '--series-3', dashed: true, values: [5, 5, 5, 5] }]
  const { container } = render(<Chart title="Memory" times={times} lines={lines} max={40} format={format} limit={{ label: 'Limit 30 u', value: 30 }} />)
  expect(container.querySelectorAll('polyline.series')).toHaveLength(2)
  expect(Array.from(container.querySelectorAll('text.tick'), (t) => t.textContent)).toEqual(expect.arrayContaining(['0 u', '10 u', '20 u', '30 u', '40 u']))
  expect(screen.getAllByText('Limit 30 u').length).toBeGreaterThan(0)
  // y of 0 is below y of 40 in the picture.
  const ys = Array.from(container.querySelectorAll('line.grid'), (l) => Number(l.getAttribute('y1')))
  expect(ys[0]).toBeGreaterThan(ys[ys.length - 1] ?? 0)
})

test('a lone point is a dot and unknown values are told in words', () => {
  const lines = [{ label: 'Games', color: '--series-2', values: [null, null, null, 7] }]
  const { container } = render(<Chart title="Memory" times={times} lines={lines} max={10} format={format} />)
  expect(container.querySelectorAll('polyline.series')).toHaveLength(0)
  expect(container.querySelectorAll('circle')).toHaveLength(1)
  fireEvent.focus(screen.getByRole('group'))
  fireEvent.keyDown(screen.getByRole('group'), { key: 'Home' })
  expect(screen.getByText(/Games unknown/)).toBeDefined()
})

test('the arrow keys move the readout through the points', () => {
  const lines = [{ label: 'CPU', color: '--series-1', values: [1, 2, 3, 4] }]
  render(<Chart title="CPU" times={times} lines={lines} max={10} format={format} />)
  expect(screen.getByText(/^Latest .*CPU 4 u\.$/)).toBeDefined()
  const chart = screen.getByRole('group')
  fireEvent.keyDown(chart, { key: 'ArrowLeft' })
  expect(screen.getByText(/^At .*CPU 3 u\.$/)).toBeDefined()
  fireEvent.keyDown(chart, { key: 'Home' })
  fireEvent.keyDown(chart, { key: 'ArrowLeft' })
  expect(screen.getByText(/^At .*CPU 1 u\.$/)).toBeDefined()
  fireEvent.blur(chart)
  expect(screen.getByText(/^Latest/)).toBeDefined()
})

test('without points it says data is being collected', () => {
  render(<Chart title="CPU" times={[]} lines={[{ label: 'CPU', color: '--series-1', values: [] }]} max={100} format={format} />)
  expect(screen.getByText(/Collecting data… the first point comes 10 seconds after Sanctuary starts/)).toBeDefined()
  expect(screen.queryByRole('group', { name: /over time/ })).toBeNull()
})
