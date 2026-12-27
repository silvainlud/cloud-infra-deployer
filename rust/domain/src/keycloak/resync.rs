//! Resynchronisation d'un `keycloak.yaml` d'après l'instance Keycloak (sens inverse du plan : Keycloak → fichier). Fonctions **pures** :
//! l'entrée du fichier et la reprise issue de Keycloak entrent, une liste d'écarts (ajouté, modifié, retiré dans Keycloak par rapport au
//! fichier) sort, puis l'application d'une sélection d'écarts à l'entrée et le remplacement de **son seul bloc** dans le texte du fichier.
//!
//! Sections comparées : `nom`, `profil`, `urls.*`, `roles.client`, `mappers`, `representation`. Jamais touchés : `id`, `realm`,
//! `client_id`, `mode`, `ressource`, `injection`, `rotation`, `prerequis`, `protection` (ce que Keycloak ne sait pas dire).

use super::reprise::entree_en_liste;
use super::stack_file::client_integre;
use serde::Serialize;
use serde_yaml::{Mapping, Value as Y};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GenreEcart {
    /// Présent dans Keycloak, absent du fichier.
    Ajoute,
    /// Présent des deux côtés avec une valeur différente (le fichier prendrait celle de Keycloak).
    Modifie,
    /// Présent dans le fichier, absent de Keycloak.
    Retire,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EcartFichier {
    /// Identifiant stable de l'écart (`section|élément`), à renvoyer pour le sélectionner.
    pub cle: String,
    pub section: String,
    pub element: String,
    pub genre: GenreEcart,
    /// Texte lisible de la valeur dans le fichier / dans Keycloak.
    pub avant: Option<String>,
    pub apres: Option<String>,
    /// Hors synchronisation (rôles d'un client intégré) : documentaire, proposé mais décoché par défaut.
    pub documentaire: bool,
    /// Déjà couvert par le brouillon en cours du fichier : affiché, non sélectionnable.
    #[serde(default)]
    pub au_brouillon: bool,
}

struct Unite {
    section: String,
    element: String,
    valeur: Y,
}

fn texte(v: &Y) -> String {
    match v {
        Y::String(s) => s.clone(),
        Y::Bool(b) => b.to_string(),
        Y::Number(n) => n.to_string(),
        Y::Null => String::new(),
        autre => serde_yaml::to_string(autre)
            .unwrap_or_default()
            .trim_end()
            .to_string(),
    }
}

fn cle_de(section: &str, element: &str) -> String {
    format!("{section}|{element}")
}

fn get<'a>(m: &'a Mapping, k: &str) -> Option<&'a Y> {
    m.get(Y::String(k.into()))
}

