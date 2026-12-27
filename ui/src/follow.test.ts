import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { follow } from './follow'

class Events {
  static opened: Events[] = []
  static CLOSED = 2
  readyState = 1
  onopen = () => {}
  onmessage = () => {}
  onerror = () => {}
  constructor() {
    Events.opened.push(this)
  }
  close() {
    this.readyState = Events.CLOSED
  }
  fail(readyState: number) {
    this.readyState = readyState
    this.onerror()
  }
}

beforeEach(() => {
  Events.opened = []
  vi.useFakeTimers()
  vi.stubGlobal('EventSource', Events)
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('connects again when the browser gives up', () => {
  const changed = vi.fn()
  follow(changed)
  Events.opened[0]!.fail(Events.CLOSED)
  vi.runAllTimers()
  expect(Events.opened).toHaveLength(2)
  changed.mockClear()
  Events.opened[1]!.onmessage()
  expect(changed).toHaveBeenCalledOnce()
})

test('leaves the browser connect again when it does', () => {
  follow(() => {})
  Events.opened[0]!.fail(0)
  vi.runAllTimers()
  expect(Events.opened).toHaveLength(1)
})

test('stops for good', () => {
  const stop = follow(() => {})
  Events.opened[0]!.fail(Events.CLOSED)
  stop()
  vi.runAllTimers()
  expect(Events.opened).toHaveLength(1)
})
