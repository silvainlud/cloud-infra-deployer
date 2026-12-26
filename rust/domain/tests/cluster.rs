//! Définitions et plan des clusters : une même suite valide Keycloak et un faux cluster à trois membres (généricité, spec §15).

use deployer_domain::cluster::*;
use std::collections::BTreeMap;

const KEYCLOAK: &str = include_str!("../../../docs/rust/exemples/clusters/keycloak.yaml");

const TROIS: &str = r#"
version: 1
cluster: grappe
titre: Grappe de test
modes: [redemarrer, redeployer]
max_indisponibles: 1
droits: { lancer: [deployer-admins] }
exclusions: [grappe]
membres:
  a: { titre: A, hote: 100.64.0.1, ressources: [ { stack: srv/app/web, role: service }, { stack: srv/app/db, role: donnees, optionnelle: true, impact: ecriture } ], controles: [ { type: coolify_sante } ] }
  b: { titre: B, hote: 100.64.0.2, ressources: [ { stack: srv/app2/web, role: service } ], controles: [ { type: coolify_sante } ] }
  c: { titre: C, hote: 100.64.0.3, ressources: [ { stack: srv/app3/web, role: service } ], controles: [ { type: coolify_sante } ] }
ordre: { redemarrer: [c, b, a], redeployer: [a, b, c] }
groupe: { controle: { type: metrique, url: "http://{hote}:9/metrics", nom: taille, valeur: taille_groupe } }
"#;

fn def(nom: &str, t: &str) -> Cluster {
    Cluster::depuis_yaml(nom, t, &[]).unwrap_or_else(|e| panic!("{nom} : {e:?}"))
}

#[test]
fn les_deux_definitions_passent_la_meme_validation() {
    let k = def("keycloak", KEYCLOAK);
    assert_eq!(k.membres.len(), 2);
    assert!(k.dependance_du_deployer);
    let g = def("grappe", TROIS);
    assert_eq!(g.membres.len(), 3);
}

fn modif(t: &str, de: &str, a: &str) -> String {
    assert!(t.contains(de), "{de}");
    t.replacen(de, a, 1)
}

fn refus(t: &str) -> Vec<String> {
    Cluster::depuis_yaml("grappe", t, &[]).expect_err("devrait être refusée")
}

#[test]
fn schema_strict_et_bornes() {
    let cas: [(&str, &str, &str); 12] = [
        (
            "max_indisponibles: 1",
            "max_indisponibles: 3",
            "max_indisponibles",
        ),
        (
            "max_indisponibles: 1",
            "max_indisponibles: 0",
            "max_indisponibles",
        ),
        (
            "titre: Grappe de test",
            "titre: Grappe de test\nchamp_inconnu: 1",
            "unknown field",
        ),
        ("cluster: grappe", "cluster: autre", "celui du fichier"),
        (
            "ordre: { redemarrer: [c, b, a]",
            "ordre: { redemarrer: [c, b]",
            "manque",
        ),
        ("redemarrer: [c, b, a]", "redemarrer: [c, b, z]", "inconnu"),
        (
            "redemarrer: [c, b, a]",
            "redemarrer: [c, b, b, a]",
            "deux fois",
        ),
        ("srv/app/web", "srv/app/UUID web", "non admise"),
        (
            "droits: { lancer: [deployer-admins] }",
            "droits: { lancer: [] }",
            "droits.lancer",
        ),
        (
            "http://{hote}:9/metrics",
            "http://8.8.8.8:9/metrics",
            "hors du tailnet",
        ),
        ("version: 1", "version: 2", "version"),
        (
            "optionnelle: true, impact: ecriture",
            "impact: ecriture",
            "impact",
        ),
    ];
    for (de, a, attendu) in cas {
        let p = refus(&modif(TROIS, de, a)).join(" | ");
        assert!(p.contains(attendu), "{a} → {p}");
    }
}

#[test]
fn sonde_hors_tailnet_et_seuil_releve_refuses() {
    let p = refus(&modif(
        TROIS,
        "droits: { lancer: [deployer-admins] }",
        "droits: { lancer: [deployer-admins] }\nseuils: { operations_par_jour: 10 }",
    ));
    assert!(p.join(" ").contains("operations_par_jour"));
    // Un hôte déclaré côté Coolify est admis, un autre non.
    let t = modif(
        TROIS,
        "{ type: coolify_sante } ] }\n  b",
        "{ type: coolify_sante }, { type: http, url: \"http://sonde.interne:80/\" } ] }\n  b",
    );
    assert!(Cluster::depuis_yaml("grappe", &t, &[]).is_err());
    assert!(Cluster::depuis_yaml("grappe", &t, &["sonde.interne".into()]).is_ok());
    assert!(!hote_sonde_admis("100.128.0.1", &[]));
    assert!(hote_sonde_admis("100.127.255.254", &[]));
    assert!(url_sonde_valide("ftp://100.64.0.1/", &[]).is_err());
    assert!(url_sonde_valide("http://u:p@100.64.0.1/", &[]).is_err());
}

fn sain() -> EtatMembre {
    EtatMembre {
        controles: vec![ControleEvalue {
            libelle: "c".into(),
            etat: EtatControle::Ok,
        }],
        groupe: Some(ControleEvalue {
            libelle: "g".into(),
            etat: EtatControle::Ok,
        }),
        ..Default::default()
    }
}
fn malade() -> EtatMembre {
    EtatMembre {
        controles: vec![ControleEvalue {
            libelle: "c".into(),
            etat: EtatControle::Ko("arrêté".into()),
        }],
        groupe: None,
        ..Default::default()
    }
}
fn etat(l: &[(&str, EtatMembre)]) -> EtatCluster {
    EtatCluster {
        membres: l.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
    }
}
fn uuids(d: &Cluster) -> BTreeMap<String, String> {
    d.membres
        .values()
        .flat_map(|m| m.ressources.iter())
        .map(|r| (r.stack.clone(), format!("u-{}", r.stack)))
        .collect()
}

