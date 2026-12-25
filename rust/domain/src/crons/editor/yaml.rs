//! Édition ciblée d'un fichier YAML : la valeur existante est remplacée sur place (le reste du fichier reste octet pour octet
//! identique) ; un chemin manquant est créé en fin de bloc du parent, à l'indentation du fichier. Sous-ensemble pris en charge :
//! blocs mapping et séquence, scalaires sur une ligne (nus ou entre guillemets, y compris dans un mapping en ligne). Création dans
//! un mapping ou une séquence en ligne (`{}` / `[]`), alias sur le chemin, bloc littéral ou scalaire multiligne : refusés.

use super::{eol, lines, split_eol};
use crate::crons::paths::{segments_yaml, YamlSegment};
use crate::crons::targets::Write;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::{Marker, TScalarStyle};

#[derive(Debug, Clone)]
enum Node {
    Scalar {
        value: String,
        style: TScalarStyle,
        line: usize,
        col: usize,
        anchored: bool,
    },
    Map(Vec<(Node, Node)>),
    Seq(Vec<Node>),
    Alias,
}

enum Frame {
    Map(Vec<(Node, Node)>, Option<Node>),
    Seq(Vec<Node>),
}

#[derive(Default)]
struct Builder {
    stack: Vec<Frame>,
    root: Option<Node>,
    documents: usize,
}

impl Builder {
    fn put(&mut self, n: Node) {
        match self.stack.last_mut() {
            Some(Frame::Seq(v)) => v.push(n),
            Some(Frame::Map(items, key)) => match key.take() {
                Some(k) => items.push((k, n)),
                None => *key = Some(n),
            },
            None => self.root = Some(n),
        }
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, ev: Event, m: Marker) {
        match ev {
            Event::DocumentStart => self.documents += 1,
            Event::Scalar(value, style, anchor, _) => self.put(Node::Scalar {
                value,
                style,
                line: m.line(),
                col: m.col(),
                anchored: anchor != 0,
            }),
            Event::Alias(_) => self.put(Node::Alias),
            Event::MappingStart(..) => self.stack.push(Frame::Map(vec![], None)),
            Event::SequenceStart(..) => self.stack.push(Frame::Seq(vec![])),
            Event::MappingEnd => {
                if let Some(Frame::Map(items, _)) = self.stack.pop() {
                    self.put(Node::Map(items));
                }
            }
            Event::SequenceEnd => {
                if let Some(Frame::Seq(items)) = self.stack.pop() {
                    self.put(Node::Seq(items));
                }
            }
            _ => {}
        }
    }
}

fn is_empty_null(n: &Node) -> bool {
    matches!(n, Node::Scalar { value, style: TScalarStyle::Plain, .. } if value.is_empty())
}

/// Position (ligne 1-based, colonne 0-based) du premier descendant scalaire d'un nœud.
fn first_pos(n: &Node) -> Option<(usize, usize)> {
    match n {
        Node::Scalar { line, col, .. } => Some((*line, *col)),
        Node::Map(items) => items.first().and_then(|(k, _)| first_pos(k)),
        Node::Seq(items) => items.first().and_then(first_pos),
        Node::Alias => None,
    }
}

enum Found<'a> {
    /// Le chemin existe.
    Node(&'a Node),
    /// Le chemin existe jusqu'à `container` ; `rest` reste à créer.
    Missing {
        container: &'a Node,
        rest: &'a [YamlSegment],
    },
    /// Une valeur vide (`a:`) devait recevoir un enfant : clé qui la porte.
    Empty {
        key: &'a Node,
        rest: &'a [YamlSegment],
    },
}

