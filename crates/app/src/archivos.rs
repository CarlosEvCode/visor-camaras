//! Fotos y carpetas donde se guarda lo que captura el usuario.

use anyhow::{Context as _, Result};
use camaras_core::grabador::{ahora, archivo_nuevo};
use gpui_kit::RenderImage;
use image::codecs::jpeg::JpegEncoder;
use std::{
    fs::{self, File},
    io::BufWriter,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const LENTES: [&str; 2] = ["esferica", "fija"];

/// `Camaras` dentro de la carpeta personal de imágenes o videos.
fn carpeta(clave: &str, comun: &str) -> Result<PathBuf> {
    let personal = std::env::home_dir().context("sin carpeta personal")?;
    let ajustes = fs::read_to_string(personal.join(".config/user-dirs.dirs")).unwrap_or_default();
    let elegida = ajustes.lines().find_map(|linea| {
        let valor = linea.trim().strip_prefix(clave)?.strip_prefix('=')?;
        let valor = valor.trim_matches('"');
        match valor.strip_prefix("$HOME/") {
            Some(resto) => Some(personal.join(resto)),
            None => Some(PathBuf::from(valor)).filter(|ruta| ruta.is_absolute()),
        }
    });
    let carpeta = elegida
        .unwrap_or_else(|| personal.join(comun))
        .join("Camaras");
    fs::create_dir_all(&carpeta)
        .with_context(|| format!("no se pudo crear {}", carpeta.display()))?;
    Ok(carpeta)
}

pub fn carpeta_de_videos() -> Result<PathBuf> {
    carpeta("XDG_VIDEOS_DIR", "Videos")
}

/// Guarda la última imagen de cada lente y devuelve la carpeta.
pub fn guardar_fotos(imagenes: [Option<Arc<RenderImage>>; 2]) -> Result<PathBuf> {
    let carpeta = carpeta("XDG_PICTURES_DIR", "Pictures")?;
    let fecha = ahora();
    for (imagen, lente) in imagenes.iter().zip(LENTES) {
        if let Some(imagen) = imagen {
            guardar(imagen, &archivo_nuevo(&carpeta, &fecha, lente, "jpg"))?;
        }
    }
    Ok(carpeta)
}

fn guardar(imagen: &RenderImage, ruta: &Path) -> Result<()> {
    let medidas = imagen.size(0);
    let bgra = imagen.as_bytes(0).context("imagen vacía")?;
    let rgb: Vec<u8> = bgra
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let archivo =
        File::create(ruta).with_context(|| format!("no se pudo crear {}", ruta.display()))?;
    JpegEncoder::new_with_quality(BufWriter::new(archivo), 92).encode(
        &rgb,
        medidas.width.0 as u32,
        medidas.height.0 as u32,
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(())
}
