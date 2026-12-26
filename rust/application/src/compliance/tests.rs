use super::*;
use crate::confirmations::fakes::{FakeConfigSource, FakePullRequests, MemDraftStore};
use crate::confirmations::{ConfirmationService, ProposeError};
use crate::{AppError, CoolifyReader, InfraRepo, SystemClock};
use async_trait::async_trait;
use deployer_domain::coolify_link::{LinkFile, Named, Observed, ObservedInventory};
use deployer_domain::{Catalog, CoolifyInventory, CoolifyKind, NetworkDiagram, Node};
use std::sync::{Arc, Mutex};

struct Repo {
    files: Mutex<Vec<LinkFile>>,
}
#[async_trait]
impl InfraRepo for Repo {
    async fn catalog(&self) -> Result<Catalog, AppError> {
        let mut c = Catalog::default();
        for p in ["project/deployer/ui", "project/hub"] {
            c.nodes.insert(
                p.into(),
                Node {
                    path: p.into(),
                    server: "project".into(),
                    has_compose: true,
                    own_services: Default::default(),
                    all_services: Default::default(),
                    link: None,
                },
            );
        }
        Ok(c)
    }
    async fn diagram(&self) -> Result<NetworkDiagram, AppError> {
        unreachable!()
    }
    async fn link_files(&self) -> Result<Vec<LinkFile>, AppError> {
        Ok(self.files.lock().unwrap().clone())
    }
}
struct Coolify;
#[async_trait]
impl CoolifyReader for Coolify {
    async fn inventory(&self, _: &[String]) -> CoolifyInventory {
        CoolifyInventory::default()
    }
    async fn observed(&self, _: &[String]) -> ObservedInventory {
        let o = |uuid: &str, name: &str, base: &str, loc: &str| Observed {
            team: "projet".into(),
            uuid: uuid.into(),
            name: name.into(),
            kind: CoolifyKind::Application,
            base_directory: Some(base.into()),
            compose_location: Some(loc.into()),
            server: None,
            project: Some(Named {
                nom: "Deployer".into(),
                uuid: "proj-uuid-0001".into(),
            }),
            environment: Some(Named {
                nom: "production".into(),
                uuid: "env-uuid-00001".into(),
            }),
        };
        ObservedInventory {
            resources: vec![
                o(
                    "uuid-ui-00001",
                    "deployer-ui",
                    "/src/project/deployer",
                    "/ui/compose.yaml",
                ),
                o("uuid-hub-0001", "hub", "/src/project/hub", "/compose.yaml"),
            ],
            unreachable: Default::default(),
        }
    }
}
#[derive(Default)]
struct MemLinkDrafts(Mutex<Vec<LinkDraft>>);
impl LinkDraftStore for MemLinkDrafts {
    fn list(&self) -> Result<Vec<LinkDraft>, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn put(&self, d: &LinkDraft) -> Result<(), AppError> {
        let mut g = self.0.lock().unwrap();
        g.retain(|x| x.fichier != d.fichier);
        g.push(d.clone());
        Ok(())
    }
    fn remove(&self, f: &str) -> Result<(), AppError> {
        self.0.lock().unwrap().retain(|x| x.fichier != f);
        Ok(())
    }
    fn mark_proposed(&self, fs: &[String], url: &str) -> Result<(), AppError> {
        for d in self.0.lock().unwrap().iter_mut() {
            if fs.contains(&d.fichier) {
                d.pr_url = Some(url.into());
            }
        }
        Ok(())
    }
}

const HUB: &str = "version: 1\nserveur: project\ncoolify: projet\nprojet: { nom: Deployer, uuid: proj-uuid-0001 }\nenvironnement: { nom: production, uuid: env-uuid-00001 }\nressources:\n  .: { uuid: uuid-hub-0001, type: application, nom: hub }\n";

struct World {
    links: Arc<LinksService>,
    conf: Arc<ConfirmationService>,
    repo: Arc<Repo>,
    prs: Arc<FakePullRequests>,
    compliance: ComplianceService,
    compliance_conf: ComplianceService,
}

