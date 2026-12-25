//! Volet « compose du proxy Coolify » : validation stricte du compose avant envoi tel quel à Coolify.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

fn re_traefik_image() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^traefik:v3\.[0-9]+(\.[0-9]+)?$").unwrap())
}
fn re_secret() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| {
        regex::Regex::new(r"(?i)(token|secret|passw|apikey|api_key|private|credential)").unwrap()
    })
}

const BASE_PORTS: [&str; 3] = ["80:80", "443:443", "443:443/udp"];
const DOCKER_SOCKET: &str = "/var/run/docker.sock:/var/run/docker.sock:ro";
const PROXY_MOUNT: &str = "/data/coolify/proxy:/traefik";
const FORBIDDEN_KEYS: [&str; 12] = [
    "privileged",
    "cap_add",
    "pid",
    "network_mode",
    "devices",
    "security_opt",
    "user",
    "environment",
    "env_file",
    "build",
    "secrets",
    "configs",
];

/// Exceptions propres à un serveur.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProxyTarget {
    /// Sources hôte supplémentaires autorisées (lecture seule), en plus du socket Docker et de /data/coolify/proxy.
    #[serde(rename = "binds_hote", default)]
    pub host_binds: Vec<String>,
    /// Ports autorisés en plus de 80, 443 et 443/udp.
    #[serde(default)]
    pub ports: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProxyConfig {
    #[serde(default)]
    pub workflows: Vec<String>,
    #[serde(rename = "environnements", default)]
    pub environments: Vec<String>,
    /// Cibles dans l'ordre d'application (canari en premier).
    #[serde(rename = "ordre", default)]
    pub order: Vec<String>,
    #[serde(rename = "cibles", default)]
    pub targets: BTreeMap<String, ProxyTarget>,
    /// Attente maximale du retour à « running » après redémarrage.
    #[serde(rename = "delai", default)]
    pub timeout_secs: u64,
    /// Durée pendant laquelle « running » doit se maintenir.
    #[serde(rename = "stabilite", default)]
    pub stability_secs: u64,
}

#[derive(Deserialize, Default)]
struct DocNetwork {
    #[serde(default)]
    external: bool,
}

#[derive(Deserialize, Default)]
struct DocService {
    #[serde(default)]
    container_name: String,
    #[serde(default)]
    image: String,
    #[serde(default)]
    networks: Vec<String>,
    #[serde(default)]
    ports: Vec<String>,
    #[serde(default)]
    volumes: Vec<String>,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    labels: Vec<String>,
}

#[derive(Deserialize, Default)]
struct Doc {
    #[serde(default)]
    name: String,
    #[serde(default)]
    networks: BTreeMap<String, DocNetwork>,
    #[serde(default)]
    services: BTreeMap<String, DocService>,
}

impl ProxyConfig {
    pub(crate) fn validate(&mut self, targets: &[String]) -> Result<(), String> {
        let mut e: Vec<String> = vec![];
        if self.workflows.is_empty() || self.environments.is_empty() {
            e.push("proxy : workflows et environnements obligatoires".into());
        }
        if self.order.is_empty() {
            e.push("proxy.ordre obligatoire".into());
        }
        for n in &self.order {
            if !targets.contains(n) {
                e.push(format!("proxy.ordre : cible inconnue {n}"));
            }
            if !self.targets.contains_key(n) {
                e.push(format!("proxy.cibles : {n} absente"));
            }
        }
        for (n, c) in &self.targets {
            if !self.order.contains(n) {
                e.push(format!("proxy.cibles : {n} absente de l'ordre"));
            }
            for h in &c.host_binds {
                if !h.starts_with('/')
                    || h.contains("..")
                    || h.starts_with("/var/run")
                    || h.starts_with("/etc")
                {
                    e.push(format!("proxy.cibles.{n} : source hôte refusée {h}"));
                }
            }
        }
        if self.timeout_secs == 0 {
            self.timeout_secs = 120;
        }
        if self.stability_secs == 0 {
            self.stability_secs = 15;
        }
        if !(30..=600).contains(&self.timeout_secs) || !(5..=120).contains(&self.stability_secs) {
            e.push("proxy : delai 30 à 600, stabilite 5 à 120".into());
        }
        if e.is_empty() {
            Ok(())
        } else {
            Err(e.join(" ; "))
        }
    }

