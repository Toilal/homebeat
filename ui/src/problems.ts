import type { Field, Problem, Reason } from './api/generated'

const DOMAIN = 'Ce n’est pas un nom de domaine.'

const TEXTS: Record<Field, Partial<Record<Reason, string>>> = {
  name: {
    missing: 'Donnez un nom.',
    invalid: DOMAIN,
    not_duckdns: 'Un nom DuckDNS a la forme NOM.duckdns.org.',
  },
  zone: { invalid: DOMAIN, not_in_zone: 'Le nom ne se termine pas par ce domaine.' },
  token: {
    missing: 'Donnez le jeton de ce service.',
    invalid: 'Ce n’est pas un jeton : il est vide, ou a des caractères qu’aucun jeton n’a.',
    over_https: 'Le jeton ne se change que depuis l’adresse sécurisée.',
    unknown: 'deSEC ne connaît pas ce jeton, ou ne le laisse pas lire vos domaines.',
  },
  port: {
    invalid: 'Un port va de 1 à 65535.',
    taken: 'Ce port est déjà pris sur la machine.',
    not_allowed: 'Le système garde ce port pour son administrateur.',
    same_port: 'L’autre adresse de homebeat a déjà ce port.',
  },
  public_port: { invalid: 'Un port va de 1 à 65535.' },
  password: {
    missing: 'Donnez un mot de passe : sans lui, homebeat ne s’ouvre pas à internet.',
    invalid: 'Un mot de passe a de 12 à 200 caractères.',
  },
}

/** What to say under a field. */
export const textsOf = (problems: Problem[], field: Field) =>
  problems
    .filter((problem) => problem.field === field)
    .map(({ reason }) => TEXTS[field][reason] ?? 'Cette valeur est refusée.')

/** The port typed, or one that is refused. */
export function portOf(typed: string | number) {
  const port = Number(typed)
  return Number.isInteger(port) && port > 0 && port < 65536 ? port : 0
}
