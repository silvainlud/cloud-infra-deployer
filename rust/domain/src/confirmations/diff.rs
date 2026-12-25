/// Diff unifié (contexte de 2 lignes) entre deux versions d'un fichier ; vide si identiques.
pub fn unified_diff(path: &str, before: &str, after: &str) -> String {
    if before == after {
        return String::new();
    }
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    // Plus longue sous-suite commune sur la partie qui diffère.
    let (n, m) = (ma.len(), mb.len());
    let mut t = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i][j] = if ma[i] == mb[j] {
                t[i + 1][j + 1] + 1
            } else {
                t[i + 1][j].max(t[i][j + 1])
            };
        }
    }
    // Lignes du diff : (marqueur, texte, ligne avant, ligne après).
    let mut rows: Vec<(char, &str)> = vec![];
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && ma[i] == mb[j] {
            rows.push((' ', ma[i]));
            i += 1;
            j += 1;
        } else if j < m && (i == n || t[i][j + 1] >= t[i + 1][j]) {
            rows.push(('+', mb[j]));
            j += 1;
        } else {
            rows.push(('-', ma[i]));
            i += 1;
        }
    }
    let ctx = 2usize;
    let mut all: Vec<(char, &str)> = a[..pre].iter().map(|l| (' ', *l)).collect();
    all.extend(rows);
    all.extend(a[a.len() - suf..].iter().map(|l| (' ', *l)));
    // Numéros de ligne avant/après pour chaque ligne.
    let mut pos = vec![];
    let (mut la, mut lb) = (1usize, 1usize);
    for (m, _) in &all {
        pos.push((la, lb));
        if *m != '+' {
            la += 1;
        }
        if *m != '-' {
            lb += 1;
        }
    }
    let changed: Vec<usize> = (0..all.len()).filter(|&k| all[k].0 != ' ').collect();
    // Regroupe les changements en blocs séparés par plus de 2×contexte lignes.
    let mut hunks: Vec<(usize, usize)> = vec![];
    for &k in &changed {
        let (s, e) = (k.saturating_sub(ctx), (k + ctx + 1).min(all.len()));
        match hunks.last_mut() {
            Some(h) if s <= h.1 => h.1 = h.1.max(e),
            _ => hunks.push((s, e)),
        }
    }
    let mut out = format!("--- a/{path}\n+++ b/{path}\n");
    for (s, e) in hunks {
        let na = all[s..e].iter().filter(|(m, _)| *m != '+').count();
        let nb = all[s..e].iter().filter(|(m, _)| *m != '-').count();
        out.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            pos[s].0, na, pos[s].1, nb
        ));
        for (m, l) in &all[s..e] {
            out.push(*m);
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}
