/** The API counts in seconds since 1970. */
export function dateTime(seconds: number) {
  const date = new Date(seconds * 1000)
  return date.toLocaleString('fr-FR', { dateStyle: 'medium', timeStyle: 'short' })
}