fn descend<'a>(root: &'a Node, segs: &'a [YamlSegment]) -> Result<Found<'a>, String> {
    let (mut n, mut holder): (&Node, Option<&Node>) = (root, None);
    for (i, s) in segs.iter().enumerate() {
        if matches!(n, Node::Alias) {
            return Err("alias YAML sur le chemin : non pris en charge".into());
        }
        if is_empty_null(n) && i > 0 {
            return Ok(Found::Empty {
                key: holder.ok_or("racine vide")?,
                rest: &segs[i..],
            });
        }
        match s {
            YamlSegment::Index(idx) => {
                let Node::Seq(items) = n else {
                    return Err(format!("[{idx}] : la valeur n'est pas une séquence"));
                };
                if *idx < items.len() {
                    n = &items[*idx];
                    holder = None;
                } else if *idx == items.len() {
                    return Ok(Found::Missing {
                        container: n,
                        rest: &segs[i..],
                    });
                } else {
                    return Err(format!(
                        "indice [{idx}] hors de la séquence ({} éléments)",
                        items.len()
                    ));
                }
            }
            YamlSegment::Key(k) => {
                let Node::Map(items) = n else {
                    return Err(format!("{k:?} : la valeur parente n'est pas un mapping"));
                };
                let found = items
                    .iter()
                    .rev()
                    .find(|(key, _)| matches!(key, Node::Scalar { value, .. } if value == k));
                match found {
                    None => {
                        return Ok(Found::Missing {
                            container: n,
                            rest: &segs[i..],
                        })
                    }
                    Some((key, v)) => {
                        n = v;
                        holder = Some(key);
                    }
                }
            }
        }
    }
    if matches!(n, Node::Alias) {
        return Err("alias YAML sur le chemin : non pris en charge".into());
    }
    if let (true, Some(h)) = (is_empty_null(n), holder) {
        // valeur vide existante : traitée par l'appelant via la clé
        return Ok(Found::Empty { key: h, rest: &[] });
    }
    Ok(Found::Node(n))
}

/// Pas d'indentation du fichier (premier niveau indenté d'un mapping), 2 par défaut.
fn indentation(s: &str) -> usize {
    for l in s.split('\n') {
        let t = l.trim_start_matches(' ');
        let n = l.len() - t.len();
        if n > 0 && !t.is_empty() && !t.starts_with('#') && !t.starts_with('-') {
            if (2..=8).contains(&n) {
                return n;
            }
            break;
        }
    }
    2
}

/// Un scalaire texte qui se relit comme chaîne : nu s'il n'a rien d'ambigu, sinon entre guillemets simples.
fn scalar(v: &str) -> String {
    let lower = v.to_lowercase();
    let plain_chars = v
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_./:@%+=,~-".contains(c));
    let first_ok = v
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '/');
    let numeric_like =
        v.chars().all(|c| c.is_ascii_digit() || "_.:+-".contains(c)) || v.parse::<f64>().is_ok();
    let date_like = v.len() >= 10
        && v.as_bytes()[..4].iter().all(u8::is_ascii_digit)
        && v.as_bytes()[4] == b'-';
    let reserved = [
        "true", "false", "yes", "no", "on", "off", "y", "n", "null", "~", "nan", "inf",
    ]
    .contains(&lower.as_str())
        || lower.starts_with("0x")
        || lower.starts_with("0o");
    if plain_chars && first_ok && !numeric_like && !date_like && !reserved && !v.ends_with(':') {
        v.to_string()
    } else {
        format!("'{}'", v.replace('\'', "''"))
    }
}

/// Une chaîne qui se relit comme chaîne en écriture nue (sert à décider si une valeur nue identique est déjà « la bonne »).
fn plain_reads_as_string(v: &str) -> bool {
    scalar(v) == v
}

fn render(segs: &[YamlSegment], value: &str, pad: &str, unit: &str) -> Vec<String> {
    match &segs[0] {
        YamlSegment::Key(k) => {
            if segs.len() == 1 {
                vec![format!("{pad}{k}: {}", scalar(value))]
            } else {
                let mut out = vec![format!("{pad}{k}:")];
                out.extend(render(&segs[1..], value, &format!("{pad}{unit}"), unit));
                out
            }
        }
        YamlSegment::Index(_) => {
            if segs.len() == 1 {
                vec![format!("{pad}- {}", scalar(value))]
            } else {
                let inner_pad = format!("{pad}  ");
                let mut out = render(&segs[1..], value, &inner_pad, unit);
                out[0] = format!("{pad}- {}", &out[0][inner_pad.len()..]);
                out
            }
        }
    }
}

