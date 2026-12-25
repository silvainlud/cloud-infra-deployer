use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub nom: String,
    pub uuid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Res {
    pub uuid: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub nom: String,
}

/// Contenu complet d'un `.coolify.yaml` (schéma `docs/schemas/coolify-lien.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkDoc {
    pub version: u32,
    pub serveur: String,
    pub coolify: String,
    pub projet: Named,
    pub environnement: Named,
    pub ressources: BTreeMap<String, Res>,
}

impl LinkDoc {
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_yaml::from_str(text).map_err(|e| format!(".coolify.yaml illisible : {e}"))
    }
}

/// Texte d'un `.coolify.yaml` dans le style des fichiers existants (une ligne par ressource, ordre stable).
pub fn render(d: &LinkDoc) -> String {
    let q = |s: &str| {
        // Valeurs simples en clair ; sinon entre guillemets (YAML scalaire sûr).
        if !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.'))
            && !s.starts_with(' ')
            && !s.ends_with(' ')
            && !matches!(s, "true" | "false" | "null" | "yes" | "no" | "on" | "off")
            && s.parse::<f64>().is_err()
        {
            s.to_string()
        } else {
            format!("{:?}", s)
        }
    };
    let mut out = format!(
        "version: {}\nserveur: {}\ncoolify: {}\nprojet: {{ nom: {}, uuid: {} }}\nenvironnement: {{ nom: {}, uuid: {} }}\nressources:\n",
        d.version,
        q(&d.serveur),
        q(&d.coolify),
        q(&d.projet.nom),
        q(&d.projet.uuid),
        q(&d.environnement.nom),
        q(&d.environnement.uuid)
    );
    for (k, r) in &d.ressources {
        let key = if k == "." { ".".to_string() } else { q(k) };
        out.push_str(&format!(
            "  {key}: {{ uuid: {}, type: {}, nom: {} }}\n",
            q(&r.uuid),
            q(&r.kind),
            q(&r.nom)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "version: 1\nserveur: data2\ncoolify: infra\nprojet: { nom: Backup, uuid: axqrrfgefaghhrmigiraewgy }\nenvironnement: { nom: production, uuid: cmi11iklq8avflennchrohyt }\nressources:\n  databasus: { uuid: cmyc4nyyyu01bwk3tndedhwc, type: application, nom: databasus }\n  zerobyte: { uuid: 8uzmzojhsm7ot4ac5bovg4vp, type: application, nom: zerobyte }\n";

    #[test]
    fn rendering_a_parsed_file_reproduces_the_repository_style_byte_for_byte() {
        assert_eq!(render(&LinkDoc::parse(SAMPLE).unwrap()), SAMPLE);
    }

    #[test]
    fn unknown_keys_and_missing_fields_are_refused_like_the_schema() {
        assert!(LinkDoc::parse(&SAMPLE.replace("version: 1", "version: 1\nextra: 1")).is_err());
        assert!(LinkDoc::parse("version: 1\nserveur: a\n").is_err());
    }

    #[test]
    fn awkward_values_are_quoted() {
        let mut d = LinkDoc::parse(SAMPLE).unwrap();
        d.projet.nom = "Hub: Silvain (prod)".into();
        let t = render(&d);
        assert!(t.contains(r#"nom: "Hub: Silvain (prod)""#));
        assert_eq!(LinkDoc::parse(&t).unwrap(), d);
    }
}