fn nom_role(v: &Y) -> String {
    match v {
        Y::String(s) => s.clone(),
        Y::Mapping(m) => get(m, "nom").map(texte).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Nom du mapper : la clé `name` du corps (forme abrégée ou `complet`).
fn nom_mapper(v: &Y) -> String {
    v.as_mapping()
        .and_then(|m| m.values().next())
        .and_then(Y::as_mapping)
        .and_then(|c| get(c, "name"))
        .map(texte)
        .unwrap_or_default()
}

/// Forme comparable : `redirection` devient une liste, un rôle détaillé réduit à son nom devient la forme simple.
fn normaliser(e: &Mapping) -> Mapping {
    let mut e = e.clone();
    mettre_urls_en_liste(&mut e);
    if let Some(Y::Mapping(r)) = e.get_mut(Y::String("roles".into())) {
        if let Some(Y::Sequence(l)) = r.get_mut(Y::String("client".into())) {
            for x in l.iter_mut() {
                if let Y::Mapping(m) = x {
                    if m.len() == 1 && get(m, "nom").is_some() {
                        *x = Y::String(nom_role(x));
                    }
                }
            }
        }
    }
    e
}

fn mettre_urls_en_liste(e: &mut Mapping) {
    if let Some(Y::Mapping(u)) = e.get_mut(Y::String("urls".into())) {
        if let Some(Y::String(r)) = u.remove(Y::String("redirection".into())) {
            let l = u
                .entry(Y::String("redirections".into()))
                .or_insert(Y::Sequence(vec![]));
            if let Y::Sequence(l) = l {
                l.insert(0, Y::String(r));
            }
        }
    }
}

const LISTES_URLS: [&str; 4] = [
    "redirections",
    "deconnexion",
    "origines",
    "hotes_supplementaires",
];

fn unites(m: &Mapping) -> BTreeMap<String, Unite> {
    let mut u = BTreeMap::new();
    let mut push = |section: &str, element: &str, valeur: Y| {
        u.insert(
            cle_de(section, element),
            Unite {
                section: section.into(),
                element: element.into(),
                valeur,
            },
        );
    };
    for k in ["nom", "profil"] {
        if let Some(v) = get(m, k) {
            push(k, "", v.clone());
        }
    }
    if let Some(Y::Mapping(urls)) = get(m, "urls") {
        if let Some(v) = get(urls, "racine") {
            push("urls.racine", "", v.clone());
        }
        for k in LISTES_URLS {
            if let Some(Y::Sequence(l)) = get(urls, k) {
                for x in l {
                    push(&format!("urls.{k}"), &texte(x), x.clone());
                }
            }
        }
    }
    if let Some(Y::Mapping(r)) = get(m, "roles") {
        if let Some(Y::Sequence(l)) = get(r, "client") {
            for x in l {
                push("roles.client", &nom_role(x), x.clone());
            }
        }
    }
    if let Some(Y::Sequence(l)) = get(m, "mappers") {
        for x in l {
            push("mappers", &nom_mapper(x), x.clone());
        }
    }
    if let Some(Y::Mapping(rep)) = get(m, "representation") {
        for (k, v) in rep {
            let k = texte(k);
            match v {
                Y::Mapping(a) if k == "attributes" => {
                    for (ak, av) in a {
                        push("representation.attributes", &texte(ak), av.clone());
                    }
                }
                Y::Sequence(l) if l.iter().all(|x| !x.is_mapping() && !x.is_sequence()) => {
                    for x in l {
                        push(&format!("representation.{k}"), &texte(x), x.clone());
                    }
                }
                _ => push("representation", &k, v.clone()),
            }
        }
    }
    u
}

fn ignore(cle: &str, ignorer: &BTreeSet<String>) -> bool {
    ignorer
        .iter()
        .any(|p| cle == p || (p.ends_with('|') && cle.starts_with(p.as_str())))
}

/// Écarts entre l'entrée du fichier (`existant`) et celle reprise de Keycloak (`reprise`). `ignorer` : clés d'écart (ou préfixes finissant
/// par `|`) que la lecture n'a pas pu établir (rôles ou mappers non lus) : ni comparés ni proposés.
pub fn comparer(
    existant: &Mapping,
    reprise: &Mapping,
    client_id: &str,
    ignorer: &BTreeSet<String>,
) -> Vec<EcartFichier> {
    let (e, r) = (unites(&normaliser(existant)), unites(&normaliser(reprise)));
    let integre = client_integre(client_id);
    let mut v = vec![];
    let mut ecart =
        |cle: &str, u: &Unite, genre: GenreEcart, avant: Option<&Unite>, apres: Option<&Unite>| {
            v.push(EcartFichier {
                cle: cle.into(),
                section: u.section.clone(),
                element: u.element.clone(),
                genre,
                avant: avant.map(|x| texte(&x.valeur)),
                apres: apres.map(|x| texte(&x.valeur)),
                documentaire: integre && u.section.starts_with("roles."),
                au_brouillon: false,
            });
        };
    for (cle, ur) in &r {
        if ignore(cle, ignorer) {
            continue;
        }
        match e.get(cle) {
            None => ecart(cle, ur, GenreEcart::Ajoute, None, Some(ur)),
            Some(ue) if ue.valeur != ur.valeur => {
                ecart(cle, ur, GenreEcart::Modifie, Some(ue), Some(ur))
            }
            _ => {}
        }
    }
    for (cle, ue) in &e {
        if !r.contains_key(cle) && !ignore(cle, ignorer) {
            ecart(cle, ue, GenreEcart::Retire, Some(ue), None);
        }
    }
    v.sort_by(|a, b| (&a.section, &a.element).cmp(&(&b.section, &b.element)));
    v
}

fn chemin_mut<'a>(m: &'a mut Mapping, chemin: &[&str]) -> &'a mut Mapping {
    let mut cur = m;
    for k in chemin {
        let e = cur
            .entry(Y::String((*k).into()))
            .or_insert_with(|| Y::Mapping(Mapping::new()));
        if !e.is_mapping() {
            *e = Y::Mapping(Mapping::new());
        }
        cur = e.as_mapping_mut().unwrap();
    }
    cur
}

