//! Parlantes y micrófono de esta computadora, y la ley A que usa la cámara.

use anyhow::{Context as _, Result, ensure};
use std::{
    ffi::{c_int, c_void},
    ptr::NonNull,
};

/// Muestras en 20 ms a 8 kHz.
pub const TROZO: usize = 160;

unsafe extern "C" {
    fn audio_abrir(grabar: c_int, retardo: c_int) -> *mut c_void;
    fn audio_escribir(audio: *mut c_void, muestras: *const i16, n: c_int) -> c_int;
    fn audio_leer(audio: *mut c_void, muestras: *mut i16, n: c_int) -> c_int;
    fn audio_cerrar(audio: *mut c_void);
}

struct Audio(NonNull<c_void>);

impl Audio {
    fn abrir(grabar: bool) -> Option<Self> {
        // SAFETY: solo recibe números; devuelve nulo si falla.
        NonNull::new(unsafe { audio_abrir(grabar.into(), 120) }).map(Self)
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // SAFETY: es la única vez que se cierra.
        unsafe { audio_cerrar(self.0.as_ptr()) }
    }
}

pub struct Parlante(Audio);

impl Parlante {
    pub fn abrir() -> Result<Self> {
        Audio::abrir(false)
            .map(Self)
            .context("no se pudieron usar los parlantes")
    }

    pub fn tocar(&mut self, muestras: &[i16]) -> Result<()> {
        // SAFETY: se leen exactamente `len` muestras.
        let r = unsafe {
            audio_escribir(
                self.0.0.as_ptr(),
                muestras.as_ptr(),
                muestras.len() as c_int,
            )
        };
        ensure!(r >= 0, "se cortó el sonido");
        Ok(())
    }
}

pub struct Microfono(Audio);

impl Microfono {
    pub fn abrir() -> Result<Self> {
        Audio::abrir(true)
            .map(Self)
            .context("no se pudo usar el micrófono")
    }

    /// Espera los siguientes 20 ms.
    pub fn escuchar(&mut self) -> Result<[i16; TROZO]> {
        let mut muestras = [0; TROZO];
        // SAFETY: `muestras` tiene espacio para `TROZO` muestras.
        let r = unsafe { audio_leer(self.0.0.as_ptr(), muestras.as_mut_ptr(), TROZO as c_int) };
        ensure!(r >= 0, "se cortó el micrófono");
        Ok(muestras)
    }
}

/// Ley A (G.711) a 16 bits.
pub fn desde_ley_a(codigo: u8) -> i16 {
    let codigo = codigo ^ 0x55;
    let base = i16::from(codigo & 0x0f) << 4;
    let valor = match (codigo >> 4) & 7 {
        0 => base + 8,
        tramo => (base + 0x108) << (tramo - 1),
    };
    if codigo & 0x80 != 0 { valor } else { -valor }
}

pub fn a_ley_a(muestra: i16) -> u8 {
    let (signo, valor) = if muestra >= 0 {
        (0x80, muestra as u16)
    } else {
        (0, !muestra as u16)
    };
    let tramo = (valor >> 8).checked_ilog2().map_or(0, |n| n + 1);
    let resto = if tramo < 2 {
        valor >> 4
    } else {
        valor >> (tramo + 3)
    } & 0x0f;
    (signo | (tramo as u8) << 4 | resto as u8) ^ 0x55
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ley_a_ida_y_vuelta() {
        // Valores de la norma: silencio, máximo y mínimo.
        assert_eq!(a_ley_a(0), 0xd5);
        assert_eq!(desde_ley_a(0xd5), 8);
        assert_eq!(desde_ley_a(0xaa), 32256);
        assert_eq!(desde_ley_a(0x2a), -32256);
        for codigo in 0..=255 {
            assert_eq!(a_ley_a(desde_ley_a(codigo)), codigo);
        }
    }
}