fn indent_of(l: &str) -> usize {
    l.len() - l.trim_start_matches(' ').len()
}

/// Index de la dernière ligne du bloc commencé à la ligne `start` (0-based) : les lignes vides et les commentaires de fin de bloc
/// n'en font pas partie.
fn block_last(ls: &[&str], start: usize, indent: usize, dashes: bool) -> usize {
    let mut last = start;
    for (i, l) in ls.iter().enumerate().skip(start + 1) {
        let (text, _) = split_eol(l);
        let t = text.trim_start_matches([' ', '\t']);
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let ind = indent_of(text);
        let in_block = if dashes {
            ind > indent || (ind == indent && (t == "-" || t.starts_with("- ")))
        } else {
            ind >= indent
        };
        if !in_block {
            break;
        }
        last = i;
    }
    last
}

/// Insère `new` (sans fin de ligne) après la ligne `after` (0-based).
fn insert_after(content: &str, after: usize, new: &[String]) -> String {
    let ls = lines(content);
    let e = eol(content);
    let mut out = String::new();
    for (i, l) in ls.iter().enumerate() {
        out.push_str(l);
        if i == after {
            if !l.ends_with('\n') {
                out.push_str(e);
            }
            for n in new {
                out.push_str(n);
                out.push_str(e);
            }
        }
    }
    if after + 1 >= ls.len() && !out.ends_with(e) {
        // la dernière ligne insérée ne doit pas être suivie d'un reste : la fin de fichier d'origine n'avait pas de saut de ligne
    }
    out
}

/// Remplace sur place le texte d'un scalaire écrit sur une seule ligne.
fn replace_inline(
    content: &str,
    line: usize,
    col: usize,
    style: TScalarStyle,
    current: &str,
    value: &str,
) -> Result<String, String> {
    let cant = || {
        "valeur existante non remplaçable sur place (scalaire multiligne, bloc littéral ou étiquette)".to_string()
    };
    let mut ls: Vec<String> = lines(content).iter().map(|s| s.to_string()).collect();
    let l = ls.get(line - 1).ok_or_else(cant)?.clone();
    let (text, e) = split_eol(&l);
    let r: Vec<char> = text.chars().collect();
    let start = col;
    if start >= r.len() {
        return Err(cant());
    }
    let (end, new): (usize, String) = match style {
        TScalarStyle::DoubleQuoted => {
            if r[start] != '"' {
                return Err(cant());
            }
            let mut end = None;
            let mut i = start + 1;
            while i < r.len() {
                if r[i] == '\\' {
                    i += 1;
                } else if r[i] == '"' {
                    end = Some(i + 1);
                    break;
                }
                i += 1;
            }
            (
                end.ok_or_else(cant)?,
                format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")),
            )
        }
        TScalarStyle::SingleQuoted => {
            if r[start] != '\'' {
                return Err(cant());
            }
            let mut end = None;
            let mut i = start + 1;
            while i < r.len() {
                if r[i] == '\'' {
                    if i + 1 < r.len() && r[i + 1] == '\'' {
                        i += 2;
                        continue;
                    }
                    end = Some(i + 1);
                    break;
                }
                i += 1;
            }
            (
                end.ok_or_else(cant)?,
                format!("'{}'", value.replace('\'', "''")),
            )
        }
        TScalarStyle::Plain => {
            let rest: String = r[start..].iter().collect();
            let mut raw = rest.as_str();
            if let Some(i) = raw.find(" #") {
                raw = &raw[..i];
            }
            let mut raw = raw.trim_end_matches([' ', '\t']);
            if raw != current {
                // dans un mapping ou une séquence en ligne, le scalaire s'arrête au séparateur
                if let Some(i) = raw.find([',', ']', '}']) {
                    raw = raw[..i].trim_end_matches([' ', '\t']);
                }
                if raw != current {
                    return Err(cant());
                }
            }
            (start + raw.chars().count(), scalar(value))
        }
        _ => return Err(cant()),
    };
    let before: String = r[..start].iter().collect();
    let after: String = r[end..].iter().collect();
    ls[line - 1] = format!("{before}{new}{after}{e}");
    Ok(ls.concat())
}