fn liste_mut<'a>(m: &'a mut Mapping, k: &str) -> &'a mut Vec<Y> {
    let e = m
        .entry(Y::String(k.into()))
        .or_insert_with(|| Y::Sequence(vec![]));
    if !e.is_sequence() {
        *e = Y::Sequence(vec![]);
    }
    match e {
        Y::Sequence(l) => l,
        _ => unreachable!(),
    }
}

/// Supprime récursivement les listes et mappings vidés par l'application.
fn nettoyer(m: &mut Mapping) {
    let cles: Vec<Y> = m.keys().cloned().collect();
    for k in cles {
        let vide = match m.get_mut(&k) {
            Some(Y::Mapping(s)) => {
                nettoyer(s);
                s.is_empty()
            }
            Some(Y::Sequence(l)) => l.is_empty(),
            _ => false,
        };
        if vide && !matches!(k.as_str(), Some("id" | "realm" | "client_id")) {
            m.remove(&k);
        }
    }
}

fn poser(e: &mut Mapping, u: &Unite, nouveau: Option<&Y>, nom_item: fn(&Y) -> String) {
    let (s, el) = (u.section.as_str(), u.element.as_str());
    let item_correspond = |x: &Y| match s {
        "roles.client" | "mappers" => nom_item(x) == el,
        _ => texte(x) == el,
    };
    let appliquer_liste = |l: &mut Vec<Y>| match nouveau {
        None => {
            if let Some(i) = l.iter().position(item_correspond) {
                l.remove(i);
            }
        }
        Some(v) => match l.iter().position(item_correspond) {
            Some(i) => l[i] = v.clone(),
            None => l.push(v.clone()),
        },
    };
    let appliquer_cle = |m: &mut Mapping, k: &str| match nouveau {
        None => {
            m.remove(Y::String(k.into()));
        }
        Some(v) => {
            m.insert(Y::String(k.into()), v.clone());
        }
    };
    match s {
        "nom" | "profil" => appliquer_cle(e, s),
        "urls.racine" => appliquer_cle(chemin_mut(e, &["urls"]), "racine"),
        "roles.client" => appliquer_liste(liste_mut(chemin_mut(e, &["roles"]), "client")),
        "mappers" => appliquer_liste(liste_mut(e, "mappers")),
        "representation.attributes" => {
            appliquer_cle(chemin_mut(e, &["representation", "attributes"]), el)
        }
        "representation" => appliquer_cle(chemin_mut(e, &["representation"]), el),
        _ => {
            if let Some(k) = s.strip_prefix("urls.") {
                appliquer_liste(liste_mut(chemin_mut(e, &["urls"]), k));
            } else if let Some(k) = s.strip_prefix("representation.") {
                appliquer_liste(liste_mut(chemin_mut(e, &["representation"]), k));
            }
        }
    }
}

/// Applique à `existant` les écarts choisis (clés de `comparer`), avec les valeurs de `reprise`. Le reste de l'entrée est inchangé
/// (ordre des clés compris). `Err` : une clé ne désigne aucun écart.
pub fn appliquer(
    existant: &Mapping,
    reprise: &Mapping,
    cles: &[String],
    ecarts: &[EcartFichier],
) -> Result<Mapping, String> {
    let r = unites(&normaliser(reprise));
    let mut e = existant.clone();
    let touche_redirections = cles.iter().any(|c| c.starts_with("urls.redirections|"));
    if touche_redirections {
        mettre_urls_en_liste(&mut e);
    }
    for c in cles {
        let ec = ecarts
            .iter()
            .find(|x| &x.cle == c)
            .ok_or_else(|| format!("écart inconnu : {c}"))?;
        let u = Unite {
            section: ec.section.clone(),
            element: ec.element.clone(),
            valeur: Y::Null,
        };
        let nouveau = match ec.genre {
            GenreEcart::Retire => None,
            _ => Some(
                r.get(c)
                    .map(|x| &x.valeur)
                    .ok_or_else(|| format!("écart sans valeur Keycloak : {c}"))?,
            ),
        };
        let fn_nom: fn(&Y) -> String = if u.section == "mappers" {
            nom_mapper
        } else {
            nom_role
        };
        poser(&mut e, &u, nouveau, fn_nom);
    }
    if touche_redirections {
        if let Some(Y::Mapping(u)) = e.get_mut(Y::String("urls".into())) {
            let k = Y::String("redirections".into());
            if let Some(Y::Sequence(l)) = u.get(&k) {
                if l.len() == 1 && l[0].is_string() {
                    let v = l[0].clone();
                    u.remove(&k);
                    u.insert(Y::String("redirection".into()), v);
                }
            }
        }
    }
    nettoyer(&mut e);
    Ok(e)
}

