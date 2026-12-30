//! Exportar la vinculación de esta PC e importarla en otra, por un código corto.

use anyhow::{Context as _, Result};
use camaras_core::{red, vinculo::Vinculo};
use std::{fs, path::PathBuf};

fn carpeta() -> Result<PathBuf> {
    let carpeta = std::env::home_dir()
        .context("sin carpeta personal")?
        .join(".config/camara");
    fs::create_dir_all(&carpeta)?;
    Ok(carpeta)
}

/// Lee la cámara ya configurada en esta PC y devuelve su código para copiar.
pub fn exportar() -> Result<String> {
    let c = carpeta()?;
    let url = fs::read_to_string(c.join("hd.m3u")).context(
        "esta computadora todavía no tiene una cámara configurada; no hay nada que exportar",
    )?;
    let clave = url
        .trim()
        .rsplit('/')
        .next()
        .and_then(|cola| cola.strip_suffix("_0"))
        .context("la configuración de la cámara está dañada")?
        .to_owned();
    let id = fs::read_to_string(c.join("id"))
        .context("falta el identificador de la cámara")?
        .trim()
        .to_owned();
    let nombre = fs::read_to_string(c.join("nombre"))
        .map(|n| n.trim().to_owned())
        .unwrap_or_default();
    Ok(Vinculo { id, clave, nombre }.codificar())
}

/// Escribe en esta PC la cámara de un código, buscando su IP en la red.
pub fn importar(texto: &str) -> Result<String> {
    let vinculo = Vinculo::decodificar(texto)?;
    let credencial = camaras_core::control::Credencial {
        clave: vinculo.clave.clone(),
        id: vinculo.id.clone(),
    };
    let equipo = red::localizar(&credencial).context(
        "no encontré esa cámara en esta red; conéctala al mismo router y vuelve a intentar",
    )?;
    let c = carpeta()?;
    guardar(
        &c.join("hd.m3u"),
        &format!("rtsp://{equipo}:554/{}_0\n", vinculo.clave),
    )?;
    guardar(
        &c.join("sd.m3u"),
        &format!("rtsp://{equipo}:554/{}_1\n", vinculo.clave),
    )?;
    guardar(&c.join("id"), &format!("{}\n", vinculo.id))?;
    if !vinculo.nombre.is_empty() {
        guardar(&c.join("nombre"), &format!("{}\n", vinculo.nombre))?;
    }
    Ok(equipo)
}

/// Escribe un archivo solo legible por el usuario (contiene la clave).
fn guardar(ruta: &std::path::Path, contenido: &str) -> Result<()> {
    fs::write(ruta, contenido).with_context(|| format!("no pude escribir {}", ruta.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(ruta, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Atiende `exportar` / `importar` desde la línea de órdenes. Devuelve true si manejó una.
pub fn desde_args() -> Result<bool> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("exportar") => {
            let codigo = exportar()?;
            println!("Código de tu cámara (cópialo en la otra computadora):\n\n  {codigo}\n");
            println!("En la otra PC ejecuta `visor-camaras importar` y pégalo ahí.");
            println!("Lleva la clave de la cámara: trátalo como una contraseña.");
            Ok(true)
        }
        Some("importar") => {
            // Preguntarlo evita que la clave quede en el historial de la terminal.
            let texto = match args.next() {
                Some(texto) => texto,
                None => {
                    println!("Pega el código de la cámara (VISORCAM1:…) y pulsa Enter:");
                    let mut linea = String::new();
                    std::io::stdin().read_line(&mut linea)?;
                    linea
                }
            };
            println!("Buscando la cámara en la red…");
            let equipo = importar(&texto)?;
            println!("Cámara vinculada y encontrada en {equipo}. Ya puedes abrir el visor.");
            Ok(true)
        }
        Some("--version") => {
            println!("Visor de cámaras {}", env!("CARGO_PKG_VERSION"));
            Ok(true)
        }
        _ => Ok(false),
    }
}
