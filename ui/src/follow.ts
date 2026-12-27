const RETRY_AFTER = 2000

/** Calls `changed` at once, then each time the service tells a change or comes back. */
export function follow(changed: () => void) {
  let events: EventSource
  let retry: ReturnType<typeof setTimeout> | undefined

  function connect() {
    events = new EventSource('/api/events')
    events.onopen = changed
    events.onmessage = changed
    events.onerror = () => {
      changed()
      // The browser connects again by itself, unless something else answers for the service.
      if (events.readyState === EventSource.CLOSED) retry = setTimeout(connect, RETRY_AFTER)
    }
  }

  connect()
  changed()
  return () => {
    clearTimeout(retry)
    events.close()
  }
}
