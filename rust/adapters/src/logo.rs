//! Logo d'un client Keycloak : l'URL déclarée est téléchargée puis remplacée par une data URI base64 (`data:<mime>;base64,…`).
//! Toute erreur (URL refusée, injoignable, trop grosse, pas une image) est renvoyée en texte : l'appelant journalise un avertissement
//! et laisse la valeur existante, sans bloquer la synchronisation.

use base64::Engine;
use std::time::Duration;

/// Taille maximale de l'image téléchargée.
pub const TAILLE_MAX: usize = 512 * 1024;

/// Client HTTP dédié : délai court, au plus 3 redirections.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .expect("client HTTP du logo")
}

/// `https://` obligatoire, sauf boucle locale (essais).
fn url_admise(brut: &str) -> Result<url::Url, String> {
    let u = url::Url::parse(brut).map_err(|_| "URL du logo illisible".to_string())?;
    let boucle = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    match u.scheme() {
        "https" => Ok(u),
        "http" if boucle => Ok(u),
        _ => Err("URL du logo refusée (https obligatoire)".into()),
    }
}

/// Type MIME d'après les premiers octets (PNG, JPEG, GIF, WebP, ICO, SVG).
fn mime_detecte(o: &[u8]) -> Option<&'static str> {
    if o.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if o.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if o.starts_with(b"GIF87a") || o.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if o.len() > 12 && &o[..4] == b"RIFF" && &o[8..12] == b"WEBP" {
        Some("image/webp")
    } else if o.starts_with(&[0, 0, 1, 0]) {
        Some("image/x-icon")
    } else {
        let t = String::from_utf8_lossy(&o[..o.len().min(1024)]).to_lowercase();
        let t = t.trim_start_matches('\u{feff}').trim_start();
        (t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg")))
            .then_some("image/svg+xml")
    }
}

/// Échec d'un téléchargement : `Absent` (404) est définitif, `Autre` peut être passager.
pub enum Echec {
    Absent,
    Autre(String),
}

/// Télécharge `url` et renvoie la data URI. Une valeur déjà en `data:` est renvoyée telle quelle (jamais ré-encodée).
pub async fn vers_data_uri(http: &reqwest::Client, source: &str) -> Result<String, String> {
    telecharger(http, source).await.map_err(|e| match e {
        Echec::Absent => "logo : statut 404".to_string(),
        Echec::Autre(m) => m,
    })
}

async fn telecharger(http: &reqwest::Client, source: &str) -> Result<String, Echec> {
    if source.starts_with("data:") {
        return Ok(source.to_string());
    }
    let octets = telecharger_http(http, source).await?;
    data_uri_depuis_octets(&octets).map_err(Echec::Autre)
}

/// Octets de l'image (`data:` décodée, ou URL téléchargée) : mêmes contrôles que `vers_data_uri` (https, 512 Ko, signature, SVG sans script).
pub async fn octets_du_logo(http: &reqwest::Client, source: &str) -> Result<Vec<u8>, String> {
    let o = if source.starts_with("data:") {
        octets_de_data_uri(source)?
    } else {
        telecharger_http(http, source).await.map_err(|e| match e {
            Echec::Absent => "logo : statut 404".to_string(),
            Echec::Autre(m) => m,
        })?
    };
    data_uri_depuis_octets(&o)?;
    Ok(o)
}

/// Octets d'une data URI base64 (`data:<mime>;base64,…`), bornés à `TAILLE_MAX`.
pub fn octets_de_data_uri(data: &str) -> Result<Vec<u8>, String> {
    let (entete, charge) = data
        .strip_prefix("data:")
        .and_then(|d| d.split_once(','))
        .ok_or("logo : data URI illisible")?;
    if !entete.ends_with(";base64") {
        return Err("logo : data URI non base64".into());
    }
    if charge.len() > TAILLE_MAX * 4 / 3 + 8 {
        return Err(format!("logo trop gros (plus de {} Ko)", TAILLE_MAX / 1024));
    }
    let o = base64::engine::general_purpose::STANDARD
        .decode(charge.trim())
        .map_err(|_| "logo : data URI illisible".to_string())?;
    if o.len() > TAILLE_MAX {
        return Err(format!("logo trop gros (plus de {} Ko)", TAILLE_MAX / 1024));
    }
    Ok(o)
}