/// Entrée `(index dans clients, mapping)` d'un client dans le texte d'un `keycloak.yaml`.
pub fn entree_existante(
    texte_fichier: &str,
    realm: &str,
    client_id: &str,
) -> Result<(usize, Mapping), String> {
    let v: Y =
        serde_yaml::from_str(texte_fichier).map_err(|e| format!("fichier illisible : {e}"))?;
    let clients = v
        .get("clients")
        .and_then(Y::as_sequence)
        .ok_or("pas de liste `clients:`")?;
    clients
        .iter()
        .enumerate()
        .find_map(|(i, c)| {
            let m = c.as_mapping()?;
            (get(m, "realm").map(texte).as_deref() == Some(realm)
                && get(m, "client_id").map(texte).as_deref() == Some(client_id))
            .then(|| (i, m.clone()))
        })
        .ok_or_else(|| format!("{realm}/{client_id} absent du fichier"))
}

/// Clés d'une entrée que Keycloak ne dit jamais : conservées **à l'identique** (texte d'origine, commentaires compris), jamais régénérées.
const CLES_CONSERVEES: [&str; 8] = [
    "id",
    "realm",
    "client_id",
    "mode",
    "ressource",
    "injection",
    "rotation",
    "prerequis",
];

fn cle_de_ligne(l: &str, premiere: bool) -> Option<String> {
    let t = if premiere { l.strip_prefix("  - ")? } else { l };
    let ind = l.len() - l.trim_start().len();
    if !premiere && ind != 4 {
        return None;
    }
    if t.trim_start().starts_with('#') || t.trim_start().starts_with("- ") {
        return None;
    }
    let (k, _) = t.trim_start().split_once(':')?;
    Some(k.trim().trim_matches(|c| c == '\'' || c == '"').to_string())
}

/// Découpe un bloc d'entrée en segments `(clé, lignes)` : une clé de premier niveau et tout ce qui la suit, avec les commentaires qui la
/// précèdent immédiatement. `None` : forme non découpable (entrée en style flux sur une ligne).
fn segments<'a>(lignes: &[&'a str]) -> Option<Vec<(String, Vec<&'a str>)>> {
    let cles: Vec<(usize, String)> = lignes
        .iter()
        .enumerate()
        .filter_map(|(i, l)| cle_de_ligne(l, i == 0).map(|k| (i, k)))
        .collect();
    if cles.is_empty() || cles[0].0 != 0 {
        return None;
    }
    let mut debuts: Vec<usize> = cles.iter().map(|(i, _)| *i).collect();
    for n in 1..debuts.len() {
        let mut d = debuts[n];
        while d > debuts[n - 1] + 1 {
            let t = lignes[d - 1].trim_start();
            if t.starts_with('#') && lignes[d - 1].len() - t.len() <= 4 {
                d -= 1;
            } else {
                break;
            }
        }
        debuts[n] = d;
    }
    Some(
        cles.iter()
            .enumerate()
            .map(|(n, (_, k))| {
                let fin = debuts.get(n + 1).copied().unwrap_or(lignes.len());
                (k.clone(), lignes[debuts[n]..fin].to_vec())
            })
            .collect(),
    )
}

