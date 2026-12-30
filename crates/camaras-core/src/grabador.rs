//! Graba lo que manda la cámara, sin recomprimir: un archivo por lente.

use crate::hopeway::Cuadro;
use anyhow::{Context as _, Result, ensure};
use std::{
    ffi::{CString, c_char, c_int, c_void},
    path::{Path, PathBuf},
    ptr::NonNull,
    time::Instant,
};

unsafe extern "C" {
    fn grabador_abrir(
        ruta: *const c_char,
        ancho: c_int,
        alto: c_int,
        parametros: *const u8,
        largo: c_int,
    ) -> *mut c_void;
    fn grabador_escribir(
        archivo: *mut c_void,
        pista: c_int,
        datos: *const u8,
        largo: c_int,
        ms: i64,
        duracion: c_int,
        clave: c_int,
    ) -> c_int;
    fn grabador_cerrar(archivo: *mut c_void) -> c_int;
    fn hora_local(salida: *mut c_char);
}

/// Fecha y hora para nombres de archivo: `2026-12-29_18-30-00`.
pub fn ahora() -> String {
    let mut texto = [0u8; 32];
    // SAFETY: escribe como mucho 32 bytes, con cero final.
    unsafe { hora_local(texto.as_mut_ptr().cast()) };
    let fin = texto.iter().position(|&b| b == 0).unwrap_or(0);
    String::from_utf8_lossy(&texto[..fin]).into_owned()
}

pub struct Grabador {
    archivo: Option<NonNull<c_void>>,
    pub ruta: PathBuf,
    inicio: Instant,
    /// Tiempo RTP del primer cuadro.
    base: u32,
    ultimo_video: i64,
    /// Dónde termina el sonido ya escrito.
    sonido: Option<i64>,
}

// SAFETY: FFmpeg permite usar el archivo desde cualquier hilo, uno a la vez.
unsafe impl Send for Grabador {}

impl Grabador {
    /// `primero` debe ser un cuadro clave; también queda escrito.
    pub fn new(
        ruta: PathBuf,
        (ancho, alto): (u32, u32),
        parametros: &[u8],
        primero: &Cuadro,
    ) -> Result<Self> {
        let texto = CString::new(ruta.to_string_lossy().as_bytes())?;
        // SAFETY: los punteros son válidos durante la llamada, que copia todo.
        let archivo = unsafe {
            grabador_abrir(
                texto.as_ptr(),
                ancho as c_int,
                alto as c_int,
                parametros.as_ptr(),
                parametros.len() as c_int,
            )
        };
        let archivo = NonNull::new(archivo)
            .with_context(|| format!("no se pudo crear {}", ruta.display()))?;
        let mut grabador = Self {
            archivo: Some(archivo),
            ruta,
            inicio: Instant::now(),
            base: primero.tiempo,
            ultimo_video: -1,
            sonido: None,
        };
        grabador.video(primero)?;
        Ok(grabador)
    }

    pub fn video(&mut self, cuadro: &Cuadro) -> Result<()> {
        let ms = i64::from(cuadro.tiempo.wrapping_sub(self.base) / 90).max(self.ultimo_video + 1);
        self.ultimo_video = ms;
        self.escribir(0, &cuadro.datos, ms, 0, cuadro.clave)
    }

    /// Ley A a 8 kHz.
    pub fn sonido(&mut self, datos: &[u8]) -> Result<()> {
        let llegada = self.inicio.elapsed().as_millis() as i64;
        // Los trozos van uno tras otro; solo un corte largo deja un hueco.
        let ms = match self.sonido {
            Some(fin) if llegada - fin < 1000 => fin,
            _ => llegada,
        };
        let duracion = datos.len() as i64 / 8;
        self.sonido = Some(ms + duracion);
        self.escribir(1, datos, ms, duracion as c_int, true)
    }

    fn escribir(
        &mut self,
        pista: c_int,
        datos: &[u8],
        ms: i64,
        duracion: c_int,
        clave: bool,
    ) -> Result<()> {
        let archivo = self.archivo.context("grabación cerrada")?;
        // SAFETY: `archivo` sigue abierto y `datos` se copia adentro.
        let r = unsafe {
            grabador_escribir(
                archivo.as_ptr(),
                pista,
                datos.as_ptr(),
                datos.len() as c_int,
                ms,
                duracion,
                clave.into(),
            )
        };
        ensure!(
            r >= 0,
            "no se pudo escribir en {} ({r})",
            self.ruta.display()
        );
        Ok(())
    }

    fn terminar(&mut self) -> c_int {
        match self.archivo.take() {
            // SAFETY: `take` asegura que se cierre una sola vez.
            Some(archivo) => unsafe { grabador_cerrar(archivo.as_ptr()) },
            None => 0,
        }
    }

    pub fn cerrar(mut self) -> Result<PathBuf> {
        let r = self.terminar();
        ensure!(r >= 0, "la grabación quedó incompleta ({r})");
        Ok(std::mem::take(&mut self.ruta))
    }
}

impl Drop for Grabador {
    fn drop(&mut self) {
        self.terminar();
    }
}

/// `carpeta/fecha_nombre.ext`, sin pisar un archivo que ya exista.
pub fn archivo_nuevo(carpeta: &Path, fecha: &str, nombre: &str, ext: &str) -> PathBuf {
    let ruta = carpeta.join(format!("{fecha}_{nombre}.{ext}"));
    if !ruta.exists() {
        return ruta;
    }
    (2..)
        .map(|n| carpeta.join(format!("{fecha}_{nombre}_{n}.{ext}")))
        .find(|ruta| !ruta.exists())
        .expect("siempre hay un número libre")
}