async fn telecharger_http(http: &reqwest::Client, source: &str) -> Result<Vec<u8>, Echec> {
    let url = url_admise(source).map_err(Echec::Autre)?;
    let mut r = http
        .get(url)
        .send()
        .await
        .map_err(|_| Echec::Autre("logo injoignable".to_string()))?;
    if r.status().as_u16() == 404 {
        return Err(Echec::Absent);
    }
    if !r.status().is_success() {
        return Err(Echec::Autre(format!(
            "logo : statut {}",
            r.status().as_u16()
        )));
    }
    let ct = r
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if !ct.starts_with("image/") {
        return Err(Echec::Autre(format!(
            "logo : type {ct:?} refusé (image/* attendu)"
        )));
    }
    if r.content_length().is_some_and(|n| n > TAILLE_MAX as u64) {
        return Err(Echec::Autre(format!(
            "logo trop gros (plus de {} Ko)",
            TAILLE_MAX / 1024
        )));
    }
    let mut octets = Vec::new();
    while let Some(morceau) = r
        .chunk()
        .await
        .map_err(|_| Echec::Autre("logo : lecture interrompue".to_string()))?
    {
        octets.extend_from_slice(&morceau);
        if octets.len() > TAILLE_MAX {
            return Err(Echec::Autre(format!(
                "logo trop gros (plus de {} Ko)",
                TAILLE_MAX / 1024
            )));
        }
    }
    Ok(octets)
}

/// Data URI d'une image déjà lue : type reconnu par les premiers octets, SVG avec script refusé.
pub fn data_uri_depuis_octets(octets: &[u8]) -> Result<String, String> {
    let mime = mime_detecte(octets).ok_or("logo : contenu non reconnu comme image")?;
    if mime == "image/svg+xml"
        && String::from_utf8_lossy(octets)
            .to_lowercase()
            .contains("<script")
    {
        return Err("logo SVG refusé (contient un script)".into());
    }
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(octets)
    ))
}

/// Fichier `icon.<ext>` d'un dossier du dépôt (même ordre d'extensions que l'interface) : `(source, data URI)` avec la source
/// `stack:<dossier>#<empreinte>`, qui change quand l'image change. `None` : absent, trop gros, illisible ou hors du dépôt.
fn icone_du_dossier(base: &std::path::Path, dossier: &std::path::Path) -> Option<(String, String)> {
    use sha2::{Digest, Sha256};
    for ext in ["svg", "png", "webp", "jpg", "jpeg", "gif", "ico"] {
        let Ok(fichier) = std::fs::canonicalize(base.join(dossier).join(format!("icon.{ext}")))
        else {
            continue;
        };
        let ok = fichier.starts_with(base)
            && std::fs::metadata(&fichier)
                .is_ok_and(|m| m.is_file() && m.len() <= TAILLE_MAX as u64);
        let Some(octets) = ok.then(|| std::fs::read(&fichier).ok()).flatten() else {
            continue;
        };
        let data = data_uri_depuis_octets(&octets).ok()?;
        let h: String = Sha256::digest(&octets)
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect();
        return Some((format!("stack:{}#{h}", dossier.display()), data));
    }
    None
}

/// `(source, data URI)` d'un fichier `icon.*`.
pub type IconeFichier = (String, String);

/// Icône propre de la stack et icône héritée du plus proche dossier parent qui en a une (jamais le niveau serveur), comme l'interface.
/// Chemin invalide (`..`, dossier caché) : aucune des deux.
pub fn icones_de_stack(
    racine: &std::path::Path,
    stack: &str,
) -> (Option<IconeFichier>, Option<IconeFichier>) {
    use std::path::Component;
    let rel = std::path::Path::new(stack);
    if !rel
        .components()
        .all(|c| matches!(c, Component::Normal(n) if !n.to_string_lossy().starts_with('.')))
    {
        return (None, None);
    }
    let base = racine.join("src");
    let base = std::fs::canonicalize(if base.is_dir() {
        base
    } else {
        racine.to_path_buf()
    });
    let Ok(base) = base else {
        return (None, None);
    };
    let segments: Vec<_> = rel.components().collect();
    let propre = (segments.len() >= 2)
        .then(|| icone_du_dossier(&base, rel))
        .flatten();
    let heritee = (2..segments.len()).rev().find_map(|n| {
        icone_du_dossier(&base, &segments[..n].iter().collect::<std::path::PathBuf>())
    });
    (propre, heritee)
}