    /// Contrôle un compose de proxy pour une cible. Le texte exact est ensuite envoyé tel quel à Coolify.
    pub fn validate_compose(&self, target: &str, compose: &str) -> Result<(), String> {
        let pc = self
            .targets
            .get(target)
            .ok_or_else(|| format!("cible de proxy inconnue : {target}"))?;
        let doc: Doc =
            serde_yaml::from_str(compose).map_err(|e| format!("compose invalide : {e}"))?;
        // clés interdites au premier niveau d'un service, repérées sur le texte structuré
        if let Ok(raw) = serde_yaml::from_str::<serde_yaml::Value>(compose) {
            if let Some(svcs) = raw.get("services").and_then(|s| s.as_mapping()) {
                for (name, v) in svcs {
                    if let Some(m) = v.as_mapping() {
                        for k in FORBIDDEN_KEYS {
                            if m.contains_key(k) {
                                return Err(format!(
                                    "service {} : clé {k:?} interdite",
                                    name.as_str().unwrap_or("?")
                                ));
                            }
                        }
                    }
                }
            }
        }
        if doc.name != "coolify-proxy" {
            return Err("name: coolify-proxy attendu".into());
        }
        if !doc.networks.get("coolify").is_some_and(|n| n.external) {
            return Err("réseau externe « coolify » attendu".into());
        }
        if doc.services.len() != 1 {
            return Err("un seul service « traefik » attendu".into());
        }
        let s = doc
            .services
            .get("traefik")
            .ok_or("service « traefik » absent")?;
        if s.container_name != "coolify-proxy" {
            return Err("container_name: coolify-proxy attendu".into());
        }
        if !re_traefik_image().is_match(&s.image) {
            return Err(format!(
                "image {:?} : traefik:v3.<mineur> exact attendu (pas de latest)",
                s.image
            ));
        }
        if s.networks != ["coolify"] {
            return Err("le service doit être sur le seul réseau coolify".into());
        }
        let allowed: BTreeSet<&str> = BASE_PORTS
            .iter()
            .copied()
            .chain(pc.ports.iter().map(String::as_str))
            .collect();
        for p in &s.ports {
            if !allowed.contains(p.as_str()) {
                return Err(format!("port {p:?} non autorisé pour la cible {target}"));
            }
        }
        let hosts: BTreeSet<&str> = pc.host_binds.iter().map(String::as_str).collect();
        let (mut socket, mut proxy) = (false, false);
        for v in &s.volumes {
            let norm = v.replacen("/data/coolify/proxy/:", "/data/coolify/proxy:", 1);
            if v == DOCKER_SOCKET {
                socket = true;
            } else if norm == PROXY_MOUNT {
                proxy = true;
            } else {
                let parts: Vec<&str> = v.split(':').collect();
                if parts.len() != 3 || parts[2] != "ro" || !hosts.contains(parts[0]) {
                    return Err(format!("volume {v:?} non autorisé pour la cible {target} (lecture seule et source déclarée dans binds_hote)"));
                }
            }
        }
        if !socket || !proxy {
            return Err("volumes obligatoires : le socket Docker en lecture seule et /data/coolify/proxy:/traefik".into());
        }
        let cmd = s.command.join("\n");
        for required in [
            "--providers.file.directory=/traefik/dynamic/",
            "--providers.file.watch=true",
            "--entrypoints.http.address=:80",
            "--entrypoints.https.address=:443",
            "--certificatesresolvers.letsencrypt.acme.storage=/traefik/acme.json",
            "--api.insecure=false",
            "--ping=true",
        ] {
            if !cmd.contains(required) {
                return Err(format!("option obligatoire absente : {required}"));
            }
        }
        if let Some(o) = s.command.iter().find(|o| o.contains("api.insecure=true")) {
            return Err(format!("option interdite : {o}"));
        }
        for l in &s.labels {
            if l.starts_with("traefik.") && l != "traefik.enable=false" {
                return Err(format!(
                    "label {l:?} refusé (le proxy ne se publie pas lui-même)"
                ));
            }
        }
        for l in ["coolify.managed=true", "coolify.proxy=true"] {
            if !s.labels.iter().any(|x| x == l) {
                return Err(format!("label obligatoire absent : {l}"));
            }
        }
        if re_secret().is_match(compose) {
            return Err("motif de secret détecté (jeton, mot de passe…) : à fournir par variable Coolify, jamais dans le compose".into());
        }
        Ok(())
    }

