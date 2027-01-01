//! Conversion d'un logo (PNG, JPEG, GIF, WebP, ICO, SVG) en PNG carré de 256 px au plus, fond transparent, proportions gardées.
//!
//! Une image matricielle n'est jamais agrandie (la toile carrée a pour côté son plus grand côté, plafonné à 256) ; un SVG est rendu à
//! 256 px. Les dimensions sont bornées AVANT le décodage complet. Le SVG est rendu sans script, sans texte (aucune police) et sans
//! ressource externe (aucune image liée : le moteur est compilé sans décodeur d'images).

use deployer_application::logos::{ConvertisseurLogo, PngLogo};
use deployer_domain::logos::COTE_MAX;
use image::{imageops, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use std::io::Cursor;

/// Plafond de chaque dimension lue dans l'en-tête, avant décodage.
const DIMENSION_MAX: u32 = 8192;
/// Plafond de pixels d'une image matricielle décodée.
const PIXELS_MAX: u64 = 16_000_000;

pub struct ConvertisseurPng;

impl ConvertisseurLogo for ConvertisseurPng {
    fn convertir(&self, source: &[u8]) -> Result<PngLogo, String> {
        convertir(source)
    }
}

pub fn convertir(source: &[u8]) -> Result<PngLogo, String> {
    let img = if est_svg(source) {
        rendre_svg(source)?
    } else {
        decoder_matriciel(source)?
    };
    let carre = sur_toile_carree(img);
    let mut sortie = Vec::new();
    carre
        .write_to(&mut Cursor::new(&mut sortie), ImageFormat::Png)
        .map_err(|_| "encodage PNG impossible".to_string())?;
    Ok(PngLogo {
        octets: sortie,
        largeur: carre.width(),
        hauteur: carre.height(),
    })
}

fn est_svg(o: &[u8]) -> bool {
    let t = String::from_utf8_lossy(&o[..o.len().min(1024)]).to_lowercase();
    let t = t.trim_start_matches('\u{feff}').trim_start();
    t.starts_with("<svg")
        || (t.starts_with("<?xml") && t.contains("<svg"))
        || t.starts_with("<!doctype svg")
}

fn decoder_matriciel(source: &[u8]) -> Result<RgbaImage, String> {
    let format = if source.starts_with(&[0, 0, 1, 0]) {
        ImageFormat::Ico
    } else {
        image::guess_format(source).map_err(|_| "format d'image non reconnu".to_string())?
    };
    if !matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Ico
    ) {
        return Err("format d'image non pris en charge".into());
    }
    let mut lecteur = ImageReader::with_format(Cursor::new(source), format);
    let mut limites = Limits::default();
    limites.max_image_width = Some(DIMENSION_MAX);
    limites.max_image_height = Some(DIMENSION_MAX);
    limites.max_alloc = Some(PIXELS_MAX * 4 * 2);
    lecteur.limits(limites);
    // dimensions de l'en-tête, avant tout décodage de pixels
    let (l, h) = ImageReader::with_format(Cursor::new(source), format)
        .into_dimensions()
        .map_err(|_| "image illisible".to_string())?;
    if l == 0
        || h == 0
        || l > DIMENSION_MAX
        || h > DIMENSION_MAX
        || u64::from(l) * u64::from(h) > PIXELS_MAX
    {
        return Err(format!("image trop grande ({l}×{h} px)"));
    }
    Ok(lecteur
        .decode()
        .map_err(|_| "image illisible".to_string())?
        .to_rgba8())
}

