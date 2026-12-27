export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly body: string,
  ) {
    super(`HTTP ${status}`)
  }
}

/** In ms: away from home, a request can stay without an end. */
const PATIENCE = 5000

/** Every call of the generated client goes through here: any status but 2xx throws. */
export async function request<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, { ...init, signal: AbortSignal.timeout(PATIENCE) })
  const body = await response.text()
  if (!response.ok) throw new ApiError(response.status, body)
  return (body ? JSON.parse(body) : undefined) as T
}