/// Sources acceptables du logo par défaut d'une stack, sans réseau (la première est celle affichée dans l'écart du plan) : l'icône
/// propre seule si elle existe ; sinon chaque nom selfh.st candidat (`selfhst:<nom>`), l'icône héritée, puis `selfhst:-` (rien trouvé).
pub fn sources_icone(racine: &std::path::Path, stack: &str) -> Vec<String> {
    let (propre, heritee) = icones_de_stack(racine, stack);
    if let Some((s, _)) = propre {
        return vec![s];
    }
    deployer_domain::keycloak::noms_icone_selfhst(stack)
        .into_iter()
        .map(|n| format!("selfhst:{n}"))
        .chain(heritee.map(|(s, _)| s))
        .chain(std::iter::once(SOURCE_AUCUNE.to_string()))
        .collect()
}

/// Source mémorisée quand ni `icon.*` ni selfh.st n'ont de logo pour la stack (le plan la juge conforme : pas de nouvelle recherche).
pub const SOURCE_AUCUNE: &str = "selfhst:-";

/// Résultat de la résolution du logo par défaut d'une stack.
pub enum Resolu {
    /// Logo trouvé : source à mémoriser et data URI.
    Logo(String, String),
    /// Rien nulle part : on mémorise `selfhst:-` sans poser de logo.
    Aucun,
    /// Échec passager (réseau, type refusé…) : rien n'est écrit, le plan signalera encore l'écart.
    Incertain(String),
}

/// Résolution de l'interface : `icon.*` de la stack, puis selfh.st (noms candidats dans l'ordre, un 404 passe au suivant), puis
/// `icon.*` du parent. `cdn` : base des icônes selfh.st.
pub async fn resoudre_logo_stack(
    http: &reqwest::Client,
    racine: &std::path::Path,
    stack: &str,
    cdn: &str,
) -> Resolu {
    let (propre, heritee) = icones_de_stack(racine, stack);
    if let Some((s, d)) = propre {
        return Resolu::Logo(s, d);
    }
    let mut incertain = None;
    for nom in deployer_domain::keycloak::noms_icone_selfhst(stack) {
        match telecharger(http, &format!("{cdn}/{nom}.svg")).await {
            Ok(d) => return Resolu::Logo(format!("selfhst:{nom}"), d),
            Err(Echec::Absent) => {}
            Err(Echec::Autre(m)) => incertain = Some(m),
        }
    }
    if let Some((s, d)) = heritee {
        return Resolu::Logo(s, d);
    }
    match incertain {
        Some(m) => Resolu::Incertain(m),
        None => Resolu::Aucun,
    }
}

/// Source du logo d'un client posé à la main dans Keycloak (sans `deployer.logo.source`).
pub const SOURCE_MANUEL: &str = "keycloak:manuel";