/// Remplace le **seul bloc** du `n`-ième client de `clients:` ; le reste du fichier est conservé octet pour octet. Dans le bloc, les clés
/// que Keycloak ne dit pas (`injection`, `rotation`, `prerequis`, `mode`, `ressource`, `id`…) et toute section dont la valeur n'a pas
/// changé gardent leur texte d'origine (formes, ordre, commentaires) ; seules les sections modifiées sont régénérées. Retourne aussi
/// `true` si des commentaires du bloc ont été perdus (sections régénérées).
pub fn remplacer_entree(
    texte_fichier: &str,
    index: usize,
    existant: &Mapping,
    nouvelle: &Mapping,
) -> Result<(String, bool), String> {
    let lignes: Vec<&str> = texte_fichier.lines().collect();
    let debut_clients = lignes
        .iter()
        .position(|l| l.trim_end() == "clients:")
        .ok_or("`clients:` introuvable (forme non prise en charge)")?;
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut starts: Vec<usize> = vec![];
    let mut fin_section = lignes.len();
    let mut indent_item: Option<usize> = None;
    for (i, l) in lignes.iter().enumerate().skip(debut_clients + 1) {
        let t = l.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if indent(l) == 0 && !t.starts_with("- ") {
            fin_section = i;
            break;
        }
        if t.starts_with("- ") {
            let n = *indent_item.get_or_insert(indent(l));
            if indent(l) == n {
                starts.push(i);
            }
        }
    }
    if indent_item != Some(2) {
        return Err("liste `clients:` indentée autrement que de 2 espaces : bloc non remplaçable automatiquement".into());
    }
    let debut = *starts
        .get(index)
        .ok_or("entrée introuvable dans le texte")?;
    let mut fin = starts.get(index + 1).copied().unwrap_or(fin_section);
    // les commentaires et lignes vides qui précèdent l'entrée suivante ne font pas partie du bloc
    while fin > debut + 1 {
        let t = lignes[fin - 1].trim_start();
        if t.is_empty() || t.starts_with('#') {
            fin -= 1;
        } else {
            break;
        }
    }
    let original: Vec<&str> = lignes[debut..fin].to_vec();
    let genere_txt = entree_en_liste(nouvelle.clone());
    let genere: Vec<&str> = genere_txt.lines().collect();
    let bloc: Vec<String> = match (segments(&original), segments(&genere)) {
        (Some(so), Some(sg)) => {
            let mut v = vec![];
            for (k, lg) in &sg {
                let cle = Y::String(k.clone());
                let identique =
                    existant.get(&cle).is_some() && existant.get(&cle) == nouvelle.get(&cle);
                let origine = so.iter().find(|(ko, _)| ko == k);
                match origine {
                    Some((_, lo)) if CLES_CONSERVEES.contains(&k.as_str()) || identique => {
                        v.extend(lo.iter().map(|l| l.to_string()))
                    }
                    _ => v.extend(lg.iter().map(|l| l.to_string())),
                }
            }
            // une clé conservée présente à l'origine mais absente du texte généré ne peut pas arriver (l'entrée est clonée) ; par sûreté
            // elle est réinsérée plutôt que perdue
            for (k, lo) in &so {
                if CLES_CONSERVEES.contains(&k.as_str()) && !sg.iter().any(|(kg, _)| kg == k) {
                    v.extend(lo.iter().map(|l| l.to_string()));
                }
            }
            v
        }
        _ => genere.iter().map(|l| l.to_string()).collect(),
    };
    let nb_comm = |l: &[&str]| l.iter().filter(|x| x.trim_start().starts_with('#')).count();
    let garde: Vec<&str> = bloc.iter().map(String::as_str).collect();
    let commentaires = nb_comm(&garde) < nb_comm(&original);
    let mut sortie: Vec<String> = lignes[..debut].iter().map(|l| l.to_string()).collect();
    sortie.extend(bloc.iter().cloned());
    sortie.extend(lignes[fin..].iter().map(|l| l.to_string()));
    let mut t = sortie.join("\n");
    if texte_fichier.ends_with('\n') {
        t.push('\n');
    }
    Ok((t, commentaires))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FICHIER: &str = "# en-tête\nversion: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    mode: observe\n    profil: web-confidentiel\n    urls:\n      racine: https://a.example.org\n      redirection: /cb\n    roles:\n      client:\n        - viewer\n        - ancien\n    representation:\n      attributes:\n        k1: 'v1'\n  # autre client\n  - id: b\n    realm: R\n    client_id: b\n    profil: service\n";

    fn y(t: &str) -> Mapping {
        serde_yaml::from_str(t).unwrap()
    }

    fn reprise() -> Mapping {
        y("id: a\nrealm: R\nclient_id: a\nmode: observe\nprofil: web-confidentiel\nurls:\n  racine: https://a.example.org\n  redirections:\n    - /cb\n    - /nouveau\nroles:\n  client:\n    - viewer\n    - nom: admin\n      description: Administrateur\nmappers:\n  - groupes:\n      name: groups\nrepresentation:\n  attributes:\n    k1: 'v2'\n")
    }

    #[test]
    fn detecte_ajouts_modifications_et_retraits() {
        let (_, e) = entree_existante(FICHIER, "R", "a").unwrap();
        let ecarts = comparer(&e, &reprise(), "a", &BTreeSet::new());
        let v: Vec<(String, GenreEcart)> =
            ecarts.iter().map(|x| (x.cle.clone(), x.genre)).collect();
        assert_eq!(
            v,
            vec![
                ("mappers|groups".into(), GenreEcart::Ajoute),
                ("representation.attributes|k1".into(), GenreEcart::Modifie),
                ("roles.client|admin".into(), GenreEcart::Ajoute),
                ("roles.client|ancien".into(), GenreEcart::Retire),
                ("urls.redirections|/nouveau".into(), GenreEcart::Ajoute),
            ]
        );
        // la redirection unique `redirection: /cb` et la liste `redirections: [/cb]` sont la même chose
        assert!(ecarts.iter().all(|x| x.element != "/cb"));
    }

    #[test]
    fn aucun_ecart_quand_tout_correspond() {
        let (_, e) = entree_existante(FICHIER, "R", "a").unwrap();
        assert!(comparer(&e, &e, "a", &BTreeSet::new()).is_empty());
    }

    #[test]
    fn les_sections_non_lues_ne_sont_ni_comparees_ni_proposees() {
        let (_, e) = entree_existante(FICHIER, "R", "a").unwrap();
        let ign: BTreeSet<String> =
            ["roles.client|".to_string(), "mappers|groups".to_string()].into();
        let ecarts = comparer(&e, &reprise(), "a", &ign);
        assert!(ecarts
            .iter()
            .all(|x| !x.section.starts_with("roles.") && x.section != "mappers"));
    }

    #[test]
    fn la_selection_partielle_ne_change_que_l_ecart_coche() {
        let (i, e) = entree_existante(FICHIER, "R", "a").unwrap();
        let r = reprise();
        let ecarts = comparer(&e, &r, "a", &BTreeSet::new());
        let n = appliquer(&e, &r, &["roles.client|ancien".to_string()], &ecarts).unwrap();
        let (t, comm) = remplacer_entree(FICHIER, i, &e, &n).unwrap();
        assert!(!comm);
        assert!(
            !t.contains("ancien")
                && t.contains("viewer")
                && t.contains("v1")
                && !t.contains("nouveau")
        );
        // le reste du fichier est conservé octet pour octet (en-tête, commentaire, autre client)
        assert!(t.starts_with("# en-tête\nversion: 1\nclients:\n"));
        assert!(t.contains(
            "  # autre client\n  - id: b\n    realm: R\n    client_id: b\n    profil: service\n"
        ));
        // un seul fichier, relisible, conforme à l'indentation des listes
        assert!(crate::keycloak::StackFile::from_yaml(&t).is_ok());
        assert!(
            crate::keycloak::violations_yamllint(&t).is_empty(),
            "{:?}",
            crate::keycloak::violations_yamllint(&t)
        );
    }

    #[test]
    fn tout_appliquer_aligne_l_entree_sur_keycloak() {
        let (i, e) = entree_existante(FICHIER, "R", "a").unwrap();
        let r = reprise();
        let ecarts = comparer(&e, &r, "a", &BTreeSet::new());
        let cles: Vec<String> = ecarts.iter().map(|x| x.cle.clone()).collect();
        let n = appliquer(&e, &r, &cles, &ecarts).unwrap();
        let (t, _) = remplacer_entree(FICHIER, i, &e, &n).unwrap();
        let (_, e2) = entree_existante(&t, "R", "a").unwrap();
        assert!(comparer(&e2, &r, "a", &BTreeSet::new()).is_empty(), "{t}");
        assert!(crate::keycloak::violations_yamllint(&t).is_empty());
        assert!(t.contains("description: Administrateur"));
    }

    #[test]
    fn les_roles_d_un_client_integre_sont_documentaires() {
        let (_, e) = entree_existante(FICHIER, "R", "a").unwrap();
        let ecarts = comparer(&e, &reprise(), "realm-management", &BTreeSet::new());
        assert!(ecarts
            .iter()
            .filter(|x| x.section == "roles.client")
            .all(|x| x.documentaire));
        assert!(ecarts
            .iter()
            .filter(|x| x.section != "roles.client")
            .all(|x| !x.documentaire));
    }

    #[test]
    fn la_section_injection_et_les_autres_cles_du_deployer_ne_sont_jamais_touchees() {
        let fichier = "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    profil: web-confidentiel\n    ressource: data2/a\n    rotation: 90j\n    injection:\n      - ressource: data2/a\n        variables: { A_SECRET: secret }\n    roles:\n      client:\n        - ancien\n";
        let (i, e) = entree_existante(fichier, "R", "a").unwrap();
        // Keycloak ne dit rien de ces clés (la reprise n'en produit jamais) : ni écart, ni modification, même en appliquant tout
        let r = y("id: a\nrealm: R\nclient_id: a\nprofil: web-confidentiel\nroles:\n  client:\n    - nouveau\n");
        let ecarts = comparer(&e, &r, "a", &BTreeSet::new());
        assert!(ecarts.iter().all(|x| x.section.starts_with("roles.")));
        let cles: Vec<String> = ecarts.iter().map(|x| x.cle.clone()).collect();
        let n = appliquer(&e, &r, &cles, &ecarts).unwrap();
        let (t, _) = remplacer_entree(fichier, i, &e, &n).unwrap();
        for garde in [
            "ressource: data2/a",
            "rotation: 90j",
            "injection:",
            "A_SECRET: secret",
        ] {
            assert!(t.contains(garde), "{garde} perdu :\n{t}");
        }
        assert!(t.contains("nouveau") && !t.contains("ancien"));
    }

    #[test]
    fn injection_avec_commentaires_et_formes_particulieres_reste_identique_octet_pour_octet() {
        let injection = "    # variables du client (ne pas toucher)\n    injection:\n      # une seule ressource\n      - ressource: data2/a\n        variables: { A_SECRET: secret, A_ID: client_id }  # flux\n      - ressources: [data2/b, data2/c]\n        variables:\n          # commentaire profond\n          B_SECRET: secret\n";
        let fichier = format!("version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    mode: observe\n    # rotation manuelle\n    rotation: 90j\n{injection}    roles:\n      client:\n        - ancien\n  - id: b\n    realm: R\n    client_id: b\n    profil: service\n");
        let (i, e) = entree_existante(&fichier, "R", "a").unwrap();
        let r = y("id: a\nrealm: R\nclient_id: a\nmode: observe\nroles:\n  client:\n    - nouveau\nrepresentation:\n  enabled: true\n");
        let ecarts = comparer(&e, &r, "a", &BTreeSet::new());
        assert!(ecarts.iter().all(|x| !x.section.contains("injection")));
        let cles: Vec<String> = ecarts.iter().map(|x| x.cle.clone()).collect();
        let n = appliquer(&e, &r, &cles, &ecarts).unwrap();
        let (t, _) = remplacer_entree(&fichier, i, &e, &n).unwrap();
        assert!(t.contains(injection), "injection modifiée :\n{t}");
        assert!(t.contains("    # rotation manuelle\n    rotation: 90j\n"));
        assert!(t.contains("nouveau") && !t.contains("ancien") && t.contains("enabled: true"));
        assert!(t.ends_with("  - id: b\n    realm: R\n    client_id: b\n    profil: service\n"));
        assert!(crate::keycloak::StackFile::from_yaml(&t).is_ok());
        assert!(
            crate::keycloak::violations_yamllint(&t).is_empty(),
            "{:?}",
            crate::keycloak::violations_yamllint(&t)
        );
    }

    #[test]
    fn une_cle_inconnue_est_refusee() {
        let (_, e) = entree_existante(FICHIER, "R", "a").unwrap();
        assert!(appliquer(&e, &reprise(), &["x|y".into()], &[]).is_err());
    }
}
