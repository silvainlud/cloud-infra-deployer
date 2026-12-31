//! `verification-coherence` : domaines Coolify restreints au VPN déclarés dans le DNS Headscale (spec SPEC-DOMAINES-COOLIFY.md §5).

use async_trait::async_trait;
use deployer_application::deploy::fakes::MemRuns;
use deployer_application::{
    AppError, ConsistencyPipeline, CoolifyReader, InfraRepo, PipelineRegistry, RunService,
    SystemClock,
};
use deployer_domain::domaines::*;
use deployer_domain::{
    Catalog, CoolifyInventory, CoolifyKind, CoolifyLinkEntry, Finding, NetworkDiagram, Node, Run,
    Severity, Trigger,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

struct Repo {
    headscale: Headscale,
}
#[async_trait]
impl InfraRepo for Repo {
    async fn catalog(&self) -> Result<Catalog, AppError> {
        let mut c = Catalog::default();
        c.nodes.insert(
            "data2/dozzle".into(),
            Node {
                path: "data2/dozzle".into(),
                server: "data2".into(),
                has_compose: true,
                own_services: ["tailscale-dozzle".to_string()].into(),
                all_services: ["tailscale-dozzle".to_string()].into(),
                link: Some(CoolifyLinkEntry {
                    coolify: "data2".into(),
                    server: "data2".into(),
                    uuid: "u1".into(),
                    kind: "service".into(),
                    name: "dozzle".into(),
                }),
            },
        );
        Ok(c)
    }
    async fn diagram(&self) -> Result<NetworkDiagram, AppError> {
        Ok(NetworkDiagram::from_yaml("serveurs: {data2: d}\nflux: []\n").unwrap())
    }
    async fn routage_compose(&self) -> Result<Vec<RoutageCompose>, AppError> {
        Ok(vec![lire_routage_compose(
            "data2/dozzle",
            "src/data2/dozzle/compose.yaml",
            "services:\n  tailscale-dozzle:\n    labels:\n      - coolify.traefik.middlewares=private-app@file\n",
        )])
    }
    async fn headscale(&self) -> Headscale {
        self.headscale.clone()
    }
}

struct Coolify;
#[async_trait]
impl CoolifyReader for Coolify {
    async fn inventory(&self, _: &[String]) -> CoolifyInventory {
        CoolifyInventory::default()
    }
    async fn domaines(&self, _: &[String]) -> InventaireDomaines {
        InventaireDomaines {
            ressources: vec![RessourceDomaines {
                team: "data2".into(),
                uuid: "u1".into(),
                name: "dozzle".into(),
                kind: CoolifyKind::Service,
                lecture: Lecture::Complete,
                domaines: vec![DomaineCoolify {
                    service: Some("tailscale-dozzle".into()),
                    exposition: lire_exposition("https://dozzle.silvain.eu:8080").unwrap(),
                }],
            }],
            equipes_indisponibles: BTreeMap::new(),
            lu_a: "2026-12-31T10:00:00Z".into(),
        }
    }
}

async fn lancer(headscale: Headscale) -> Vec<Finding> {
    let runs = RunService::new(
        PipelineRegistry::default().with(Arc::new(ConsistencyPipeline {
            repo: Arc::new(Repo { headscale }),
            coolify: Arc::new(Coolify),
        })),
        Arc::new(MemRuns::default()),
        Arc::new(SystemClock),
    );
    let id = runs
        .submit(
            "verification-coherence",
            Trigger {
                kind: "manual".into(),
                actor: "ludwig".into(),
            },
            serde_json::Value::Null,
        )
        .await
        .unwrap();
    let run: Run = runs
        .wait_finished(&id, Duration::from_secs(30))
        .await
        .unwrap();
    run.report.expect("rapport").findings
}

#[tokio::test]
async fn a_vpn_domain_declared_in_headscale_is_conform() {
    let hs = lire_headscale(Some("domaines:\n  data2:\n    - Dozzle.Silvain.eu.\n"));
    let f = lancer(hs).await;
    assert!(!f.iter().any(|x| x.code.starts_with("vpn-dns")), "{f:?}");
}

#[tokio::test]
async fn a_vpn_domain_missing_from_a_valid_list_is_an_error_on_the_stack() {
    let f = lancer(lire_headscale(Some(
        "domaines:\n  data2:\n    - autre.silvain.eu\n",
    )))
    .await;
    let e = f
        .iter()
        .find(|x| x.code == "vpn-dns-headscale-manquant")
        .expect("erreur");
    assert_eq!(
        (e.severity, e.subject.as_str()),
        (Severity::Error, "data2/dozzle")
    );
    assert!(e.message.contains("dozzle.silvain.eu") && e.message.contains(FICHIER_HEADSCALE));
}

#[tokio::test]
async fn an_unreadable_dns_file_is_unverifiable_never_conform_nor_an_error() {
    let f = lancer(lire_headscale(None)).await;
    assert!(f.iter().any(|x| x.code == "vpn-dns-non-verifiable"));
    assert!(!f.iter().any(|x| x.code == "vpn-dns-headscale-manquant"));
}
