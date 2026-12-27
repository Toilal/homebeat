/** Numbers the calls: what it returns tells whether a later one has started since. */
export function latest() {
  let last = 0
  return () => {
    const mine = ++last
    return () => mine === last
  }
}
