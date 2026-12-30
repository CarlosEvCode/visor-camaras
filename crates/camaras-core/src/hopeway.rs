//! Cámaras Hopeway (probado con la IPC-SY10).
//!
//! Usan RTSP sobre TCP, con una clave secreta en la ruta: `/<clave>_0` en HD y
//! `/<clave>_1` en SD. Mandan sus dos lentes en una sola pista H.264, así que
//! hay que separarlos por su tiempo: los del esférico son múltiplos de 64 y los
//! del fijo caen siempre 32 más allá.

use anyhow::{Context as _, Result, bail, ensure};
use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpStream, ToSocketAddrs as _},
    time::Duration,
};

pub const PUERTO_CONTROL: u16 = 51503;
const PUERTO_RTSP: u16 = 554;
const CANAL_SONIDO: u8 = 2;
const INICIO: [u8; 4] = [0, 0, 0, 1];
/// Bit del tiempo RTP que indica el lente.
const LENTE_FIJO: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Calidad {
    Hd,
    Sd,
}

impl Calidad {
    pub fn medidas(self) -> (u32, u32) {
        match self {
            Self::Hd => (1920, 1080),
            Self::Sd => (640, 360),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lente {
    Esferico,
    Fijo,
}

/// Un cuadro comprimido, con lo necesario para decodificarlo.
pub struct Cuadro {
    pub lente: Lente,
    pub datos: Vec<u8>,
    /// Reloj de 90 kHz.
    pub tiempo: u32,
    pub clave: bool,
}

pub enum Dato {
    Cuadro(Cuadro),
    /// Ley A, 8 kHz.
    Sonido(Vec<u8>),
}

/// SPS y PPS de un lente, en base64 y separados por una coma.
fn parametros(texto: &str) -> Result<Vec<u8>> {
    let mut salida = Vec::new();
    for parte in texto.split(',').take(2) {
        salida.extend(INICIO);
        salida.extend(base64(parte).context("parámetros de video inválidos")?);
    }
    Ok(salida)
}

fn base64(texto: &str) -> Option<Vec<u8>> {
    let (mut salida, mut acumulado, mut bits) = (Vec::new(), 0u32, 0);
    for letra in texto.trim().trim_end_matches('=').bytes() {
        let valor = match letra {
            b'A'..=b'Z' => letra - b'A',
            b'a'..=b'z' => letra - b'a' + 26,
            b'0'..=b'9' => letra - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acumulado = (acumulado << 6) | u32::from(valor);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            salida.push((acumulado >> bits) as u8);
        }
    }
    Some(salida)
}

/// Junta los paquetes RTP y reparte los cuadros entre los dos lentes.
pub struct Separador {
    parametros: [Vec<u8>; 2],
    listos: [bool; 2],
    nal: Vec<u8>,
    secuencia: Option<u16>,
    pub perdidos: u64,
}

impl Separador {
    pub fn new(parametros: [Vec<u8>; 2]) -> Self {
        Self {
            parametros,
            listos: [false; 2],
            nal: Vec::new(),
            secuencia: None,
            perdidos: 0,
        }
    }

    /// SPS y PPS de un lente, para guardarlos en una grabación.
    pub fn parametros(&self, lente: Lente) -> &[u8] {
        &self.parametros[usize::from(lente == Lente::Fijo)]
    }

    pub fn paquete(&mut self, rtp: &[u8]) -> Option<Cuadro> {
        if rtp.len() < 14 {
            return None;
        }
        let secuencia = u16::from_be_bytes([rtp[2], rtp[3]]);
        if let Some(anterior) = self.secuencia {
            self.perdidos += u64::from(secuencia.wrapping_sub(anterior).wrapping_sub(1));
        }
        self.secuencia = Some(secuencia);
        let tiempo = u32::from_be_bytes([rtp[4], rtp[5], rtp[6], rtp[7]]);
        let datos = rtp.get(12 + 4 * usize::from(rtp[0] & 15)..)?;
        let (&primero, resto) = datos.split_first()?;
        if primero & 31 != 28 {
            return self.nal(tiempo, datos);
        }
        // Fragmento de un cuadro más grande (FU-A).
        let (&cabecera, trozo) = resto.split_first()?;
        if cabecera & 0x80 != 0 {
            self.nal.clear();
            self.nal.push(primero & 0xe0 | cabecera & 31);
        }
        self.nal.extend_from_slice(trozo);
        if cabecera & 0x40 == 0 {
            return None;
        }
        let nal = std::mem::take(&mut self.nal);
        self.nal(tiempo, &nal)
    }

    fn nal(&mut self, tiempo: u32, nal: &[u8]) -> Option<Cuadro> {
        let mut datos = Vec::with_capacity(nal.len() + 128);
        let fijo = tiempo & LENTE_FIJO != 0;
        match nal.first()? & 31 {
            5 => {
                self.listos[usize::from(fijo)] = true;
                datos.extend_from_slice(&self.parametros[usize::from(fijo)]);
            }
            1 => {}
            _ => return None,
        }
        if !self.listos[usize::from(fijo)] {
            return None;
        }
        datos.extend(INICIO);
        datos.extend_from_slice(nal);
        Some(Cuadro {
            lente: if fijo { Lente::Fijo } else { Lente::Esferico },
            datos,
            tiempo,
            clave: nal[0] & 31 == 5,
        })
    }
}

struct Respuesta {
    cabeceras: Vec<(String, String)>,
    cuerpo: String,
}

impl Respuesta {
    fn cabecera(&self, nombre: &str) -> Option<&str> {
        let (_, valor) = self.cabeceras.iter().find(|(n, _)| n == nombre)?;
        Some(valor)
    }
}

pub struct Sesion {
    lector: BufReader<TcpStream>,
    pedidos: u32,
    /// Modo de visión nocturna y giro de la imagen al conectar.
    pub luz: Option<u8>,
    pub girada: Option<bool>,
    pub separador: Separador,
}

impl Sesion {
    pub fn abrir(equipo: &str, clave: &str, calidad: Calidad) -> Result<Self> {
        let direccion = (equipo, PUERTO_RTSP)
            .to_socket_addrs()?
            .next()
            .context("dirección inválida")?;
        let conexion = TcpStream::connect_timeout(&direccion, Duration::from_secs(3))
            .with_context(|| format!("la cámara no responde en {equipo}"))?;
        conexion.set_read_timeout(Some(Duration::from_secs(8)))?;
        conexion.set_nodelay(true)?;
        let mut sesion = Self {
            lector: BufReader::with_capacity(64 * 1024, conexion),
            pedidos: 0,
            luz: None,
            girada: None,
            separador: Separador::new(Default::default()),
        };
        let canal = match calidad {
            Calidad::Hd => 0,
            Calidad::Sd => 1,
        };
        let ruta = format!("rtsp://{equipo}:{PUERTO_RTSP}/{clave}_{canal}");
        let descripcion = sesion.pedir("DESCRIBE", &ruta, "")?;
        let preparada = sesion.pedir(
            "SETUP",
            &format!("{ruta}/trackID=0"),
            "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n",
        )?;
        let id = preparada.cabecera("session").context("sin sesión")?;
        sesion.pedir(
            "SETUP",
            &format!("{ruta}/trackID=1"),
            &format!("Transport: RTP/AVP/TCP;unicast;interleaved=2-3\r\nSession: {id}\r\n"),
        )?;
        let inicio = sesion.pedir(
            "PLAY",
            &ruta,
            &format!("Range: npt=0.000-\r\nSession: {id}\r\n"),
        )?;
        let (_, resto) = descripcion
            .cuerpo
            .split_once("sprop-parameter-sets=")
            .context("la cámara no describió su video")?;
        let esferico = resto.split([';', '\r', '\n']).next().unwrap_or_default();
        let fijo = match (inicio.cabecera("second_sps"), inicio.cabecera("second_pps")) {
            (Some(sps), Some(pps)) => format!("{sps},{pps}"),
            _ => esferico.to_owned(),
        };
        sesion.luz = inicio.cabecera("light_mode").and_then(|v| v.parse().ok());
        sesion.girada = inicio.cabecera("reverse_type").map(|v| v != "0");
        sesion.separador = Separador::new([parametros(esferico)?, parametros(&fijo)?]);
        Ok(sesion)
    }

    fn pedir(&mut self, metodo: &str, ruta: &str, extra: &str) -> Result<Respuesta> {
        self.pedidos += 1;
        let pedido = format!(
            "{metodo} {ruta} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: Rtsp/0.1\r\n{extra}\r\n",
            self.pedidos
        );
        self.lector.get_mut().write_all(pedido.as_bytes())?;
        let estado = self.linea()?;
        let mut respuesta = Respuesta {
            cabeceras: Vec::new(),
            cuerpo: String::new(),
        };
        loop {
            let linea = self.linea()?;
            if linea.is_empty() {
                break;
            }
            if let Some((nombre, valor)) = linea.split_once(':') {
                respuesta
                    .cabeceras
                    .push((nombre.to_lowercase(), valor.trim().to_owned()));
            }
        }
        if estado.split(' ').nth(1) != Some("200") {
            bail!("la cámara rechazó la conexión ({estado}); quizá cambió su clave");
        }
        if let Some(largo) = respuesta.cabecera("content-length") {
            let largo: usize = largo.parse()?;
            ensure!(largo < 64 * 1024, "respuesta demasiado grande");
            let mut cuerpo = vec![0; largo];
            self.lector.read_exact(&mut cuerpo)?;
            respuesta.cuerpo = String::from_utf8_lossy(&cuerpo).into_owned();
        }
        Ok(respuesta)
    }

    fn linea(&mut self) -> Result<String> {
        let mut linea = Vec::new();
        let leidos = self
            .lector
            .by_ref()
            .take(8192)
            .read_until(b'\n', &mut linea)?;
        ensure!(leidos > 0, "la cámara cerró la conexión");
        Ok(String::from_utf8_lossy(&linea).trim().to_owned())
    }

    /// Para enviar voz a la cámara por esta misma conexión.
    pub fn voz(&self) -> Result<Voz> {
        let conexion = self.lector.get_ref().try_clone()?;
        conexion.set_write_timeout(Some(Duration::from_secs(2)))?;
        Ok(Voz {
            conexion,
            numero: 0,
        })
    }

    /// Espera el siguiente cuadro o trozo de sonido.
    pub fn siguiente(&mut self) -> Result<Dato> {
        loop {
            let mut cabecera = [0; 4];
            self.lector
                .read_exact(&mut cabecera[..1])
                .context("la cámara dejó de enviar video")?;
            if cabecera[0] != b'$' {
                continue;
            }
            self.lector.read_exact(&mut cabecera[1..])?;
            let mut paquete = vec![0; u16::from_be_bytes([cabecera[2], cabecera[3]]).into()];
            self.lector.read_exact(&mut paquete)?;
            match cabecera[1] {
                0 => {
                    if let Some(cuadro) = self.separador.paquete(&paquete) {
                        return Ok(Dato::Cuadro(cuadro));
                    }
                }
                CANAL_SONIDO if paquete.len() > 12 => {
                    return Ok(Dato::Sonido(paquete.split_off(12)));
                }
                _ => {}
            }
        }
    }
}

/// Voz hacia la cámara: ley A en trozos de 20 ms, como la app oficial.
pub struct Voz {
    conexion: TcpStream,
    numero: u32,
}

impl Voz {
    pub fn enviar(&mut self, sonido: &[u8]) -> Result<()> {
        self.conexion
            .write_all(&paquete_de_voz(self.numero, sonido))?;
        self.numero = self.numero.wrapping_add(1);
        Ok(())
    }

    /// Los trozos cortos de silencio con que la app oficial avisa que terminó.
    pub fn terminar(&mut self) -> Result<()> {
        for _ in 0..3 {
            self.enviar(&[0xd5; 10])?;
        }
        Ok(())
    }
}

fn paquete_de_voz(numero: u32, sonido: &[u8]) -> Vec<u8> {
    let largo = (12 + sonido.len()) as u16;
    let mut paquete = vec![b'$', CANAL_SONIDO];
    paquete.extend(largo.to_be_bytes());
    paquete.extend([0x80, 0x88]);
    paquete.extend((numero as u16).to_be_bytes());
    // Avanza de a 320 aunque sean 160 muestras: así lo hace la app oficial.
    paquete.extend(numero.wrapping_mul(320).to_be_bytes());
    paquete.extend([0; 4]);
    paquete.extend(sonido);
    paquete
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rtp(secuencia: u16, tiempo: u32, datos: &[u8]) -> Vec<u8> {
        let mut paquete = vec![0x80, 96];
        paquete.extend(secuencia.to_be_bytes());
        paquete.extend(tiempo.to_be_bytes());
        paquete.extend([0; 4]);
        paquete.extend(datos);
        paquete
    }

    #[test]
    fn reparte_los_cuadros_entre_los_lentes() {
        let mut separador = Separador::new([vec![b'A'], vec![b'B']]);
        // Tiempos reales: el cuadro clave del fijo puede llegar antes o después.
        let orden: [(u32, u8); 10] = [
            (0, 0x65),
            (32, 0x65),
            (8992, 6),
            (8992, 0x41),
            (8960, 0x41),
            (17984, 0x41),
            (18016, 6),
            (18016, 0x41),
            (269984, 0x65),
            (269952, 0x65),
        ];
        let lentes: Vec<_> = orden
            .iter()
            .enumerate()
            .filter_map(|(i, &(tiempo, tipo))| {
                separador.paquete(&rtp(i as u16, tiempo, &[tipo, 1, 2]))
            })
            .map(|cuadro| cuadro.lente)
            .collect();
        use Lente::*;
        assert_eq!(
            lentes,
            [
                Esferico, Fijo, Fijo, Esferico, Esferico, Fijo, Fijo, Esferico
            ]
        );
        assert_eq!(separador.perdidos, 0);
    }

    #[test]
    fn junta_fragmentos_y_espera_un_cuadro_clave() {
        let mut separador = Separador::new([vec![b'A'], vec![b'B']]);
        assert!(separador.paquete(&rtp(1, 0, &[0x41, 1, 2])).is_none());
        assert!(separador.paquete(&rtp(2, 90, &[0x7c, 0x85, 1])).is_none());
        assert!(separador.paquete(&rtp(3, 90, &[0x7c, 0x05, 2])).is_none());
        let cuadro = separador.paquete(&rtp(5, 90, &[0x7c, 0x45, 3])).unwrap();
        assert_eq!(cuadro.datos, [b'A', 0, 0, 0, 1, 0x65, 1, 2, 3]);
        assert_eq!(separador.perdidos, 1);
    }

    #[test]
    fn voz_igual_a_la_de_la_app_oficial() {
        let paquete = paquete_de_voz(454, &[0xd5; 10]);
        let cabecera = [
            0x24, 2, 0, 22, 0x80, 0x88, 1, 0xc6, 0, 2, 0x37, 0x80, 0, 0, 0, 0,
        ];
        assert_eq!(paquete[..16], cabecera);
        assert_eq!(paquete.len(), 26);
    }

    #[test]
    fn lee_base64() {
        assert_eq!(base64("aG9sYQ==").unwrap(), b"hola");
        assert!(base64("a*b").is_none());
    }
}