fn world(prs: FakePullRequests) -> World {
    let repo = Arc::new(Repo {
        files: Mutex::new(vec![LinkFile {
            dir: "project/hub".into(),
            text: HUB.into(),
        }]),
    });
    let links = Arc::new(LinksService::new(
        repo.clone(),
        Arc::new(Coolify),
        Arc::new(MemLinkDrafts::default()),
        Arc::new(SystemClock),
    ));
    let prs = Arc::new(prs);
    let conf = Arc::new(ConfirmationService::new(
        Arc::new(FakeConfigSource::with(&[(
            "diagrammes/reseau.yaml",
            "flux:\n  - de: a/x\n    vers: b/y\n    via: public\n    a_confirmer: true\n",
        )])),
        Arc::new(MemDraftStore::default()),
        prs.clone(),
        Arc::new(SystemClock),
    ));
    let compliance = ComplianceService::new(
        Portee {
            branche: "liens-coolify",
            titre: "Liens Coolify",
            vide: "aucune liaison au brouillon",
        },
        vec![links.clone()],
        prs.clone(),
        Arc::new(SystemClock),
    );
    let compliance_conf = ComplianceService::new(
        Portee {
            branche: "confirmations",
            titre: "Confirmations",
            vide: "aucune décision au brouillon",
        },
        vec![conf.clone()],
        prs.clone(),
        Arc::new(SystemClock),
    );
    World {
        links,
        conf,
        repo,
        prs,
        compliance,
        compliance_conf,
    }
}

#[tokio::test]
async fn the_overview_marks_the_missing_link_and_proposes_nothing_until_asked() {
    let w = world(FakePullRequests::default());
    let o = w.links.overview().await.unwrap();
    let ui = o
        .stacks
        .iter()
        .find(|s| s.rapport.stack == "project/deployer/ui")
        .unwrap();
    assert_eq!(
        ui.rapport.etat,
        deployer_domain::coolify_link::LinkState::Manquant
    );
    assert!(ui.rapport.proposition.is_some() && ui.brouillon.is_none());
    assert_eq!(
        (o.resume.lies, o.resume.manquants, o.resume.brouillons),
        (1, 1, 0)
    );
    assert!(w.compliance.tracking().await.unwrap().total == 0);
}

#[tokio::test]
async fn each_page_has_its_own_draft_and_its_own_pull_request() {
    let w = world(FakePullRequests::default());
    w.links
        .draft_add("project/deployer/ui", "alice", None)
        .await
        .unwrap();
    let item = w.conf.overview().await.unwrap().elements[0].item.id.clone();
    w.conf
        .decide(
            &item,
            Some(deployer_domain::confirmations::Decision::Confirme),
            "alice",
        )
        .await
        .unwrap();
    // deux suivis séparés : chacun ne voit que son brouillon
    let t = w.compliance.tracking().await.unwrap();
    assert_eq!((t.total, t.sources.len(), t.apercu.len()), (1, 1, 1));
    assert!(
        t.apercu[0].fichier.ends_with(".coolify.yaml")
            && t.apercu[0].diff.contains("+  .: { uuid: uuid-ui-00001")
    );
    let c = w.compliance_conf.tracking().await.unwrap();
    assert_eq!((c.total, c.sources.len(), c.apercu.len()), (1, 1, 1));
    assert_eq!(c.apercu[0].fichier, "diagrammes/reseau.yaml");
    // la PR des liens ne contient que les liens
    let pr = w.compliance.propose("alice").await.unwrap();
    assert!(pr.branch.starts_with("liens-coolify/"));
    {
        let sent = w.prs.proposals.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].changes.len(), 1);
        assert!(sent[0].changes[0].path.ends_with(".coolify.yaml"));
        assert!(
            sent[0].body.contains("Liaisons .coolify.yaml")
                && !sent[0].body.contains("Confirmations")
        );
    }
    // les confirmations restent au brouillon, sans PR liée
    let c = w.compliance_conf.tracking().await.unwrap();
    assert_eq!(c.total, 1);
    assert!(c.derniere_pr.is_none());
    let after = w.compliance.tracking().await.unwrap();
    assert_eq!(after.total, 0);
    assert_eq!(after.derniere_pr.as_deref(), Some(pr.url.as_str()));
    let o = w.links.overview().await.unwrap();
    let ui = o
        .stacks
        .iter()
        .find(|s| s.rapport.stack == "project/deployer/ui")
        .unwrap();
    assert_eq!(ui.brouillon, Some(DraftState::Propose));
    assert_eq!(ui.pr.as_deref(), Some(pr.url.as_str()));
    // la PR des confirmations est une autre pull request
    let pr2 = w.conf.propose("alice").await.unwrap();
    assert!(pr2.branch.starts_with("confirmations/") && pr2.url != pr.url);
    let sent = w.prs.proposals.lock().unwrap();
    assert!(sent[1]
        .changes
        .iter()
        .all(|c| c.path == "diagrammes/reseau.yaml"));
}

