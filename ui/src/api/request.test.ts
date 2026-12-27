import { afterEach, expect, test, vi } from 'vitest'

import { request } from './request'

afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.useRealTimers()
})

function answer(body: string | null, status: number) {
  vi.stubGlobal('fetch', async () => new Response(body, { status }))
}

test('gives the parsed body', async () => {
  answer('{"on":true}', 200)
  expect(await request('/api/x')).toEqual({ on: true })
})

test('accepts an empty answer', async () => {
  answer(null, 204)
  expect(await request('/api/x')).toBeUndefined()
})

test.each([404, 500])('throws on a %i', async (status) => {
  answer('broken', status)
  await expect(request('/api/x')).rejects.toMatchObject({ status, body: 'broken' })
})

/** A service that takes `delay` ms, or until the request is given up. */
function slowAnswer(delay: number) {
  vi.useFakeTimers()
  vi.spyOn(AbortSignal, 'timeout').mockImplementation((patience) => {
    const stop = new AbortController()
    setTimeout(() => stop.abort(new DOMException('late', 'TimeoutError')), patience)
    return stop.signal
  })
  vi.stubGlobal('fetch', (_url: string, { signal }: RequestInit) =>
    new Promise((resolve, reject) => {
      setTimeout(() => resolve(new Response('1')), delay)
      signal?.addEventListener('abort', () => reject(signal.reason))
    }),
  )
}

test.each([
  [undefined, 4000, 'answered'],
  ['GET', 4000, 'answered'],
  [undefined, 60_000, 'TimeoutError'],
  ['GET', 60_000, 'TimeoutError'],
  ['POST', 60_000, 'answered'],
  ['DELETE', 60_000, 'answered'],
])('%s, when the service takes %i ms: %s', async (method, delay, outcome) => {
  slowAnswer(delay)
  const result = request('/api/x', { method }).then(
    () => 'answered',
    (error: Error) => error.name,
  )
  await vi.advanceTimersByTimeAsync(60_000)
  expect(await result).toBe(outcome)
})
