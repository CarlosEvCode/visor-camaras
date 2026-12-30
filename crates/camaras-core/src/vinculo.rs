//! Un "vínculo": los datos para acceder a una cámara, en un código corto que
//! se copia de una computadora a otra. No incluye la IP: esa se busca en la red.

use anyhow::{Context as _, Result, ensure};

const PREFIJO: &str = "VISORCAM1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vinculo {
    pub id: String,
    pub clave: String,
    pub nombre: String,
}

impl Vinculo {
    /// `VISORCAM1:<id>:<clave>:<nombre en base64url>`
    pub fn codificar(&self) -> String {
        format!(
            "{PREFIJO}:{}:{}:{}",
            self.id,
            self.clave,
            base64url(self.nombre.as_bytes())
        )
    }

    pub fn decodificar(texto: &str) -> Result<Self> {
        let texto = texto.trim();
        let partes: Vec<_> = texto.split(':').collect();
        ensure!(
            partes.len() == 4 && partes[0] == PREFIJO,
            "ese no es un código de cámara válido"
        );
        let id = partes[1].to_owned();
        let clave = partes[2].to_owned();
        ensure!(
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()),
            "el identificador del código es inválido"
        );
        ensure!(
            clave.len() == 32 && clave.bytes().all(|b| b.is_ascii_hexdigit()),
            "la clave del código es inválida"
        );
        let nombre = String::from_utf8(desde_base64url(partes[3])?)
            .context("el nombre del código es inválido")?;
        Ok(Self { id, clave, nombre })
    }
}

const ALFABETO: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url(datos: &[u8]) -> String {
    let mut salida = String::new();
    for trozo in datos.chunks(3) {
        let mut n = 0u32;
        for i in 0..3 {
            n |= u32::from(trozo.get(i).copied().unwrap_or(0)) << (16 - 8 * i);
        }
        for i in 0..trozo.len() + 1 {
            salida.push(ALFABETO[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    salida
}

fn desde_base64url(texto: &str) -> Result<Vec<u8>> {
    let valor = |b: u8| ALFABETO.iter().position(|&a| a == b);
    let mut bits = 0u32;
    let mut cuenta = 0;
    let mut salida = Vec::new();
    for b in texto.bytes() {
        let v = valor(b).with_context(|| "el código tiene un carácter inválido")?;
        bits = bits << 6 | v as u32;
        cuenta += 6;
        if cuenta >= 8 {
            cuenta -= 8;
            salida.push((bits >> cuenta) as u8);
        }
    }
    Ok(salida)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        let v = Vinculo {
            id: "12345678901".into(),
            clave: "0123456789ABCDEF0123456789ABCDEF".into(),
            nombre: "Cámara del taller".into(),
        };
        let codigo = v.codificar();
        assert!(codigo.starts_with("VISORCAM1:12345678901:"));
        assert_eq!(Vinculo::decodificar(&codigo).unwrap(), v);
        // Tolera espacios al pegar.
        assert_eq!(Vinculo::decodificar(&format!("  {codigo}\n")).unwrap(), v);
    }

    #[test]
    fn rechaza_codigos_malos() {
        assert!(Vinculo::decodificar("hola").is_err());
        assert!(Vinculo::decodificar("VISORCAM1:abc:FE24:x").is_err());
        assert!(Vinculo::decodificar("VISORCAM1:123:tooshort:").is_err());
    }

    #[test]
    fn nombre_vacio() {
        let v = Vinculo {
            id: "1".into(),
            clave: "0".repeat(32),
            nombre: String::new(),
        };
        assert_eq!(Vinculo::decodificar(&v.codificar()).unwrap(), v);
    }
}
