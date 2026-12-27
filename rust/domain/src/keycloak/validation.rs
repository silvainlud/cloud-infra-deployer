//! Validation du dépôt (étape 3) : fonction **pure** sur le fichier central et les `keycloak.yaml` de stack. Sert à la commande
//! `valider-keycloak` et, à l'identique, à la planification (le deployer revalide ce qu'il lit dans son clone).

use super::classify::{classify, Classe, Declarations, Protections};
use super::observed::ClientObserve;
use super::{CentralConfig, ClientDecl, Profil, StackFile};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Niveau {
    Erreur,
    Avertissement,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Probleme {
    pub niveau: Niveau,
    pub fichier: String,
    pub message: String,
}

/// Champs de `representation` jamais admis (liste noire non contournable, §6.4).
const INTERDITS: &[&str] = &[
    "secret",
    "registrationAccessToken",
    "authorizationServicesEnabled",
    "authorizationSettings",
];

/// Informations de Keycloak qu'une variable d'injection peut recevoir.
pub const INFORMATIONS: &[&str] = &[
    "secret",
    "client_id",
    "issuer",
    "realm",
    "url_discovery",
    "url_jwks",
    "url_token",
    "url_userinfo",
    "url_auth",
    "redirection",
    "jwt_audience",
];

/// Origine admise par Keycloak dans `webOrigins` : `+`, `*` ou `schéma://hôte[:port]` sans chemin, sans slash final, sans espace ni joker.
pub fn origine_valide(o: &str) -> bool {
    if o == "+" || o == "*" {
        return true;
    }
    let Some((schema, reste)) = o.split_once("://") else {
        return false;
    };
    !schema.is_empty()
        && schema
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        && !reste.is_empty()
        && !reste.contains(['/', '?', '#', '*', '@'])
        && !o.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// URI de redirection ou de déconnexion : pas d'espace ni de caractère de contrôle, joker `*` seulement en dernier caractère.
pub fn uri_de_redirection_valide(u: &str) -> bool {
    !u.is_empty()
        && !u.chars().any(|c| c.is_whitespace() || c.is_control())
        && u.find('*').is_none_or(|i| i + 1 == u.len())
}

fn controler_urls(c: &ClientDecl, fichier: &str, err: &mut impl FnMut(&str, String)) {
    let id = &c.id;
    if let Some(u) = &c.urls {
        for o in &u.origines {
            if !origine_valide(o) {
                err(fichier, format!("{id} : urls.origines : {o:?} n'est pas une origine valide (schéma://hôte[:port] sans chemin ni espace, ou + ou *)"));
            }
        }
        if u.racine.is_empty() {
            for x in u
                .redirections
                .iter()
                .chain(u.redirection.iter())
                .chain(u.deconnexion.iter())
                .filter(|x| x.starts_with('/'))
            {
                err(fichier, format!("{id} : urls : {x:?} est relative mais `racine` n'est pas renseignée (écrivez l'URL complète)"));
            }
        }
        for (cle, l) in [
            ("redirections", u.redirections.iter().collect::<Vec<_>>()),
            ("deconnexion", u.deconnexion.iter().collect()),
        ] {
            for x in l {
                if !uri_de_redirection_valide(x) {
                    err(fichier, format!("{id} : urls.{cle} : {x:?} n'est pas une URI valide (pas d'espace ; joker * seulement en fin)"));
                }
            }
        }
    }
    if let Some(serde_yaml::Value::Mapping(m)) = &c.representation {
        if let Some(serde_yaml::Value::Sequence(l)) = m.get("webOrigins") {
            for o in l.iter().filter_map(|x| x.as_str()) {
                if !origine_valide(o) {
                    err(fichier, format!("{id} : webOrigins : {o:?} n'est pas une origine valide (schéma://hôte[:port] sans chemin, ou + ou *)"));
                }
            }
        }
    }
}

/// Valide l'ensemble des déclarations. `ressources` : catalogue des ressources (`serveur/stack`), `None` si inconnu (contrôle ignoré).
pub fn valider_depot(
    central: &CentralConfig,
    stacks: &[(String, StackFile)],
    ressources: Option<&BTreeSet<String>>,
) -> Vec<Probleme> {
    let mut v = vec![];
    let mut err = |f: &str, m: String| {
        v.push(Probleme {
            niveau: Niveau::Erreur,
            fichier: f.into(),
            message: m,
        })
    };
    let prot = Protections::from_central(central, []);
    let (mut ids, mut cles) = (
        BTreeMap::<String, String>::new(),
        BTreeMap::<(String, String), String>::new(),
    );
    let mut variables: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut avertissements: Vec<Probleme> = vec![];
    for (fichier, f) in stacks {
        for c in &f.clients {
            if let Some(autre) = ids.insert(c.id.clone(), fichier.clone()) {
                err(fichier, format!("id {} déjà déclaré dans {autre}", c.id));
            }
            if let Some(autre) =
                cles.insert((c.realm.clone(), c.client_id.clone()), fichier.clone())
            {
                err(
                    fichier,
                    format!(
                        "client {}/{} déjà déclaré dans {autre}",
                        c.realm, c.client_id
                    ),
                );
            }
            if central.realm(&c.realm).is_none() {
                err(
                    fichier,
                    format!(
                        "{} : realm {} non couvert par le fichier central",
                        c.id, c.realm
                    ),
                );
            }
            let obs = ClientObserve {
                realm: c.realm.clone(),
                client_id: c.client_id.clone(),
                ..Default::default()
            };
            if let Classe::Systeme { raison } = classify(&obs, &Declarations::default(), &prot) {
                err(
                    fichier,
                    format!(
                        "{} : {} est un client système ({}), il ne peut pas être déclaré",
                        c.id,
                        c.client_id,
                        raison.libelle()
                    ),
                );
            }
            controles_client(fichier, c, ressources, &mut err, &mut variables);
            if c.roles_compte_service.is_some() {
                avertissements.push(Probleme {
                    niveau: Niveau::Avertissement,
                    fichier: fichier.clone(),
                    message: format!(
                        "{} : `roles_compte_service` est géré manuellement, ignoré par le deployer",
                        c.id
                    ),
                });
            }
            if c.representation
                .as_ref()
                .and_then(serde_yaml::Value::as_mapping)
                .is_some_and(|m| m.contains_key("serviceAccountsEnabled"))
            {
                avertissements.push(Probleme {
                    niveau: Niveau::Avertissement,
                    fichier: fichier.clone(),
                    message: format!(
                        "{} : `representation.serviceAccountsEnabled` est géré manuellement, ignoré par le deployer",
                        c.id
                    ),
                });
            }
        }
    }
    v.extend(avertissements);
    v
}

fn controles_client(
    fichier: &str,
    c: &ClientDecl,
    ressources: Option<&BTreeSet<String>>,
    err: &mut impl FnMut(&str, String),
    variables: &mut BTreeMap<(String, String), String>,
) {
    let id = &c.id;
    if c.id.is_empty()
        || c.id
            .chars()
            .any(|ch| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')))
    {
        err(
            fichier,
            format!("{id} : id invalide (lettres, chiffres, - _ .)"),
        );
    }
    let existe = |r: &str| ressources.is_none_or(|s| s.contains(r));
    if c.observe() {
        // En observe le fichier peut porter toute la configuration du client (profil, urls, mappers, roles, representation) : c'est un
        // état de référence, **jamais écrit** tant que le mode est observe. Seul ce qui écrirait ailleurs (variables, rotation,
        // prérequis) est refusé.
        if !c.injection.is_empty() || c.rotation.is_some() || c.prerequis.is_some() {
            err(
                fichier,
                format!(
                    "{id} : mode observe ne gère rien (injection, rotation, prerequis refusés)"
                ),
            );
        }
        if let Some(serde_yaml::Value::Mapping(m)) = &c.representation {
            for (k, _) in m {
                if let Some(k) = k.as_str().filter(|k| INTERDITS.contains(k)) {
                    err(fichier, format!("{id} : representation.{k} interdit"));
                }
            }
        }
        if let Some(r) = &c.ressource {
            if !existe(r) {
                err(
                    fichier,
                    format!("{id} : ressource {r} inconnue du catalogue"),
                );
            }
        }
        return;
    }
    controler_urls(c, fichier, err);
    let profil = c.profil;
    if let Some(r) = &c.ressource {
        if !existe(r) {
            err(
                fichier,
                format!("{id} : ressource {r} inconnue du catalogue"),
            );
        }
    }
    let public = profil == Some(Profil::SpaPublicPkce);
    if profil == Some(Profil::Service) {
        if c.urls
            .as_ref()
            .is_some_and(|u| !u.redirections.is_empty() || u.redirection.is_some())
        {
            err(
                fichier,
                format!("{id} : un client service n'a pas de redirections"),
            );
        }
        if c.roles
            .as_ref()
            .is_some_and(|r| r.noms().iter().any(|x| x.starts_with("realm-management")))
        {
            err(
                fichier,
                format!("{id} : rôle realm-management interdit sur un compte de service"),
            );
        }
    }
    // `urls` est facultatif quel que soit le profil (client machine à machine, sans interface) : rien n'est exigé ici.
    for inj in &c.injection {
        let cibles: Vec<&String> = inj.ressource.iter().chain(inj.ressources.iter()).collect();
        if cibles.is_empty() {
            err(fichier, format!("{id} : injection sans ressource"));
        }
        for r in &cibles {
            if !existe(r) {
                err(
                    fichier,
                    format!("{id} : ressource d'injection {r} inconnue du catalogue"),
                );
            }
            for (nom, info) in &inj.variables {
                if !INFORMATIONS.contains(&info.as_str()) {
                    err(
                        fichier,
                        format!(
                            "{id} : variable {nom} : information {info:?} inconnue ({})",
                            INFORMATIONS.join(", ")
                        ),
                    );
                }
                if info == "secret" && public {
                    err(
                        fichier,
                        format!("{id} : `secret` demandé pour un client public"),
                    );
                }
                if let Some(autre) = variables.insert(((*r).clone(), nom.clone()), id.clone()) {
                    err(
                        fichier,
                        format!("{id} : variable {nom} déjà injectée dans {r} par {autre}"),
                    );
                }
            }
        }
    }
    if let Some(serde_yaml::Value::Mapping(m)) = &c.representation {
        for (k, _) in m {
            let Some(k) = k.as_str() else { continue };
            if INTERDITS.contains(&k) {
                err(fichier, format!("{id} : representation.{k} interdit"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn racine_facultative_mais_une_url_relative_en_exige_une() {
        let ok = "version: 1\nclients:\n  - {id: m, realm: Silvain.Eu, client_id: m, profil: web-confidentiel, urls: {redirections: ['https://a.x/cb']}}\n";
        assert!(pb(ok).is_empty(), "{:?}", pb(ok));
        let ko = "version: 1\nclients:\n  - {id: m, realm: Silvain.Eu, client_id: m, profil: web-confidentiel, urls: {redirections: [/cb]}}\n";
        assert!(pb(ko).iter().any(|m| m.contains("racine")), "{:?}", pb(ko));
    }

    #[test]
    fn urls_est_facultatif_pour_tous_les_profils() {
        for profil in ["web-confidentiel", "spa-public-pkce", "service", "bearer"] {
            let y = format!("version: 1\nclients:\n  - id: m\n    realm: Silvain.Eu\n    client_id: m\n    profil: {profil}\n");
            let p = pb(&y);
            assert!(p.is_empty(), "{profil} : {p:?}");
        }
    }

    #[test]
    fn origines_et_uris_invalides_refusees_en_amont() {
        use super::{origine_valide, uri_de_redirection_valide};
        for o in ["+", "*", "https://a.silvain.eu", "http://localhost:5173"] {
            assert!(origine_valide(o), "{o}");
        }
        for o in [
            " http://localhost:8080/*",
            "https://a.silvain.eu/",
            "https://a/chemin",
            "a.silvain.eu",
            "https://*.x",
        ] {
            assert!(!origine_valide(o), "{o}");
        }
        assert!(
            uri_de_redirection_valide("/*") && uri_de_redirection_valide("http://localhost:5173/*")
        );
        assert!(
            !uri_de_redirection_valide(" http://x/*") && !uri_de_redirection_valide("http://x/*/y")
        );
        let y = "version: 1\nclients:\n  - id: s\n    realm: Silvain.Eu\n    client_id: s\n    profil: spa-public-pkce\n    urls: { racine: 'https://s.x', origines: ['https://s.x', ' http://localhost:8080/*'] }\n";
        let p = pb(y);
        assert!(
            p.iter()
                .any(|m| m.contains("urls.origines") && m.contains("n'est pas une origine valide")),
            "{p:?}"
        );
    }

    use super::*;

    const CENTRAL: &str = "version: 1\nbase_url: https://auth.silvain.eu\nrealms:\n  - nom: Silvain.Eu\nsysteme: [authentik-*]\n";

    fn pb(stack: &str) -> Vec<String> {
        let c = CentralConfig::from_yaml(CENTRAL).unwrap();
        let cat = BTreeSet::from(["data2/dozzle".to_string(), "project/hub".to_string()]);
        valider_depot(
            &c,
            &[(
                "src/data2/dozzle/keycloak.yaml".into(),
                StackFile::from_yaml(stack).unwrap(),
            )],
            Some(&cat),
        )
        .into_iter()
        .map(|p| p.message)
        .collect()
    }

    #[test]
    fn un_fichier_correct_ne_donne_aucun_probleme() {
        let ok = "version: 1\nclients:\n  - id: dozzle\n    realm: Silvain.Eu\n    client_id: dozzle\n    profil: web-confidentiel\n    urls: { racine: https://d.silvain.eu }\n    injection:\n      - ressource: data2/dozzle\n        variables: { DOZZLE_SECRET: secret }\n  - { id: hub, realm: Silvain.Eu, client_id: hub, mode: observe, ressource: project/hub }\n";
        assert_eq!(pb(ok), Vec::<String>::new());
    }

    #[test]
    fn activation_de_compte_de_service_dans_representation_est_ignoree_avec_avertissement() {
        let c = CentralConfig::from_yaml(CENTRAL).unwrap();
        for (profil, valeur) in [("web-confidentiel", "true"), ("service", "false")] {
            let yaml = format!("version: 1\nclients:\n  - id: a\n    realm: Silvain.Eu\n    client_id: a\n    profil: {profil}\n    representation: {{ serviceAccountsEnabled: {valeur} }}\n");
            let problemes = valider_depot(
                &c,
                &[("a.yaml".into(), StackFile::from_yaml(&yaml).unwrap())],
                None,
            );
            assert_eq!(problemes.len(), 1);
            assert_eq!(problemes[0].niveau, Niveau::Avertissement);
            assert!(problemes[0].message.contains("ignoré"));
        }
    }

    #[test]
    fn refuse_systeme_realm_inconnu_doublons_et_ressource_inconnue() {
        let ko = "version: 1\nclients:\n  - {id: a, realm: Silvain.Eu, client_id: account, mode: observe}\n  - {id: a, realm: Autre, client_id: x, mode: observe}\n  - {id: b, realm: Silvain.Eu, client_id: authentik-x, mode: observe}\n  - {id: c, realm: Silvain.Eu, client_id: c, mode: observe, ressource: data2/absente}\n";
        let m = pb(ko).join("\n");
        for attendu in [
            "déjà déclaré",
            "non couvert",
            "client système",
            "inconnue du catalogue",
        ] {
            assert!(m.contains(attendu), "{attendu} dans {m}");
        }
    }

    #[test]
    fn refuse_secret_public_variable_dupliquee_representation_interdite_et_observe_qui_gere() {
        let ko = "version: 1\nclients:\n  - id: s\n    realm: Silvain.Eu\n    client_id: s\n    profil: spa-public-pkce\n    urls: { racine: https://s }\n    injection:\n      - ressource: data2/dozzle\n        variables: { V: secret, W: truc }\n    representation: { secret: x, serviceAccountsEnabled: true }\n  - id: t\n    realm: Silvain.Eu\n    client_id: t\n    profil: web-confidentiel\n    urls: { racine: https://t }\n    injection:\n      - ressource: data2/dozzle\n        variables: { V: client_id }\n  - {id: o, realm: Silvain.Eu, client_id: o, mode: observe, rotation: manuelle}\n";
        let m = pb(ko).join("\n");
        for attendu in [
            "client public",
            "déjà injectée",
            "representation.secret interdit",
            "representation.serviceAccountsEnabled` est géré manuellement",
            "information \"truc\" inconnue",
            "mode observe ne gère rien",
        ] {
            assert!(m.contains(attendu), "{attendu} dans {m}");
        }
    }
}
