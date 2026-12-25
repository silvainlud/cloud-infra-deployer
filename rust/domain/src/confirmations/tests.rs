use super::*;

const MD: &str = "# Titre\n| a | DB (à confirmer) | x |\n| b | disque (SSD/HDD) à confirmer | y |\nTexte, à confirmer ; fin\nDeux : à confirmer et (à confirmer)\n";

#[test]
fn scans_each_mention_with_stable_ids() {
    let items = scan_file("BACKUPS.md", MD);
    assert_eq!(items.len(), 5);
    assert_eq!(items[0].line, 2);
    assert_eq!((items[3].line, items[4].line), (5, 5));
    let again = scan_file("BACKUPS.md", &format!("ajout\n{MD}"));
    assert_eq!(
        items.iter().map(|i| &i.id).collect::<Vec<_>>(),
        again.iter().map(|i| &i.id).collect::<Vec<_>>(),
        "les identifiants ne dépendent pas du numéro de ligne"
    );
    assert_eq!(items[0].kind, ItemKind::Mention);
}

#[test]
fn confirming_removes_the_marker_cleanly() {
    let items = scan_file("BACKUPS.md", MD);
    let all: Vec<_> = items
        .iter()
        .map(|i| (i.id.clone(), Decision::Confirme))
        .collect();
    let out = apply_decisions("BACKUPS.md", MD, &all).unwrap();
    assert_eq!(
        out,
        "# Titre\n| a | DB | x |\n| b | disque (SSD/HDD) | y |\nTexte ; fin\nDeux et\n"
    );
}

#[test]
fn infirming_replaces_the_marker() {
    let items = scan_file("BACKUPS.md", MD);
    let out = apply_decisions(
        "BACKUPS.md",
        MD,
        &[(items[0].id.clone(), Decision::Infirme)],
    )
    .unwrap();
    assert!(
        out.contains("| a | DB (infirmé : à corriger) | x |"),
        "{out}"
    );
    assert!(out.contains("disque (SSD/HDD) à confirmer"));
}

#[test]
fn two_mentions_on_one_line_are_independent() {
    let items = scan_file("BACKUPS.md", MD);
    let out = apply_decisions(
        "BACKUPS.md",
        MD,
        &[(items[4].id.clone(), Decision::Confirme)],
    )
    .unwrap();
    assert!(out.contains("Deux : à confirmer et\n"), "{out}");
    let out = apply_decisions(
        "BACKUPS.md",
        MD,
        &[(items[3].id.clone(), Decision::Confirme)],
    )
    .unwrap();
    assert!(out.contains("Deux et (à confirmer)\n"), "{out}");
}

const FLOWS: &str = "serveurs: {}\nflux:\n  - de: a/x\n    vers: b/y\n    ports: [443]\n    via: public\n    usage: Un\n    a_confirmer: true\n\n  # Autre\n  - de: a/x\n    vers: b/z\n    via: local\n    usage: Deux\n    a_confirmer: true\n  - de: a/x\n    vers: b/w\n    via: local\n";

#[test]
fn scans_flows_marked_to_confirm() {
    let items = scan_file(FLOWS_FILE, FLOWS);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].title, "a/x → b/y");
    assert_eq!(items[0].line, 8);
    assert_eq!(
        items[0].detail.as_deref(),
        Some("Un · via public, ports [443]")
    );
    assert_eq!(items[1].line, 15);
}

#[test]
fn confirming_a_flow_drops_only_the_marker_and_infirming_drops_the_flow() {
    let items = scan_file(FLOWS_FILE, FLOWS);
    let out = apply_decisions(
        FLOWS_FILE,
        FLOWS,
        &[(items[0].id.clone(), Decision::Confirme)],
    )
    .unwrap();
    assert!(out.contains("usage: Un\n\n"), "{out}");
    assert_eq!(out.matches("a_confirmer").count(), 1);
    let out = apply_decisions(
        FLOWS_FILE,
        FLOWS,
        &[(items[1].id.clone(), Decision::Infirme)],
    )
    .unwrap();
    assert!(
        !out.contains("b/z") && out.contains("b/w") && out.contains("# Autre"),
        "{out}"
    );
    let both = apply_decisions(
        FLOWS_FILE,
        FLOWS,
        &[
            (items[0].id.clone(), Decision::Infirme),
            (items[1].id.clone(), Decision::Confirme),
        ],
    )
    .unwrap();
    assert!(
        !both.contains("b/y") && both.contains("b/z") && !both.contains("a_confirmer"),
        "{both}"
    );
    assert!(both.ends_with("via: local\n"));
}

#[test]
fn missing_item_is_an_error() {
    let e = apply_decisions(
        "BACKUPS.md",
        MD,
        &[("mention:x:0:0".into(), Decision::Confirme)],
    )
    .unwrap_err();
    assert!(e.0.contains("n'existe plus"));
}

#[test]
fn diff_shows_changes_with_context() {
    let items = scan_file(FLOWS_FILE, FLOWS);
    let after = apply_decisions(
        FLOWS_FILE,
        FLOWS,
        &[(items[1].id.clone(), Decision::Infirme)],
    )
    .unwrap();
    let d = unified_diff(FLOWS_FILE, FLOWS, &after);
    assert!(
        d.starts_with("--- a/diagrammes/reseau.yaml\n+++ b/diagrammes/reseau.yaml\n@@"),
        "{d}"
    );
    assert!(
        d.contains("-    usage: Deux\n-    a_confirmer: true\n"),
        "{d}"
    );
    assert_eq!(
        d.lines()
            .filter(|l| l.starts_with('-') && !l.starts_with("---"))
            .count(),
        5,
        "{d}"
    );
    assert!(unified_diff("f", "a\n", "a\n").is_empty());
}
