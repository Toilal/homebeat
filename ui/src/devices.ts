import type { Category, Device } from './api/generated'

export const SECTIONS: { category: Category; title: string }[] = [
  { category: 'plug', title: 'Prises' },
  { category: 'light', title: 'Éclairages' },
  { category: 'other', title: 'Autres appareils' },
]

/** The sections that hold a device, in their order. */
export function sections(devices: Device[]) {
  return SECTIONS.map((section) => ({
    ...section,
    devices: devices
      .filter((device) => device.category === section.category)
      .sort((a, b) => a.name.localeCompare(b.name, 'fr')),
  })).filter((section) => section.devices.length > 0)
}

export function lastSeen(device: Device) {
  const date = new Date(device.last_seen * 1000)
  return date.toLocaleString('fr-FR', { dateStyle: 'medium', timeStyle: 'short' })
}
