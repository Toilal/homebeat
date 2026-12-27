/** Calls `changed` at once, then each time the service tells a change or comes back. */
export function follow(changed: () => void) {
  const events = new EventSource('/api/events')
  events.onopen = changed
  events.onmessage = changed
  events.onerror = changed
  changed()
  return () => events.close()
}