    /// Cibles demandées dans l'ordre de la configuration (canari d'abord).
    pub fn ordered(&self, requested: &[String]) -> Vec<String> {
        self.order
            .iter()
            .filter(|n| requested.contains(n))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
pub(crate) const TEST_PROXY_COMPOSE: &str = "name: coolify-proxy
networks:
  coolify:
    external: true
services:
  traefik:
    container_name: coolify-proxy
    image: traefik:v3.6
    restart: unless-stopped
    networks:
      - coolify
    ports:
      - 80:80
      - 443:443
      - 443:443/udp
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock:ro
      - /data/coolify/proxy/:/traefik
    command:
      - --providers.file.directory=/traefik/dynamic/
      - --providers.file.watch=true
      - --entrypoints.http.address=:80
      - --entrypoints.https.address=:443
      - --certificatesresolvers.letsencrypt.acme.storage=/traefik/acme.json
      - --api.insecure=false
      - --ping=true
    labels:
      - traefik.enable=false
      - coolify.managed=true
      - coolify.proxy=true
";

#[cfg(test)]
mod tests {
    use super::super::config::{TraefikConfig, TEST_CONFIG};
    use super::*;

    fn proxy() -> ProxyConfig {
        TraefikConfig::parse(TEST_CONFIG).unwrap().proxy.unwrap()
    }

    fn mutated(from: &str, to: &str) -> String {
        assert!(TEST_PROXY_COMPOSE.contains(from), "{from}");
        TEST_PROXY_COMPOSE.replacen(from, to, 1)
    }

    #[test]
    fn the_reference_compose_is_valid() {
        assert_eq!(
            proxy().validate_compose("data2", TEST_PROXY_COMPOSE),
            Ok(())
        );
        assert!(proxy()
            .validate_compose("inconnue", TEST_PROXY_COMPOSE)
            .unwrap_err()
            .contains("inconnue"));
    }

    #[test]
    fn dangerous_or_unexpected_changes_are_refused() {
        let cases = [
            (
                "    restart: unless-stopped\n",
                "    restart: unless-stopped\n    privileged: true\n",
                "interdite",
            ),
            (
                "    restart: unless-stopped\n",
                "    restart: unless-stopped\n    environment:\n      A: b\n",
                "interdite",
            ),
            ("image: traefik:v3.6", "image: traefik:latest", "traefik:v3"),
            ("image: traefik:v3.6", "image: traefik:v2.11", "traefik:v3"),
            (
                "      - 443:443/udp\n",
                "      - 443:443/udp\n      - 8080:8080\n",
                "non autorisé",
            ),
            (
                "      - /var/run/docker.sock:/var/run/docker.sock:ro\n",
                "      - /var/run/docker.sock:/var/run/docker.sock\n",
                "volume",
            ),
            (
                "      - /data/coolify/proxy/:/traefik\n",
                "      - /data/coolify/proxy/:/traefik\n      - /etc:/hote:ro\n",
                "volume",
            ),
            (
                "      - --api.insecure=false\n",
                "      - --api.insecure=true\n      - --api.insecure=false\n",
                "interdite",
            ),
            ("      - --ping=true\n", "", "obligatoire"),
            (
                "      - traefik.enable=false\n",
                "      - traefik.http.routers.x.rule=Host(`a`)\n",
                "refusé",
            ),
            ("      - coolify.proxy=true\n", "", "label obligatoire"),
            ("name: coolify-proxy", "name: autre", "name"),
            (
                "      - coolify\n    ports",
                "      - coolify\n      - autre\n    ports",
                "réseau",
            ),
            (
                "      - --ping=true\n",
                "      - --ping=true\n      - --acme.token=abc\n",
                "secret",
            ),
        ];
        for (from, to, expected) in cases {
            let e = proxy()
                .validate_compose("data2", &mutated(from, to))
                .unwrap_err();
            assert!(e.contains(expected), "{expected:?} attendu dans {e}");
        }
    }

    #[test]
    fn target_exceptions_allow_extra_ports_and_read_only_binds() {
        let with_port = mutated(
            "      - 443:443/udp\n",
            "      - 443:443/udp\n      - 8080:8080\n",
        );
        assert!(proxy().validate_compose("project", &with_port).is_ok());
        let mut p = proxy();
        p.targets.get_mut("data2").unwrap().host_binds = vec!["/srv/certs".into()];
        assert!(p
            .validate_compose(
                "data2",
                &mutated(
                    "      - /data/coolify/proxy/:/traefik\n",
                    "      - /data/coolify/proxy/:/traefik\n      - /srv/certs:/certs:ro\n"
                )
            )
            .is_ok());
        assert!(p
            .validate_compose(
                "data2",
                &mutated(
                    "      - /data/coolify/proxy/:/traefik\n",
                    "      - /data/coolify/proxy/:/traefik\n      - /srv/certs:/certs\n"
                )
            )
            .is_err());
    }

    #[test]
    fn the_order_follows_the_configuration_with_the_canary_first() {
        assert_eq!(
            proxy().ordered(&["data2".into(), "project".into()]),
            ["project", "data2"]
        );
        assert_eq!(proxy().ordered(&["data2".into()]), ["data2"]);
    }
}
