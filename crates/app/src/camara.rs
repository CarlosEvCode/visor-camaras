//! Hilo que mantiene la conexión con la cámara y entrega sus imágenes.

use crate::archivos;
use anyhow::{Context as _, Result};
use camaras_core::{
    audio::{Microfono, Parlante, a_ley_a, desde_ley_a},
    control::Credencial,
    decodificador::Decodificador,
    grabador::{Grabador, ahora, archivo_nuevo},
    hopeway::{Calidad, Cuadro, Dato, Lente, Sesion, Voz},
    red,
};
use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use std::{
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

static ABIERTAS: AtomicUsize = AtomicUsize::new(0);
static CERRANDO: AtomicBool = AtomicBool::new(false);

/// Al salir, da tiempo a que las grabaciones terminen de guardarse.
pub fn cerrar_todas() {
    CERRANDO.store(true, Relaxed);
    let limite = Instant::now() + Duration::from_secs(3);
    while ABIERTAS.load(Relaxed) > 0 && Instant::now() < limite {
        thread::sleep(Duration::from_millis(20));
    }
}

#[derive(Clone)]
pub struct Acceso {
    /// Compartida: cambia si el router le da otra dirección a la cámara.
    pub equipo: Arc<Mutex<String>>,
    pub clave: String,
    /// Sin él hay video, pero no controles.
    id: Option<String>,
}

impl Acceso {
    /// Usa la dirección que ya guarda el comando `camara`.
    pub fn leer() -> Result<Self> {
        let carpeta = std::env::home_dir().context("sin carpeta personal")?;
        let ruta = carpeta.join(".config/camara/hd.m3u");
        let url = fs::read_to_string(&ruta)
            .with_context(|| format!("no se pudo leer {}", ruta.display()))?;
        let resto = url.trim().strip_prefix("rtsp://");
        let (equipo, clave) = resto
            .and_then(|resto| resto.split_once('/'))
            .context("dirección de cámara inválida")?;
        Ok(Self {
            equipo: Arc::new(Mutex::new(
                equipo.split(':').next().unwrap_or_default().to_owned(),
            )),
            clave: clave.trim_end_matches("_0").to_owned(),
            id: fs::read_to_string(ruta.with_file_name("id"))
                .ok()
                .map(|id| id.trim().to_owned()),
        })
    }

    pub fn direccion(&self) -> String {
        self.equipo.lock().unwrap().clone()
    }

    pub fn credencial(&self) -> Option<Credencial> {
        Some(Credencial {
            clave: self.clave.clone(),
            id: self.id.clone()?,
        })
    }
}

#[derive(Default)]
pub struct Contadores {
    pub decodificados: AtomicU64,
    /// Imágenes que la ventana no alcanzó a mostrar.
    pub saltados: AtomicU64,
    pub errores: AtomicU64,
    pub perdidos: AtomicU64,
    pub reconexiones: AtomicU64,
}

/// Lo último que llegó de cada lente. Nunca se acumulan imágenes viejas.
pub struct Camara {
    pub imagenes: Mutex<[Option<Arc<RenderImage>>; 2]>,
    pub estado: Mutex<String>,
    /// Visión nocturna y giro, que solo se informan al conectar.
    pub al_conectar: Mutex<Option<(Option<u8>, Option<bool>)>>,
    pub contadores: Arc<Contadores>,
    /// Lo que pide el usuario.
    pub sonar: AtomicBool,
    pub grabar: AtomicBool,
    /// Qué lentes se graban: esférico, fijo.
    pub grabar_lentes: [AtomicBool; 2],
    hablar: AtomicBool,
    /// Desde cuándo se está grabando de verdad: se espera un cuadro clave.
    pub grabando: Mutex<Option<Instant>>,
    /// Novedades para mostrar, como una grabación guardada o un fallo.
    pub mensaje: Mutex<Option<String>>,
    voz: Mutex<Option<Voz>>,
    aviso: async_channel::Sender<()>,
    detener: AtomicBool,
}

impl Camara {
    pub fn abrir(acceso: Acceso, calidad: Calidad) -> (Arc<Self>, async_channel::Receiver<()>) {
        let (aviso, avisos) = async_channel::bounded(1);
        let camara = Arc::new(Self {
            imagenes: Mutex::default(),
            estado: Mutex::new("Conectando…".into()),
            al_conectar: Mutex::default(),
            contadores: Arc::default(),
            sonar: AtomicBool::new(false),
            grabar: AtomicBool::new(false),
            grabar_lentes: [AtomicBool::new(true), AtomicBool::new(true)],
            hablar: AtomicBool::new(false),
            grabando: Mutex::default(),
            mensaje: Mutex::default(),
            voz: Mutex::default(),
            aviso,
            detener: AtomicBool::new(false),
        });
        let esta = camara.clone();
        ABIERTAS.fetch_add(1, Relaxed);
        thread::spawn(move || {
            esta.mantener(acceso, calidad);
            ABIERTAS.fetch_sub(1, Relaxed);
        });
        (camara, avisos)
    }

    pub fn cerrar(&self) {
        self.detener.store(true, Relaxed);
        self.aviso.close();
    }

    fn detenida(&self) -> bool {
        self.detener.load(Relaxed) || CERRANDO.load(Relaxed)
    }

    fn avisar(&self, texto: String) {
        *self.mensaje.lock().unwrap() = Some(texto);
        let _ = self.aviso.try_send(());
    }

    /// Envía el micrófono a la cámara hasta `callar`.
    pub fn hablar(self: &Arc<Self>) {
        if self.hablar.swap(true, Relaxed) {
            return;
        }
        let esta = self.clone();
        thread::spawn(move || {
            if let Err(fallo) = esta.transmitir_voz() {
                esta.avisar(format!("{fallo:#}"));
            }
        });
    }

    pub fn callar(&self) {
        self.hablar.store(false, Relaxed);
    }

    pub fn hablando(&self) -> bool {
        self.hablar.load(Relaxed)
    }

    fn transmitir_voz(&self) -> Result<()> {
        let mut voz =
            (self.voz.lock().unwrap().take()).context("espera a que conecte la cámara")?;
        let resultado = (|| {
            let mut microfono = Microfono::abrir()?;
            while self.hablando() && !self.detenida() {
                voz.enviar(&microfono.escuchar()?.map(a_ley_a))?;
            }
            voz.terminar()
        })();
        // Si mientras tanto se reconectó, ya hay una nueva.
        self.voz.lock().unwrap().get_or_insert(voz);
        resultado
    }

    /// Toca el sonido en otro hilo, para no frenar el video.
    fn parlante(self: &Arc<Self>) -> mpsc::SyncSender<Vec<u8>> {
        // Hasta 300 ms en espera; lo que no entra se descarta.
        let (emisor, sonidos) = mpsc::sync_channel::<Vec<u8>>(15);
        let esta = self.clone();
        thread::spawn(move || {
            let mut parlante = None;
            loop {
                let sonido = match sonidos.recv_timeout(Duration::from_secs(1)) {
                    Ok(sonido) => sonido,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        parlante = None;
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let muestras: Vec<_> = sonido.into_iter().map(desde_ley_a).collect();
                let resultado = match &mut parlante {
                    Some(abierto) => Parlante::tocar(abierto, &muestras),
                    None => Parlante::abrir().map(|nuevo| parlante = Some(nuevo)),
                };
                if let Err(fallo) = resultado {
                    parlante = None;
                    esta.sonar.store(false, Relaxed);
                    esta.avisar(format!("{fallo:#}"));
                }
            }
        });
        emisor
    }

    /// Escribe el cuadro si se está grabando, y abre o cierra los archivos.
    fn grabar_cuadro(
        &self,
        grabadores: &mut [Option<Grabador>; 2],
        i: usize,
        cuadro: &Cuadro,
        sesion: &Sesion,
        calidad: Calidad,
    ) -> Result<()> {
        if !self.grabar.load(Relaxed) {
            let mut guardados = 0;
            for grabador in grabadores.iter_mut().filter_map(Option::take) {
                let ruta = grabador.cerrar()?;
                guardados += 1;
                if let Some(carpeta) = ruta.parent() {
                    self.avisar(format!("Grabación guardada en {}", carpeta.display()));
                }
            }
            if guardados > 0 {
                *self.grabando.lock().unwrap() = None;
            }
            return Ok(());
        }
        if !self.grabar_lentes[i].load(Relaxed) {
            return Ok(());
        }
        match &mut grabadores[i] {
            Some(grabador) => grabador.video(cuadro)?,
            vacio if cuadro.clave => {
                let ruta = archivo_nuevo(
                    &archivos::carpeta_de_videos()?,
                    &ahora(),
                    archivos::LENTES[i],
                    "mkv",
                );
                let parametros = sesion.separador.parametros(cuadro.lente);
                *vacio = Some(Grabador::new(ruta, calidad.medidas(), parametros, cuadro)?);
                self.grabando
                    .lock()
                    .unwrap()
                    .get_or_insert_with(Instant::now);
            }
            None => {}
        }
        Ok(())
    }

    fn informar(&self, texto: String) {
        *self.estado.lock().unwrap() = texto;
        let _ = self.aviso.try_send(());
    }

    fn mantener(self: Arc<Self>, acceso: Acceso, calidad: Calidad) {
        while !self.detenida() {
            let Err(fallo) = self.transmitir(&acceso, calidad) else {
                return;
            };
            // Las grabaciones se cerraron solas; al volver siguen en otro archivo.
            *self.grabando.lock().unwrap() = None;
            *self.voz.lock().unwrap() = None;
            self.contadores.reconexiones.fetch_add(1, Relaxed);
            eprintln!("cámara: {fallo:#}");
            self.informar(format!("{fallo:#}. Buscando en la red…"));
            // El router pudo darle otra dirección. Solo la correcta acepta la clave.
            for ip in red::buscar_hopeway() {
                let equipo = ip.to_string();
                if Sesion::abrir(&equipo, &acceso.clave, Calidad::Sd).is_ok() {
                    *acceso.equipo.lock().unwrap() = equipo;
                    break;
                }
            }
            thread::sleep(Duration::from_secs(2));
        }
    }

    /// Termina sin error solo cuando se pidió detener.
    fn transmitir(self: &Arc<Self>, acceso: &Acceso, calidad: Calidad) -> Result<()> {
        let equipo = acceso.direccion();
        let mut sesion = Sesion::abrir(&equipo, &acceso.clave, calidad)?;
        *self.al_conectar.lock().unwrap() = Some((sesion.luz, sesion.girada));
        let (ancho, alto) = calidad.medidas();
        let mut lentes = [
            Decodificador::new(ancho, alto)?,
            Decodificador::new(ancho, alto)?,
        ];
        *self.voz.lock().unwrap() = Some(sesion.voz()?);
        let parlante = self.parlante();
        let mut grabadores: [Option<Grabador>; 2] = [None, None];
        self.informar(format!("En vivo · {equipo}"));
        let mut perdidos = 0;
        while !self.detenida() {
            let cuadro = match sesion.siguiente()? {
                Dato::Cuadro(cuadro) => cuadro,
                Dato::Sonido(sonido) => {
                    for grabador in grabadores.iter_mut().flatten() {
                        // Si el disco falla, lo informa el siguiente cuadro.
                        _ = grabador.sonido(&sonido);
                    }
                    // Al hablar se calla el parlante, para que no haga eco.
                    if self.sonar.load(Relaxed) && !self.hablando() {
                        _ = parlante.try_send(sonido);
                    }
                    continue;
                }
            };
            let i = match cuadro.lente {
                Lente::Esferico => 0,
                Lente::Fijo => 1,
            };
            let grabado = self.grabar_cuadro(&mut grabadores, i, &cuadro, &sesion, calidad);
            if let Err(fallo) = grabado {
                grabadores = [None, None];
                self.grabar.store(false, Relaxed);
                *self.grabando.lock().unwrap() = None;
                self.avisar(format!("Se detuvo la grabación: {fallo:#}"));
            }
            match lentes[i].decodificar(&cuadro.datos) {
                Ok(Some(imagen)) => self.entregar(i, ancho, alto, imagen),
                Ok(None) => {}
                Err(_) => _ = self.contadores.errores.fetch_add(1, Relaxed),
            }
            let total = sesion.separador.perdidos;
            self.contadores
                .perdidos
                .fetch_add(total - perdidos, Relaxed);
            perdidos = total;
        }
        Ok(())
    }

    fn entregar(&self, i: usize, ancho: u32, alto: u32, datos: Vec<u8>) {
        // GPUI espera BGRA aunque el tipo diga RGBA.
        let Some(imagen) = RgbaImage::from_raw(ancho, alto, datos) else {
            return;
        };
        let imagen = Arc::new(RenderImage::new(vec![Frame::new(imagen)]));
        let anterior = self.imagenes.lock().unwrap()[i].replace(imagen);
        self.contadores.decodificados.fetch_add(1, Relaxed);
        if anterior.is_some() {
            self.contadores.saltados.fetch_add(1, Relaxed);
        }
        let _ = self.aviso.try_send(());
    }
}
