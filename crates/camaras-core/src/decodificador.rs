//! Convierte H.264 en imágenes BGRA con libavcodec, sin retener cuadros.

use anyhow::{Context as _, Result, bail};
use std::{
    ffi::{c_int, c_void},
    ptr::NonNull,
};

unsafe extern "C" {
    fn video_abrir() -> *mut c_void;
    fn video_cerrar(video: *mut c_void);
    fn video_decodificar(
        video: *mut c_void,
        datos: *const u8,
        largo: c_int,
        salida: *mut u8,
        ancho: c_int,
        alto: c_int,
    ) -> c_int;
}

/// Un decodificador por lente: cada cuadro depende de los anteriores.
pub struct Decodificador {
    video: NonNull<c_void>,
    ancho: u32,
    alto: u32,
}

impl Decodificador {
    pub fn new(ancho: u32, alto: u32) -> Result<Self> {
        // SAFETY: no recibe nada; devuelve nulo si falla.
        let video = NonNull::new(unsafe { video_abrir() }).context("FFmpeg no pudo abrir H.264")?;
        Ok(Self { video, ancho, alto })
    }

    pub fn decodificar(&mut self, datos: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut imagen = vec![0; self.ancho as usize * self.alto as usize * 4];
        // SAFETY: `video` es válido hasta `drop`, `datos` se copia adentro e
        // `imagen` mide lo que ocupan ancho * alto píxeles de 4 bytes.
        let resultado = unsafe {
            video_decodificar(
                self.video.as_ptr(),
                datos.as_ptr(),
                datos.len().try_into()?,
                imagen.as_mut_ptr(),
                self.ancho.try_into()?,
                self.alto.try_into()?,
            )
        };
        match resultado {
            1 => Ok(Some(imagen)),
            0 => Ok(None),
            error => bail!("cuadro dañado ({error})"),
        }
    }
}

impl Drop for Decodificador {
    fn drop(&mut self) {
        // SAFETY: es la única vez que se cierra.
        unsafe { video_cerrar(self.video.as_ptr()) }
    }
}