#[test]
fn plan_nominal_ordre_et_optionnelles_a_la_fin() {
    let d = def("grappe", TROIS);
    let e = etat(&[("a", sain()), ("b", sain()), ("c", sain())]);
    let p = planifier(&d, Mode::Redemarrer, &[], false, &e, &uuids(&d)).unwrap();
    assert_eq!(p.membres(), ["c", "b", "a"]);
    assert_eq!(
        p.actions()[2].ressources.len(),
        1,
        "optionnelle exclue par défaut"
    );
    assert!(!p.impact());
    let p = planifier(&d, Mode::Redeployer, &[], true, &e, &uuids(&d)).unwrap();
    assert_eq!(p.membres(), ["a", "b", "c"]);
    let r: Vec<&str> = p.actions()[0]
        .ressources
        .iter()
        .map(|r| r.stack.as_str())
        .collect();
    assert_eq!(r, ["srv/app/web", "srv/app/db"], "service puis donnees");
    assert!(p.impact());
}

#[test]
fn plan_refuse_cluster_incomplet_et_liaison_manquante() {
    let d = def("grappe", TROIS);
    let e = etat(&[("a", sain()), ("b", malade()), ("c", sain())]);
    assert!(matches!(
        planifier(&d, Mode::Redemarrer, &[], false, &e, &uuids(&d)),
        Err(RefusPlan::ClusterIncomplet(_))
    ));
    let e = etat(&[("a", sain()), ("b", sain()), ("c", sain())]);
    let mut u = uuids(&d);
    u.remove("srv/app2/web");
    assert_eq!(
        planifier(&d, Mode::Redemarrer, &[], false, &e, &u),
        Err(RefusPlan::LiaisonManquante("srv/app2/web".into()))
    );
    // groupe non convergent = incomplet
    let mut b = sain();
    b.groupe = Some(ControleEvalue {
        libelle: "g".into(),
        etat: EtatControle::Ko("2 sur 3".into()),
    });
    let e = etat(&[("a", sain()), ("b", b), ("c", sain())]);
    assert!(planifier(&d, Mode::Redemarrer, &[], false, &e, &uuids(&d)).is_err());
}

#[test]
fn reparation_et_dernier_membre_sain() {
    let d = def("grappe", TROIS);
    let u = uuids(&d);
    let e = etat(&[("a", sain()), ("b", malade()), ("c", sain())]);
    let p = planifier(&d, Mode::Redemarrer, &["b".into()], false, &e, &u).unwrap();
    assert!(p.reparation());
    assert_eq!(p.membres(), ["b"]);
    // Réparer un membre quand un autre est aussi malade : refusé (les autres doivent être sains).
    let e = etat(&[("a", malade()), ("b", malade()), ("c", sain())]);
    assert!(matches!(
        planifier(&d, Mode::Redemarrer, &["b".into()], false, &e, &u),
        Err(RefusPlan::AutresMembresMalades(_))
    ));
    // max_indisponibles=1 : redémarrer un membre sain alors qu'un autre est déjà hors service est refusé.
    let e = etat(&[("a", sain()), ("b", malade()), ("c", sain())]);
    assert!(matches!(
        planifier(&d, Mode::Redemarrer, &["a".into()], false, &e, &u),
        Err(RefusPlan::AutresMembresMalades(_) | RefusPlan::TropIndisponibles { .. })
    ));
    // Deux membres : on ne touche jamais le dernier sain pour réparer l'autre.
    let k = def("keycloak", KEYCLOAK);
    let e = etat(&[("data2", malade()), ("project", sain())]);
    let r = planifier(
        &k,
        Mode::Redemarrer,
        &["project".into()],
        false,
        &e,
        &uuids(&k),
    );
    assert!(r.is_err(), "{r:?}");
    assert!(planifier(
        &k,
        Mode::Redemarrer,
        &["data2".into()],
        false,
        &e,
        &uuids(&k)
    )
    .is_ok());
}

#[test]
fn compatibilite_de_version_et_conflits() {
    assert!(meme_mineure("26.8.4", "26.8.5"));
    assert!(!meme_mineure("26.8.4", "26.9.0"));
    assert!(!meme_mineure("inconnue", "26.8.0"));
    assert_eq!(
        version_d_image("quay.io/keycloak/keycloak:26.8.4").as_deref(),
        Some("26.8.4")
    );
    assert_eq!(version_d_image("postgres:latest"), None);
    let d = def("grappe", TROIS);
    let sans = conflits_du_cluster(&d, false);
    assert!(en_conflit(&sans, "traefik-synchronisation", &[]));
    assert!(!en_conflit(&sans, "sauvegardes-sync", &[]));
    assert!(en_conflit(
        &conflits_du_cluster(&d, true),
        "sauvegardes-sync",
        &[]
    ));
    assert!(en_conflit(&sans, "x", &["grappe".into()]));
    assert!(!en_conflit(&sans, "depot-synchronisation", &[]));
    assert_eq!(familles_de("keycloak-application"), ["keycloak"]);
    assert!(familles_de("keycloak-lecture").is_empty());
    assert!(familles_de("deploiement").is_empty());
}
