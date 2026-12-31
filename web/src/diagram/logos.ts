/**
 * Correspondances nom de stack ou de conteneur → nom d'icône selfh.st (les icônes sont chargées depuis le CDN, voir components/AppLogo.tsx).
 * Sert quand le nom du dossier ou du conteneur diffère du nom de l'icône (`paperless` → `paperless-ngx`).
 */

/** Nom exact → nom d'icône. */
const ALIAS: Record<string, string> = {
  postgres: "postgresql",
  valkey: "redis",
  paperless: "paperless-ngx", webserver: "paperless-ngx",
  pelican: "pelican-panel",
  "healthcheck-io": "healthchecks",
  "informaniak-discord-bot": "discord",
  "deploy-gateway": "github",
};

/** Préfixes ou fragments significatifs (`tailscale-keycloak`, `immich-server`, `healthchecks-web-auth`…). */
const PATTERNS: [RegExp, string][] = [
  [/^tailscale/, "tailscale"],
  [/^immich/, "immich"],
  [/^garage/, "garage"],
  [/^zerobyte/, "zerobyte"],
  [/^headscale/, "headscale"],
  [/dozzle/, "dozzle"],
  [/healthcheck/, "healthchecks"],
  [/discord/, "discord"],
];

/** Noms d'icône à essayer pour un nom de stack ou de conteneur : correspondance connue d'abord, puis le nom lui-même. */
export function iconNamesFor(name: string): string[] {
  const n = name.toLowerCase().split("/").pop() ?? "";
  const known = ALIAS[n] ?? PATTERNS.find(([re]) => re.test(n))?.[1];
  return known ? [known, n] : [n];
}
