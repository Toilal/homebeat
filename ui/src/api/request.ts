export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly body: string,
  ) {
    super(`HTTP ${status}`)
  }
}

/** How long to wait for a read, in ms: away from home, it can stay without an end. */
const PATIENCE = 5000

/** Every call of the generated client goes through here: any status but 2xx throws. */
export async function request<T>(url: string, init?: RequestInit): Promise<T> {
  // homebeat finishes a change it was asked, even when nobody waits for its answer.
  const reads = (init?.method ?? 'GET') === 'GET'
  const signal = reads ? AbortSignal.timeout(PATIENCE) : init?.signal
  const response = await fetch(url, { ...init, signal })
  const body = await response.text()
  if (!response.ok) throw new ApiError(response.status, body)
  return (body ? JSON.parse(body) : undefined) as T
}
