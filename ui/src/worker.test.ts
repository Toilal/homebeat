import { afterEach, expect, test, vi } from 'vitest'

import { startWorker } from './worker'

afterEach(() => vi.unstubAllGlobals())

test('the worker is started', async () => {
  const register = vi.fn(async () => {})
  vi.stubGlobal('navigator', { serviceWorker: { register } })
  await startWorker()
  expect(register).toHaveBeenCalledWith('/sw.js')
})

test('without workers, as over http, or when one is refused, nothing fails', async () => {
  vi.stubGlobal('navigator', {})
  await startWorker()
  const register = async () => {
    throw new DOMException('certificate', 'SecurityError')
  }
  vi.stubGlobal('navigator', { serviceWorker: { register } })
  await startWorker()
})