/// Image source d'un client pour la publication S3 : même résolution que l'écriture de `logoUri`, sans la dupliquer.
/// 1. logo posé à la main dans Keycloak (sans `deployer.logo.source`), prioritaire pour un client observé ou sans `logoUri` déclaré ;
/// 2. `logoUri` déclaré (déjà converti dans Keycloak quand la source correspond : pas de second téléchargement) ;
/// 3. logo par défaut de la stack (valeur déjà écrite dans Keycloak, sinon `resoudre_logo_stack` : `icon.*`, selfh.st, `icon.*` du parent).
///
/// `Ok(None)` : aucune image nulle part. `Err` : résolution impossible pour l'instant (réseau, image refusée).
pub async fn resoudre_source(
    http: &reqwest::Client,
    racine: Option<&std::path::Path>,
    cdn: &str,
    cible: &deployer_application::logos::CibleLogo,
    kc: Option<&deployer_application::keycloak::LogoKeycloak>,
) -> Result<Option<deployer_application::logos::SourceLogo>, String> {
    use deployer_application::logos::SourceLogo;
    let fait = |octets: Vec<u8>, source: &str| {
        Ok(Some(SourceLogo {
            octets,
            source: source.to_string(),
        }))
    };
    if let Some(k) = kc.filter(|k| k.source.is_none() && (cible.observe || cible.declare.is_none()))
    {
        return fait(octets_du_logo(http, &k.valeur).await?, SOURCE_MANUEL);
    }
    if let Some(decl) = cible.declare.as_deref() {
        let deja =
            kc.filter(|k| k.source.as_deref() == Some(decl) && k.valeur.starts_with("data:"));
        let octets = match deja {
            Some(k) => octets_du_logo(http, &k.valeur).await?,
            None => octets_du_logo(http, decl).await?,
        };
        let libelle = if decl.starts_with("data:") {
            "declare:data"
        } else {
            decl
        };
        return fait(octets, libelle);
    }
    if let Some((k, s)) = kc.and_then(|k| Some((k, k.source.as_deref()?))) {
        if s != SOURCE_AUCUNE && k.valeur.starts_with("data:") {
            return fait(octets_du_logo(http, &k.valeur).await?, s);
        }
    }
    let (Some(racine), Some(stack)) = (racine, cible.stack.as_deref()) else {
        return Ok(None);
    };
    match resoudre_logo_stack(http, racine, stack, cdn).await {
        Resolu::Logo(source, data) => fait(octets_de_data_uri(&data)?, &source),
        Resolu::Aucun => Ok(None),
        Resolu::Incertain(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::header, routing::get, Router};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nxxxx";

    async fn serveur() -> String {
        let app = Router::new()
            .route(
                "/ok.png",
                get(|| async { ([(header::CONTENT_TYPE, "image/png")], PNG) }),
            )
            .route(
                "/logo.svg",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
                        "<svg xmlns='x'/>",
                    )
                }),
            )
            .route(
                "/page.html",
                get(|| async { ([(header::CONTENT_TYPE, "text/html")], "<html>") }),
            )
            .route(
                "/faux.png",
                get(|| async { ([(header::CONTENT_TYPE, "image/png")], "pas une image") }),
            )
            .route(
                "/script.svg",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "image/svg+xml")],
                        "<svg><script>1</script></svg>",
                    )
                }),
            )
            .route(
                "/gros.png",
                get(|| async {
                    let mut v = PNG.to_vec();
                    v.resize(TAILLE_MAX + 1, 0);
                    ([(header::CONTENT_TYPE, "image/png")], v)
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{a}")
    }

    #[tokio::test]
    async fn png_et_svg_deviennent_une_data_uri() {
        let b = serveur().await;
        let h = client();
        let png = vers_data_uri(&h, &format!("{b}/ok.png")).await.unwrap();
        assert_eq!(
            png,
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(PNG)
            )
        );
        let svg = vers_data_uri(&h, &format!("{b}/logo.svg")).await.unwrap();
        assert!(svg.starts_with("data:image/svg+xml;base64,"));
    }

    #[tokio::test]
    async fn une_data_uri_n_est_pas_reencodee() {
        let d = "data:image/png;base64,AAAA";
        assert_eq!(vers_data_uri(&client(), d).await.unwrap(), d);
    }

    #[tokio::test]
    async fn refuse_type_contenu_taille_script_et_erreurs() {
        let b = serveur().await;
        let h = client();
        for (chemin, motif) in [
            ("page.html", "refusé"),
            ("faux.png", "non reconnu"),
            ("gros.png", "trop gros"),
            ("script.svg", "script"),
            ("absent.png", "statut 404"),
        ] {
            let e = vers_data_uri(&h, &format!("{b}/{chemin}"))
                .await
                .unwrap_err();
            assert!(e.contains(motif), "{chemin} : {e}");
        }
        assert!(vers_data_uri(&h, "http://exemple.org/l.png")
            .await
            .unwrap_err()
            .contains("https"));
        assert!(vers_data_uri(&h, "http://127.0.0.1:9/l.png")
            .await
            .unwrap_err()
            .contains("injoignable"));
    }

    #[test]
    fn icones_propre_et_heritee_jamais_hors_depot() {
        let d = tempfile::tempdir().unwrap();
        let s = d.path().join("src/data2/app/sub");
        std::fs::create_dir_all(&s).unwrap();
        std::fs::write(d.path().join("src/data2/app/icon.png"), PNG).unwrap();
        let (propre, heritee) = icones_de_stack(d.path(), "data2/app/sub");
        assert!(propre.is_none());
        let (src, data) = heritee.unwrap();
        assert!(src.starts_with("stack:data2/app#") && data.starts_with("data:image/png;base64,"));
        std::fs::write(s.join("icon.svg"), "<svg/>").unwrap();
        assert!(icones_de_stack(d.path(), "data2/app/sub")
            .0
            .unwrap()
            .1
            .starts_with("data:image/svg+xml"));
        assert_eq!(icones_de_stack(d.path(), "../x/y"), (None, None));
        std::fs::write(d.path().join("src/data2/icon.png"), PNG).unwrap();
        assert_eq!(
            icones_de_stack(d.path(), "data2/autre"),
            (None, None),
            "pas d'icône au niveau du serveur"
        );
    }

    #[tokio::test]
    async fn repli_selfhst_apres_icon_et_avant_le_parent() {
        let b = serveur().await; // sert /ok.png… : on s'en sert comme « CDN » avec des noms de fichier .svg
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("src/data2/paperless")).unwrap();
        let h = client();
        // « paperless-ngx.svg » absent (404) puis « paperless.svg » absent : rien nulle part
        assert!(matches!(
            resoudre_logo_stack(&h, d.path(), "data2/paperless", &b).await,
            Resolu::Aucun
        ));
        // icon.* propre : prioritaire, aucun téléchargement
        std::fs::write(d.path().join("src/data2/paperless/icon.png"), PNG).unwrap();
        assert!(
            matches!(resoudre_logo_stack(&h, d.path(), "data2/paperless", "http://127.0.0.1:9").await, Resolu::Logo(s, _) if s.starts_with("stack:data2/paperless#"))
        );
        // CDN injoignable et pas d'icône : incertain, jamais « aucun »
        assert!(matches!(
            resoudre_logo_stack(&h, d.path(), "data2/immich", "http://127.0.0.1:9").await,
            Resolu::Incertain(_)
        ));
        // sources acceptables pour le plan
        assert_eq!(
            sources_icone(d.path(), "data2/immich"),
            ["selfhst:immich", "selfhst:-"]
        );
    }

    // --- résolution de la source publiée sur S3 ---------------------------------------------------------------------------

    use deployer_application::keycloak::LogoKeycloak;
    use deployer_application::logos::CibleLogo;

    fn cible(declare: Option<&str>, stack: Option<&str>, observe: bool) -> CibleLogo {
        CibleLogo {
            realm: "r".into(),
            client_id: "c".into(),
            declare: declare.map(String::from),
            stack: stack.map(String::from),
            observe,
        }
    }
    fn data(o: &[u8]) -> String {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(o)
        )
    }

    #[tokio::test]
    async fn source_logo_manuel_prioritaire_sur_la_stack() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("src/data2/app")).unwrap();
        std::fs::write(
            d.path().join("src/data2/app/icon.png"),
            b"\x89PNG\r\n\x1a\nSTACK",
        )
        .unwrap();
        let manuel = LogoKeycloak {
            valeur: data(PNG),
            source: None,
        };
        let s = resoudre_source(
            &client(),
            Some(d.path()),
            "http://127.0.0.1:9",
            &cible(None, Some("data2/app"), false),
            Some(&manuel),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            (s.octets.as_slice(), s.source.as_str()),
            (PNG, SOURCE_MANUEL)
        );
        // un client observé : le logo manuel l'emporte même sur un logoUri déclaré (jamais écrit dans Keycloak)
        let s = resoudre_source(
            &client(),
            None,
            "",
            &cible(Some("https://exemple.org/l.png"), None, true),
            Some(&manuel),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(s.source, SOURCE_MANUEL);
    }

    #[tokio::test]
    async fn source_declaree_sans_second_telechargement_quand_keycloak_l_a_deja() {
        let b = serveur().await;
        let url = format!("{b}/ok.png");
        // Keycloak porte déjà la conversion de cette source : aucun accès réseau (l'URL serait injoignable)
        let kc = LogoKeycloak {
            valeur: data(b"\x89PNG\r\n\x1a\nDEJA"),
            source: Some("http://127.0.0.1:9/x.png".into()),
        };
        let s = resoudre_source(
            &client(),
            None,
            "",
            &cible(Some("http://127.0.0.1:9/x.png"), None, false),
            Some(&kc),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(s.octets, b"\x89PNG\r\n\x1a\nDEJA");
        // source changée : téléchargée
        let s = resoudre_source(
            &client(),
            None,
            "",
            &cible(Some(&url), None, false),
            Some(&kc),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            (s.octets.as_slice(), s.source.as_str()),
            (PNG, url.as_str())
        );
        // logoUri déclaré en data URI
        let s = resoudre_source(
            &client(),
            None,
            "",
            &cible(Some(&data(PNG)), None, false),
            None,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            (s.octets.as_slice(), s.source.as_str()),
            (PNG, "declare:data")
        );
        // déclaré mais illisible : erreur, jamais « sans image »
        assert!(resoudre_source(
            &client(),
            None,
            "",
            &cible(Some(&format!("{b}/faux.png")), None, false),
            None
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn source_par_defaut_de_la_stack_puis_rien() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("src/data2/paperless")).unwrap();
        let sans = cible(None, Some("data2/paperless"), false);
        // rien nulle part (selfh.st sans cet icône) : aucune image
        let b = serveur().await;
        assert!(resoudre_source(&client(), Some(d.path()), &b, &sans, None)
            .await
            .unwrap()
            .is_none());
        // CDN injoignable et pas d'icône : incertain, jamais « aucune image »
        assert!(
            resoudre_source(&client(), Some(d.path()), "http://127.0.0.1:9", &sans, None)
                .await
                .is_err()
        );
        // icon.* de la stack
        std::fs::write(
            d.path().join("src/data2/paperless/icon.png"),
            b"\x89PNG\r\n\x1a\nSTACK",
        )
        .unwrap();
        let s = resoudre_source(&client(), Some(d.path()), "http://127.0.0.1:9", &sans, None)
            .await
            .unwrap()
            .unwrap();
        assert!(s.source.starts_with("stack:data2/paperless#") && s.octets.ends_with(b"STACK"));
        // valeur écrite par le deployer dans Keycloak (source mémorisée) : relue sans recherche
        let kc = LogoKeycloak {
            valeur: data(PNG),
            source: Some("selfhst:app".into()),
        };
        let s = resoudre_source(&client(), None, "", &cible(None, None, false), Some(&kc))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (s.octets.as_slice(), s.source.as_str()),
            (PNG, "selfhst:app")
        );
        // « aucun logo » mémorisé (`selfhst:-`) : pas d'image
        let kc = LogoKeycloak {
            valeur: String::new(),
            source: Some(SOURCE_AUCUNE.into()),
        };
        assert!(
            resoudre_source(&client(), None, "", &cible(None, None, false), Some(&kc))
                .await
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn data_uri_decodee_et_bornee() {
        assert_eq!(octets_de_data_uri(&data(PNG)).unwrap(), PNG);
        assert!(octets_de_data_uri("data:image/png,xxx").is_err());
        assert!(octets_de_data_uri("data:image/png;base64,%%%").is_err());
        let gros = format!("data:image/png;base64,{}", "A".repeat(TAILLE_MAX * 2));
        assert!(octets_de_data_uri(&gros).unwrap_err().contains("trop gros"));
    }
}
