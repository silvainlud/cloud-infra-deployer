/** Logos embarqués (sous-ensemble de dashboard-icons, voir logos/README.md), résolus par nom de stack ou de conteneur. */
const files = import.meta.glob("./logos/*.{svg,png}", { eager: true, query: "?url", import: "default" }) as Record<string, string>;
const byKey: Record<string, string> = Object.fromEntries(
  Object.entries(files).map(([path, url]) => [path.replace(/^.*\//, "").replace(/\.\w+$/, ""), url]),
);

/** Nom exact → clé du logo. */
const ALIAS: Record<string, string> = {
  postgres: "postgresql", postgresql: "postgresql",
  redis: "redis", valkey: "redis",
  paperless: "paperless-ngx", webserver: "paperless-ngx",
  pelican: "pelican-panel",
  "healthcheck-io": "healthchecks",
  "informaniak-discord-bot": "discord",
  "deploy-gateway": "github",
  github: "github",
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

export function logoFor(name: string): string | undefined {
  const n = name.toLowerCase().split("/").pop() ?? "";
  if (byKey[n]) return byKey[n];
  const alias = ALIAS[n];
  if (alias && byKey[alias]) return byKey[alias];
  for (const [re, key] of PATTERNS) if (re.test(n) && byKey[key]) return byKey[key];
  return undefined;
}
