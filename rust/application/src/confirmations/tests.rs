use super::fakes::*;
use super::*;
use crate::SystemClock;
use deployer_domain::confirmations::Decision;
use std::sync::Arc;

const FLOWS: &str = "flux:\n  - de: a/x\n    vers: b/y\n    via: public\n    a_confirmer: true\n  - de: a/x\n    vers: b/z\n    via: local\n";
const NOTES: &str = "| disque | à confirmer |\n";

fn setup(
    publisher: FakePullRequests,
) -> (
    ConfirmationService,
    Arc<FakeConfigSource>,
    Arc<FakePullRequests>,
    Arc<MemDraftStore>,
) {
    let src = Arc::new(FakeConfigSource::with(&[
        ("diagrammes/reseau.yaml", FLOWS),
        ("BACKUPS.md", NOTES),
    ]));
    let draft = Arc::new(MemDraftStore::default());
    let publisher = Arc::new(publisher);
    let svc = ConfirmationService::new(
        src.clone(),
        draft.clone(),
        publisher.clone(),
        Arc::new(SystemClock),
    );
    (svc, src, publisher, draft)
}

#[tokio::test]
async fn lists_items_pending_then_reflects_decisions() {
    let (svc, ..) = setup(FakePullRequests::default());
    let o = svc.overview().await.unwrap();
    assert_eq!(o.elements.len(), 2);
    assert!(o.elements.iter().all(|e| e.etat == ItemState::EnAttente));
    assert!(o.apercu.is_empty());
    let id = o.elements[0].item.id.clone();
    svc.decide(&id, Some(Decision::Confirme), "ludwig")
        .await
        .unwrap();
    let o = svc.overview().await.unwrap();
    assert_eq!(o.brouillon.confirmes, 1);
    assert_eq!(o.brouillon.a_proposer, 1);
    assert_eq!(o.apercu.len(), 1);
    assert!(o.apercu[0].diff.contains("-    a_confirmer: true"));
    svc.decide(&id, None, "ludwig").await.unwrap();
    assert_eq!(svc.overview().await.unwrap().brouillon.a_proposer, 0);
}

#[tokio::test]
async fn unknown_item_is_refused() {
    let (svc, ..) = setup(FakePullRequests::default());
    assert!(matches!(
        svc.decide("flux:nope:0", Some(Decision::Infirme), "x")
            .await,
        Err(crate::AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn proposing_sends_one_proposal_and_marks_decisions() {
    let (svc, _, publisher, _) = setup(FakePullRequests::default());
    let o = svc.overview().await.unwrap();
    for e in &o.elements {
        svc.decide(&e.item.id, Some(Decision::Confirme), "ludwig")
            .await
            .unwrap();
    }
    let pr = svc.propose("ludwig").await.unwrap();
    assert_eq!(pr.number, 1);
    let sent = publisher.proposals.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].branch.starts_with("confirmations/"));
    assert_eq!(sent[0].changes.len(), 2);
    assert!(!sent[0]
        .changes
        .iter()
        .any(|c| c.after.contains("a_confirmer")));
    assert!(sent[0].body.contains("make diagramme"));
    let o = svc.overview().await.unwrap();
    assert_eq!(o.brouillon.a_proposer, 0);
    assert!(o.elements.iter().all(|e| e.proposee.is_some()));
    // une seconde proposition n'a plus rien à envoyer
    assert!(matches!(
        svc.propose("ludwig").await,
        Err(ProposeError::Refused(_))
    ));
    assert_eq!(publisher.proposals.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn without_token_proposing_is_refused_and_status_explains() {
    let (svc, ..) = setup(FakePullRequests::unavailable());
    let o = svc.overview().await.unwrap();
    assert!(!o.publication.disponible);
    assert!(o
        .publication
        .raison
        .unwrap()
        .contains("DEPLOY_GITHUB_TOKEN"));
    svc.decide(&o.elements[0].item.id, Some(Decision::Confirme), "x")
        .await
        .unwrap();
    assert!(matches!(
        svc.propose("x").await,
        Err(ProposeError::Refused(_))
    ));
}

#[tokio::test]
async fn decision_for_a_vanished_item_is_obsolete_and_ignored() {
    let (svc, src, _, _) = setup(FakePullRequests::default());
    let o = svc.overview().await.unwrap();
    svc.decide(&o.elements[1].item.id, Some(Decision::Confirme), "x")
        .await
        .unwrap();
    src.set(&[
        ("diagrammes/reseau.yaml", FLOWS),
        ("BACKUPS.md", "| disque | ok |\n"),
    ]);
    let o = svc.overview().await.unwrap();
    assert_eq!(o.brouillon.obsoletes, 1);
    assert!(o.apercu.is_empty());
    assert!(matches!(
        svc.propose("x").await,
        Err(ProposeError::Refused(_))
    ));
}

#[tokio::test]
async fn remote_failure_keeps_the_draft() {
    let (svc, _, publisher, _) = setup(FakePullRequests::default());
    let o = svc.overview().await.unwrap();
    svc.decide(&o.elements[0].item.id, Some(Decision::Infirme), "x")
        .await
        .unwrap();
    *publisher.fail_with.lock().unwrap() = Some(PublishError::Remote("502".into()));
    assert!(matches!(
        svc.propose("x").await,
        Err(ProposeError::Remote(_))
    ));
    assert_eq!(svc.overview().await.unwrap().brouillon.a_proposer, 1);
}
