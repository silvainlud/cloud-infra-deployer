//! Modèle de `diagrammes/reseau.yaml` du dépôt cloud-infra.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    Tailnet,
    Public,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Storage {
    Stockage,
    SansStockage,
}

/// Un port est numérique (`5432`) ou nommé (`tailscale0`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Port {
    Number(u16),
    Name(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flow {
    pub de: String,
    pub vers: String,
    #[serde(default)]
    pub ports: Vec<Port>,
    pub via: Via,
    #[serde(default)]
    pub usage: String,
    #[serde(default)]
    pub a_confirmer: bool,
    #[serde(default)]
    pub sans_proxy: bool,
    #[serde(default)]
    pub ports_internes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkDiagram {
    #[serde(default)]
    pub serveurs: BTreeMap<String, String>,
    #[serde(default)]
    pub proxy: String,
    #[serde(default)]
    pub bases: BTreeMap<String, Storage>,
    #[serde(default)]
    pub externes: BTreeMap<String, String>,
    #[serde(default)]
    pub flux: Vec<Flow>,
}

impl NetworkDiagram {
    pub fn from_yaml(text: &str) -> Result<Self, String> {
        serde_yaml::from_str(text).map_err(|e| format!("reseau.yaml illisible : {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ports_numeric_and_named() {
        let d = NetworkDiagram::from_yaml(
            "serveurs: {a: a.example}\nflux:\n  - de: a/x\n    vers: a/y\n    ports: [5432, tailscale0]\n    via: local\n",
        )
        .unwrap();
        assert_eq!(
            d.flux[0].ports,
            vec![Port::Number(5432), Port::Name("tailscale0".into())]
        );
        assert_eq!(d.flux[0].via, Via::Local);
        assert!(!d.flux[0].a_confirmer);
    }

    #[test]
    fn rejects_unknown_via() {
        assert!(NetworkDiagram::from_yaml("flux:\n  - {de: a, vers: b, via: wifi}\n").is_err());
    }
}