fn rendre_svg(source: &[u8]) -> Result<RgbaImage, String> {
    let texte = String::from_utf8_lossy(source);
    if texte.to_lowercase().contains("<script") {
        return Err("SVG refusé (contient un script)".into());
    }
    // `from_data_nested` : les images liées à un fichier ou une URL sont ignorées (jamais lues ni téléchargées)
    let arbre = resvg::usvg::Tree::from_data_nested(
        source,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .map_err(|_| "SVG illisible".to_string())?;
    let taille = arbre.size();
    let (l, h) = (taille.width(), taille.height());
    if !(l.is_finite() && h.is_finite()) || l <= 0.0 || h <= 0.0 {
        return Err("SVG sans dimensions".into());
    }
    let echelle = COTE_MAX as f32 / l.max(h);
    let largeur = ((l * echelle).round() as u32).clamp(1, COTE_MAX);
    let hauteur = ((h * echelle).round() as u32).clamp(1, COTE_MAX);
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(largeur, hauteur).ok_or("SVG : toile impossible")?;
    resvg::render(
        &arbre,
        resvg::tiny_skia::Transform::from_scale(largeur as f32 / l, hauteur as f32 / h),
        &mut pixmap.as_mut(),
    );
    let mut img = RgbaImage::new(largeur, hauteur);
    for (p, s) in img.pixels_mut().zip(pixmap.pixels()) {
        let c = s.demultiply();
        *p = Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok(img)
}

/// Réduit (jamais d'agrandissement) pour tenir dans 256 px puis centre sur une toile carrée transparente.
fn sur_toile_carree(img: RgbaImage) -> RgbaImage {
    let img = if img.width().max(img.height()) > COTE_MAX {
        let (l, h) = (img.width() as f64, img.height() as f64);
        let e = COTE_MAX as f64 / l.max(h);
        let nl = ((l * e).round() as u32).clamp(1, COTE_MAX);
        let nh = ((h * e).round() as u32).clamp(1, COTE_MAX);
        imageops::resize(&img, nl, nh, imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let cote = img.width().max(img.height());
    if img.width() == img.height() {
        return img;
    }
    let mut toile = RgbaImage::from_pixel(cote, cote, Rgba([0, 0, 0, 0]));
    imageops::overlay(
        &mut toile,
        &img,
        i64::from((cote - img.width()) / 2),
        i64::from((cote - img.height()) / 2),
    );
    toile
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn matrice(l: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(l, h, |x, y| {
            Rgba([(x % 256) as u8, (y % 256) as u8, 120, 255])
        })
    }

    pub fn encoder(img: &RgbaImage, f: ImageFormat) -> Vec<u8> {
        let mut v = vec![];
        match f {
            ImageFormat::Jpeg => image::DynamicImage::ImageRgba8(img.clone())
                .to_rgb8()
                .write_to(&mut Cursor::new(&mut v), f)
                .unwrap(),
            ImageFormat::Gif => {
                let mut e = image::codecs::gif::GifEncoder::new(&mut v);
                e.encode_frame(image::Frame::new(img.clone())).unwrap();
            }
            _ => img.write_to(&mut Cursor::new(&mut v), f).unwrap(),
        }
        v
    }

    fn lire(png: &PngLogo) -> RgbaImage {
        image::load_from_memory_with_format(&png.octets, ImageFormat::Png)
            .unwrap()
            .to_rgba8()
    }

    #[test]
    fn chaque_format_matriciel_donne_un_png_carre() {
        for (f, nom) in [
            (ImageFormat::Png, "png"),
            (ImageFormat::Jpeg, "jpeg"),
            (ImageFormat::Gif, "gif"),
            (ImageFormat::WebP, "webp"),
        ] {
            let src = encoder(&matrice(64, 32), f);
            let p = convertir(&src).unwrap_or_else(|e| panic!("{nom} : {e}"));
            assert_eq!(
                (p.largeur, p.hauteur),
                (64, 64),
                "{nom} : pas d'agrandissement, toile carrée"
            );
            let img = lire(&p);
            assert_eq!(img.dimensions(), (64, 64));
            assert_eq!(img.get_pixel(0, 0)[3], 0, "{nom} : marge transparente");
            assert!(img.get_pixel(32, 32)[3] > 0, "{nom} : image au centre");
        }
    }

    #[test]
    fn ico_avec_png_integre() {
        let png = encoder(&matrice(48, 48), ImageFormat::Png);
        let mut ico = vec![0, 0, 1, 0, 1, 0, 48, 48, 0, 0, 1, 0, 32, 0];
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(22u32.to_le_bytes());
        ico.extend(&png);
        let p = convertir(&ico).unwrap();
        assert_eq!((p.largeur, p.hauteur), (48, 48));
    }

    #[test]
    fn grande_image_reduite_a_256_proportions_gardees() {
        let p = convertir(&encoder(&matrice(1000, 500), ImageFormat::Png)).unwrap();
        assert_eq!((p.largeur, p.hauteur), (256, 256));
        let img = lire(&p);
        assert_eq!(
            img.get_pixel(128, 0)[3],
            0,
            "bandes transparentes en haut et en bas"
        );
        assert!(img.get_pixel(128, 128)[3] > 0);
        // carrée déjà < 256 : inchangée
        let p = convertir(&encoder(&matrice(100, 100), ImageFormat::Png)).unwrap();
        assert_eq!((p.largeur, p.hauteur), (100, 100));
    }

    #[test]
    fn svg_rendu_a_256_transparent() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20"><rect x="0" y="0" width="20" height="20" fill="#ff0000"/></svg>"##;
        let p = convertir(svg).unwrap();
        assert_eq!((p.largeur, p.hauteur), (256, 256));
        let img = lire(&p);
        assert_eq!(img.get_pixel(10, 5)[3], 0, "marge haute transparente");
        let c = img.get_pixel(60, 128);
        assert!(
            c[0] > 200 && c[1] < 40 && c[3] == 255,
            "rectangle rouge : {c:?}"
        );
        assert_eq!(img.get_pixel(200, 128)[3], 0, "moitié droite vide");
    }

    #[test]
    fn svg_sans_script_ni_ressource_externe() {
        let avec_script = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><script>alert(1)</script></svg>"#;
        assert!(convertir(avec_script).unwrap_err().contains("script"));
        // image liée (fichier local ou URL) : jamais chargée, le rendu reste vide
        let lie = br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><image href="/etc/hostname" width="10" height="10"/><image xlink:href="http://127.0.0.1:9/x.png" width="10" height="10"/></svg>"#;
        let img = lire(&convertir(lie).unwrap());
        assert!(img.pixels().all(|p| p[3] == 0));
    }

    #[test]
    fn refuse_illisible_et_trop_grand() {
        assert!(convertir(b"pas une image").is_err());
        assert!(convertir(b"<svg").is_err());
        // PNG dont l'en-tête annonce 20000×20000 : refusé avant le décodage des pixels
        let mut png = encoder(&matrice(2, 2), ImageFormat::Png);
        png[16..20].copy_from_slice(&20000u32.to_be_bytes());
        png[20..24].copy_from_slice(&20000u32.to_be_bytes());
        let e = convertir(&png).unwrap_err();
        assert!(e.contains("trop grande") || e.contains("illisible"), "{e}");
    }
}