#[tokio::test]
async fn a_merged_draft_disappears_and_a_changed_file_makes_it_obsolete() {
    let w = world(FakePullRequests::default());
    w.links
        .draft_add("project/deployer/ui", "alice", None)
        .await
        .unwrap();
    // le fichier change dans le dépôt avant la proposition : brouillon obsolète, source bloquante
    w.repo.files.lock().unwrap().push(LinkFile {
        dir: "project/deployer/ui".into(),
        text: "version: 1\n".into(),
    });
    let t = w.compliance.tracking().await.unwrap();
    assert!(
        t.blocage.as_deref().unwrap_or("").contains("obsolète"),
        "{:?}",
        t.blocage
    );
    assert!(matches!(
        w.compliance.propose("alice").await,
        Err(ProposeError::Refused(_))
    ));
    w.links.draft_remove("project/deployer/ui").await.unwrap();
    assert!(w.compliance.tracking().await.unwrap().blocage.is_some()); // plus rien à proposer
                                                                       // brouillon proposé puis fusionné : le fichier du dépôt égale le contenu proposé
    w.repo
        .files
        .lock()
        .unwrap()
        .retain(|f| f.dir != "project/deployer/ui");
    w.links
        .draft_add("project/deployer/ui", "alice", None)
        .await
        .unwrap();
    w.compliance.propose("alice").await.unwrap();
    let merged = w.links.drafts.list().unwrap()[0].content.clone();
    w.repo.files.lock().unwrap().push(LinkFile {
        dir: "project/deployer/ui".into(),
        text: merged,
    });
    let o = w.links.overview().await.unwrap();
    assert!(w.links.drafts.list().unwrap().is_empty());
    assert_eq!(o.resume.manquants, 0);
}

#[tokio::test]
async fn nothing_pending_or_no_token_blocks_the_proposal_with_a_reason() {
    let w = world(FakePullRequests::default());
    assert!(
        matches!(w.compliance.propose("a").await, Err(ProposeError::Refused(m)) if m.contains("aucune liaison"))
    );
    let w = world(FakePullRequests::unavailable());
    w.links
        .draft_add("project/deployer/ui", "a", None)
        .await
        .unwrap();
    let t = w.compliance.tracking().await.unwrap();
    assert!(t
        .blocage
        .as_deref()
        .unwrap()
        .contains("DEPLOY_GITHUB_TOKEN"));
    assert!(w.prs.proposals.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_hand_picked_resource_is_previewed_then_drafted_without_duplicating_the_stack() {
    let w = world(FakePullRequests::default());
    let (liste, _) = w.links.resources(None).await.unwrap();
    assert_eq!(liste.len(), 2);
    assert_eq!(
        liste
            .iter()
            .find(|c| c.uuid == "uuid-hub-0001")
            .unwrap()
            .liee_a
            .as_deref(),
        Some("project/hub")
    );
    // Une ressource déjà liée à une autre stack est refusée ; une libre est prévisualisée sans rien enregistrer.
    assert!(w
        .links
        .draft_add(
            "project/deployer/ui",
            "a",
            Some(("projet", "uuid-hub-0001"))
        )
        .await
        .is_err());
    let p = w
        .links
        .preview("project/deployer/ui", "projet", "uuid-ui-00001")
        .await
        .unwrap();
    assert!(p.apres.contains("uuid-ui-00001"));
    assert!(w.links.drafts.list().unwrap().is_empty());
    let choix = Some(("projet", "uuid-ui-00001"));
    w.links
        .draft_add("project/deployer/ui", "a", choix)
        .await
        .unwrap();
    // Le même choix une seconde fois n'ajoute rien : le brouillon le contient déjà.
    assert!(w
        .links
        .draft_add("project/deployer/ui", "a", choix)
        .await
        .is_err());
    let d = w.links.drafts.list().unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].stacks, vec!["project/deployer/ui".to_string()]);
}

#[tokio::test]
async fn the_overview_loads_in_steps_local_first_then_one_step_per_team() {
    let w = world(FakePullRequests::default());
    let l = w.links.overview_local().await.unwrap();
    // Aucun appel Coolify : la stack liée attend son équipe, celle sans fichier attend toutes les équipes.
    let wait = |l: &LinksLocal, s: &str| {
        l.stacks
            .iter()
            .find(|v| v.rapport.stack == s)
            .unwrap()
            .attente
            .clone()
    };
    assert_eq!(wait(&l, "project/hub").as_deref(), Some("projet"));
    assert_eq!(wait(&l, "project/deployer/ui").as_deref(), Some("*"));
    assert_eq!(l.equipes, vec!["projet".to_string()]);
    assert!(l.manquantes);
    assert!(l.toutes_equipes.contains(&"projet".to_string()));
    assert!(l.stacks.iter().all(|v| v.rapport.proposition.is_none()));
    let t = w.links.overview_step(Some("projet")).await.unwrap();
    assert_eq!(t.stacks.len(), 1);
    assert!(t.stacks[0].attente.is_none() && t.stacks[0].rapport.stack == "project/hub");
    let m = w.links.overview_step(None).await.unwrap();
    assert_eq!(m.stacks.len(), 1);
    assert!(m.stacks[0].rapport.proposition.is_some());
}