pub(super) fn write(content: &str, w: &Write) -> Result<(String, bool), String> {
    let segs = segments_yaml(&w.path)?;
    let mut builder = Builder::default();
    Parser::new_from_str(content)
        .load(&mut builder, true)
        .map_err(|e| format!("YAML illisible : {e}"))?;
    if builder.documents > 1 {
        return Err("un seul document YAML est attendu".into());
    }
    let unit = " ".repeat(indentation(content));
    let Some(root) = builder.root.as_ref().filter(|_| builder.documents == 1) else {
        // fichier vide ou réduit à des commentaires
        let new = render(&segs, &w.value, "", &unit);
        let e = eol(content);
        let mut out = content.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(e);
        }
        for l in new {
            out.push_str(&l);
            out.push_str(e);
        }
        return Ok((out, true));
    };
    if is_empty_null(root) {
        return Err("document YAML vide".into());
    }
    let ls = lines(content);
    match descend(root, &segs)? {
        Found::Node(n) => match n {
            Node::Scalar { value, style, line, col, anchored } => {
                if *anchored {
                    return Err("ancre YAML sur la valeur : non pris en charge".into());
                }
                let is_string = *style != TScalarStyle::Plain || plain_reads_as_string(value);
                if *value == w.value && is_string {
                    return Ok((content.to_string(), false));
                }
                Ok((replace_inline(content, *line, *col, *style, value, &w.value)?, true))
            }
            _ => Err("la valeur existante n'est pas un scalaire (mapping ou séquence) : refus de l'écraser".into()),
        },
        Found::Empty { key, rest } => {
            let Node::Scalar { value: kv, style: ks, line, col, .. } = key else { return Err("clé illisible".into()) };
            if rest.is_empty() {
                // « b: » : la valeur s'ajoute après les deux-points, le commentaire éventuel est conservé
                let text = split_eol(ls[line - 1]).0;
                let chars: Vec<char> = text.chars().collect();
                let key_len = kv.chars().count() + if matches!(ks, TScalarStyle::Plain) { 0 } else { 2 };
                let colon = (col + key_len..chars.len()).find(|i| chars[*i] == ':').ok_or("clé illisible")?;
                let before: String = chars[..=colon].iter().collect();
                let after: String = chars[colon + 1..].iter().collect();
                let mut all: Vec<String> = ls.iter().map(|s| s.to_string()).collect();
                all[line - 1] = format!("{before} {}{after}{}", scalar(&w.value), split_eol(ls[line - 1]).1);
                return Ok((all.concat(), true));
            }
            let pad = " ".repeat(col + unit.len());
            let new = render(rest, &w.value, &pad, &unit);
            Ok((insert_after(content, line - 1, &new), true))
        }
        Found::Missing { container, rest } => {
            let (line, col) = first_pos(container).ok_or("conteneur en ligne vide : création non prise en charge")?;
            let text = split_eol(ls[line - 1]).0;
            let chars: Vec<char> = text.chars().collect();
            let before: String = chars[..col.min(chars.len())].iter().collect();
            let prev = before.trim_end().chars().last();
            if matches!(prev, Some('{' | '[' | ',')) {
                return Err("création dans un mapping ou une séquence en ligne : non prise en charge".into());
            }
            match container {
                Node::Map(_) => {
                    let indent = col;
                    let last = block_last(&ls, line - 1, indent, false);
                    let new = render(rest, &w.value, &" ".repeat(indent), &unit);
                    Ok((insert_after(content, last, &new), true))
                }
                Node::Seq(_) => {
                    // le tiret précède le premier élément sur sa ligne
                    let dash = before.rfind('-').ok_or("séquence illisible")?;
                    let indent = before[..dash].chars().count();
                    let last = block_last(&ls, line - 1, indent, true);
                    let new = render(rest, &w.value, &" ".repeat(indent), &unit);
                    Ok((insert_after(content, last, &new), true))
                }
                _ => Err("chemin incompatible avec la structure du fichier".into()),
            }
        }
    }
}
