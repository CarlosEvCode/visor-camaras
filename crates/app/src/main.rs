//! Prototipo: los dos videos de la cámara en vivo, con el costo de mostrarlos.

mod archivos;
mod camara;
mod vincular;

use anyhow::{Context as _, Result};
use camara::{Acceso, Camara};
use camaras_core::{
    control::{self, Ajustes, Direccion, Orden, Vision},
    hopeway::Calidad,
    medicion,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, Theme, ThemeMode,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::{
    sync::{Arc, atomic::Ordering::Relaxed, mpsc},
    time::{Duration, Instant},
};

/// Parte del cuadro que la app oficial muestra en cada vista del lente fijo.
const RECORTE: f32 = 0.623;
const BARRA: f32 = 44.;
const PIE: f32 = 30.;
const PANEL: f32 = 230.;
const MENSAJE: Duration = Duration::from_secs(8);
/// Un toque más largo que esto deja la cámara girando hasta soltar.
const TOQUE: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Vista {
    Esferica,
    FijaEntera,
    FijaIzquierda,
    FijaDerecha,
}

impl Vista {
    fn nombre(self) -> &'static str {
        match self {
            Self::Esferica => "Esférica",
            Self::FijaEntera => "Fija",
            Self::FijaIzquierda => "Fija · izquierda",
            Self::FijaDerecha => "Fija · derecha",
        }
    }
}

struct Muestra {
    cuando: Instant,
    cpu: u64,
    decodificados: u64,
    dibujados: u64,
}

struct Visor {
    acceso: Acceso,
    camara: Arc<Camara>,
    imagenes: [Option<Arc<RenderImage>>; 2],
    calidad: Calidad,
    tres_vistas: bool,
    ampliada: Option<Vista>,
    dibujados: u64,
    muestra: Muestra,
    medidas: SharedString,
    control: Option<mpsc::Sender<Orden>>,
    ajustes: Ajustes,
    fallo: Option<SharedString>,
    mensaje: Option<(SharedString, Instant)>,
    /// Hacia dónde se está moviendo, y el número de ese toque.
    moviendo: Option<Direccion>,
    toque: u64,
    foco: FocusHandle,
    _activa: Subscription,
}

impl Visor {
    fn new(acceso: Acceso, calidad: Calidad, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let camara = Self::conectar(&acceso, calidad, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this.update(cx, |this, cx| this.medir(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let control = acceso.credencial().map(|credencial| {
            let (avisar, avisos) = async_channel::unbounded();
            let direccion = acceso.clone();
            let control = control::iniciar(
                credencial,
                move || direccion.direccion(),
                move |resultado| _ = avisar.try_send(resultado),
            );
            cx.spawn(async move |this, cx| {
                while let Ok(resultado) = avisos.recv().await {
                    let seguir = this.update(cx, |this, cx| this.respondio(resultado, cx));
                    if seguir.is_err() {
                        break;
                    }
                }
            })
            .detach();
            _ = control.send(Orden::Leer);
            control
        });
        let foco = cx.focus_handle();
        foco.focus(window, cx);
        // Si la ventana pierde el foco no llega la tecla al soltarse.
        let activa = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.soltar(cx);
                this.camara.callar();
            }
        });
        Self {
            control,
            ajustes: Ajustes::default(),
            fallo: None,
            mensaje: None,
            moviendo: None,
            toque: 0,
            foco,
            _activa: activa,
            acceso,
            camara,
            imagenes: [None, None],
            calidad,
            tres_vistas: true,
            ampliada: None,
            dibujados: 0,
            muestra: Muestra {
                cuando: Instant::now(),
                cpu: medicion::cpu(std::process::id()),
                decodificados: 0,
                dibujados: 0,
            },
            medidas: "Midiendo…".into(),
        }
    }

    fn conectar(
        acceso: &Acceso,
        calidad: Calidad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Arc<Camara> {
        let (camara, avisos) = Camara::abrir(acceso.clone(), calidad);
        let esta = camara.clone();
        cx.spawn_in(window, async move |this, cx| {
            while avisos.recv().await.is_ok() {
                let seguir = this.update_in(cx, |this, window, cx| {
                    if !Arc::ptr_eq(&this.camara, &esta) {
                        return;
                    }
                    if let Some((luz, girada)) = esta.al_conectar.lock().unwrap().take() {
                        this.ajustes.vision = luz.and_then(Vision::desde);
                        this.ajustes.girada = girada;
                    }
                    if let Some(texto) = esta.mensaje.lock().unwrap().take() {
                        this.avisar(texto);
                    }
                    let nuevas = std::mem::take(&mut *esta.imagenes.lock().unwrap());
                    for (actual, nueva) in this.imagenes.iter_mut().zip(nuevas) {
                        let Some(nueva) = nueva else { continue };
                        this.dibujados += 1;
                        // Sin esto, cada cuadro se quedaría en la memoria de video.
                        if let Some(vieja) = actual.replace(nueva) {
                            cx.drop_image(vieja, Some(window));
                        }
                    }
                    cx.notify();
                });
                if seguir.is_err() {
                    esta.cerrar();
                    break;
                }
            }
        })
        .detach();
        camara
    }

    fn cambiar_calidad(&mut self, calidad: Calidad, window: &mut Window, cx: &mut Context<Self>) {
        if calidad == self.calidad {
            return;
        }
        self.camara.callar();
        self.camara.cerrar();
        self.calidad = calidad;
        let nueva = Self::conectar(&self.acceso, calidad, window, cx);
        nueva.sonar.store(self.camara.sonar.load(Relaxed), Relaxed);
        nueva
            .grabar
            .store(self.camara.grabar.load(Relaxed), Relaxed);
        for (destino, origen) in nueva.grabar_lentes.iter().zip(&self.camara.grabar_lentes) {
            destino.store(origen.load(Relaxed), Relaxed);
        }
        self.camara = nueva;
        self.muestra.decodificados = 0;
        cx.notify();
    }

    fn respondio(&mut self, resultado: Result<Ajustes>, cx: &mut Context<Self>) {
        match resultado {
            Ok(nuevos) => {
                self.ajustes = Ajustes {
                    vision: nuevos.vision.or(self.ajustes.vision),
                    girada: nuevos.girada.or(self.ajustes.girada),
                    ..nuevos
                };
                self.fallo = None;
            }
            Err(fallo) => self.fallo = Some(format!("{fallo:#}").into()),
        }
        cx.notify();
    }

    fn avisar(&mut self, texto: impl Into<SharedString>) {
        self.mensaje = Some((texto.into(), Instant::now()));
    }

    /// Los lentes que la vista actual abarca: solo el ampliado, o ambos.
    fn lentes_activos(&self) -> [bool; 2] {
        lentes_de(self.ampliada)
    }

    /// Antes de empezar a grabar, fija qué lentes según la vista.
    fn alternar_grabacion(&mut self) {
        let grabar = &self.camara.grabar;
        if !grabar.load(Relaxed) {
            for (marca, activo) in self.camara.grabar_lentes.iter().zip(self.lentes_activos()) {
                marca.store(activo, Relaxed);
            }
        }
        grabar.fetch_xor(true, Relaxed);
    }

    fn foto(&mut self, cx: &mut Context<Self>) {
        let activos = self.lentes_activos();
        let mut imagenes = self.imagenes.clone();
        for (imagen, activo) in imagenes.iter_mut().zip(activos) {
            if !activo {
                *imagen = None;
            }
        }
        if imagenes.iter().all(Option::is_none) {
            self.avisar("Aún no hay imagen");
            return cx.notify();
        }
        let guardado = cx
            .background_executor()
            .spawn(async move { archivos::guardar_fotos(imagenes) });
        cx.spawn(async move |this, cx| {
            let resultado = guardado.await;
            _ = this.update(cx, |this, cx| {
                this.avisar(match resultado {
                    Ok(carpeta) => format!("Foto guardada en {}", carpeta.display()),
                    Err(fallo) => format!("No se guardó la foto: {fallo:#}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Sonido, foto, grabación y voz.
    fn herramientas(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let suena = self.camara.sonar.load(Relaxed);
        let graba = self.camara.grabar.load(Relaxed);
        let habla = self.camara.hablando();
        let tiempo = match *self.camara.grabando.lock().unwrap() {
            _ if !graba => "Grabar".to_owned(),
            None => "Preparando…".to_owned(),
            Some(inicio) => {
                let s = inicio.elapsed().as_secs();
                format!("Detener {}:{:02}", s / 60, s % 60)
            }
        };
        let callar = |this: &mut Self, cx: &mut Context<Self>| {
            if this.camara.hablando() {
                this.camara.callar();
                cx.notify();
            }
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new("sonido")
                    .ghost()
                    .small()
                    .child(con_icono(
                        if suena {
                            IconName::Volume2
                        } else {
                            IconName::VolumeX
                        },
                        "Sonido",
                    ))
                    .selected(suena)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.camara.sonar.fetch_xor(true, Relaxed);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("foto")
                    .ghost()
                    .small()
                    .child(con_icono(IconName::Camera, "Foto"))
                    .on_click(cx.listener(|this, _, _, cx| this.foto(cx))),
            )
            .child(
                Button::new("grabar")
                    .small()
                    .child(con_icono(IconName::Video, tiempo))
                    .map(|boton| if graba { boton.danger() } else { boton.ghost() })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.alternar_grabacion();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("hablar")
                    .h(px(24.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded(px(6.))
                    .text_sm()
                    .cursor_pointer()
                    .map(|boton| {
                        if habla {
                            boton.bg(cx.theme().danger).text_color(gpui_kit::white())
                        } else {
                            boton.hover(|estilo| estilo.bg(cx.theme().muted))
                        }
                    })
                    .child(Icon::new(IconName::Mic).size(px(14.)))
                    .child(if habla {
                        "Hablando…"
                    } else {
                        "Mantén para hablar"
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.camara.hablar();
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| callar(this, cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| callar(this, cx)),
                    ),
            )
    }

    fn ordenar(&self, orden: Orden) {
        if let Some(control) = &self.control {
            _ = control.send(orden);
        }
    }

    fn mover(&mut self, hacia: Direccion, cx: &mut Context<Self>) {
        if self.moviendo.is_some() {
            return;
        }
        self.moviendo = Some(hacia);
        self.toque += 1;
        let toque = self.toque;
        self.ordenar(Orden::Paso(hacia));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOQUE).await;
            _ = this.update(cx, |this, _| {
                if this.toque == toque && this.moviendo.is_some() {
                    this.ordenar(Orden::Seguir(hacia));
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn soltar(&mut self, cx: &mut Context<Self>) {
        if self.moviendo.take().is_some() {
            self.ordenar(Orden::Parar);
            cx.notify();
        }
    }

    fn flecha(
        &self,
        hacia: Direccion,
        icono: IconName,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tema = cx.theme();
        let fondo = if self.moviendo == Some(hacia) {
            tema.primary.opacity(0.5)
        } else {
            tema.muted
        };
        div()
            .id(SharedString::from(format!("{hacia:?}")))
            .size(px(48.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .bg(fondo)
            .cursor_pointer()
            .child(Icon::new(icono).size(px(22.)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.mover(hacia, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.soltar(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.soltar(cx)),
            )
    }

    fn panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let titulo = |texto: &'static str, cx: &App| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(texto)
        };
        let fila = || div().flex().gap_1().justify_center();
        let interruptores = [
            (
                "Seguir personas",
                self.ajustes.seguimiento,
                Orden::Seguimiento as fn(bool) -> Orden,
            ),
            ("Marcar personas", self.ajustes.borde, Orden::Borde),
            ("Sonido de alarma", self.ajustes.alarma, Orden::Alarma),
            ("Girar imagen", self.ajustes.girada, Orden::Girada),
        ];
        let modos = [
            ("Automática", Vision::Automatica),
            ("En color", Vision::Color),
            ("Inteligente", Vision::Inteligente),
        ];
        div()
            .id("panel")
            .w(px(PANEL))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_4()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(titulo("Mover (o usa las flechas)", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(fila().child(self.flecha(Direccion::Arriba, IconName::ArrowUp, cx)))
                    .child(
                        fila()
                            .child(self.flecha(Direccion::Izquierda, IconName::ArrowLeft, cx))
                            .child(self.flecha(Direccion::Abajo, IconName::ArrowDown, cx))
                            .child(self.flecha(Direccion::Derecha, IconName::ArrowRight, cx)),
                    ),
            )
            .child(titulo("Visión nocturna", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(modos.map(|(nombre, vision)| {
                        Button::new(nombre)
                            .ghost()
                            .small()
                            .label(nombre)
                            .selected(self.ajustes.vision == Some(vision))
                            .on_click(
                                cx.listener(move |this, _, _, _| {
                                    this.ordenar(Orden::Vision(vision))
                                }),
                            )
                    })),
            )
            .child(titulo("Funciones", cx))
            .children(interruptores.map(|(nombre, valor, orden)| {
                Switch::new(nombre)
                    .label(nombre)
                    .checked(valor.unwrap_or(false))
                    .on_click(cx.listener(move |this, si: &bool, _, _| this.ordenar(orden(*si))))
            }))
            .when_some(self.fallo.clone(), |panel, fallo| {
                panel.child(div().text_sm().text_color(cx.theme().warning).child(fallo))
            })
    }

    fn medir(&mut self, cx: &mut Context<Self>) {
        let c = &self.camara.contadores;
        let ahora = Muestra {
            cuando: Instant::now(),
            cpu: medicion::cpu(std::process::id()),
            decodificados: c.decodificados.load(Relaxed),
            dibujados: self.dibujados,
        };
        let antes = &self.muestra;
        let segundos = (ahora.cuando - antes.cuando).as_secs_f64();
        // Centésimas de CPU por segundo: 100 % es un núcleo completo.
        let ritmo = |b: u64, a: u64| b.saturating_sub(a) as f64 / segundos;
        let texto = format!(
            "Recibidos {:.0}/s · mostrados {:.0}/s · CPU {:.0} % de un núcleo · \
             memoria {} MB · saltados {} · errores {} · perdidos {} · reconexiones {}",
            ritmo(ahora.decodificados, antes.decodificados),
            ritmo(ahora.dibujados, antes.dibujados),
            ritmo(ahora.cpu, antes.cpu),
            medicion::memoria(std::process::id()),
            c.saltados.load(Relaxed),
            c.errores.load(Relaxed),
            c.perdidos.load(Relaxed),
            c.reconexiones.load(Relaxed),
        );
        println!("{texto}");
        self.medidas = texto.into();
        self.muestra = ahora;
        cx.notify();
    }

    fn vista(&self, vista: Vista, ancho: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let alto = ancho * 9. / 16.;
        let imagen = match vista {
            Vista::Esferica => &self.imagenes[0],
            _ => &self.imagenes[1],
        };
        let marco = div()
            .id(vista.nombre())
            .relative()
            .w(px(ancho))
            .h(px(alto))
            .flex_none()
            .overflow_hidden()
            .bg(gpui_kit::black())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ampliada = match this.ampliada {
                    Some(_) => None,
                    None => Some(vista),
                };
                cx.notify();
            }));
        let marco = match imagen {
            None => marco,
            Some(imagen) => {
                let (escala, izquierda, arriba) = match vista {
                    Vista::Esferica | Vista::FijaEntera => (1., 0., 0.),
                    Vista::FijaIzquierda => (1. / RECORTE, 0., 0.5),
                    Vista::FijaDerecha => (1. / RECORTE, 1., 0.5),
                };
                let sobra = escala - 1.;
                marco.child(
                    img(imagen.clone())
                        .absolute()
                        .left(px(-ancho * sobra * izquierda))
                        .top(px(-alto * sobra * arriba))
                        .w(px(ancho * escala))
                        .h(px(alto * escala))
                        .object_fit(ObjectFit::Fill),
                )
            }
        };
        marco.child(
            div()
                .absolute()
                .left_2()
                .bottom_2()
                .px_2()
                .rounded(px(6.))
                .bg(rgba(0x000000a0))
                .text_sm()
                .text_color(gpui_kit::white())
                .child(vista.nombre()),
        )
    }
}

impl Drop for Visor {
    fn drop(&mut self) {
        self.camara.cerrar();
    }
}

impl Render for Visor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ventana = window.viewport_size();
        let hay_panel = self.control.is_some() && self.ampliada.is_none();
        let panel = if hay_panel { PANEL } else { 0. };
        let (ancho, alto) = (f32::from(ventana.width) - panel, f32::from(ventana.height));
        let alto = (alto - BARRA - PIE).max(100.);
        let videos = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center();
        let videos = if let Some(vista) = self.ampliada {
            videos.child(self.vista(vista, ancho.min(alto * 16. / 9.), cx))
        } else if self.tres_vistas {
            let ancho = ancho.min(alto * 32. / 27.);
            videos.child(self.vista(Vista::Esferica, ancho, cx)).child(
                div()
                    .flex()
                    .child(self.vista(Vista::FijaIzquierda, ancho / 2., cx))
                    .child(self.vista(Vista::FijaDerecha, ancho / 2., cx)),
            )
        } else {
            let ancho = ancho.min(alto * 8. / 9.);
            videos
                .child(self.vista(Vista::Esferica, ancho, cx))
                .child(self.vista(Vista::FijaEntera, ancho, cx))
        };
        let estado = self.camara.estado.lock().unwrap().clone();
        div()
            .track_focus(&self.foco)
            .on_key_down(cx.listener(|this, tecla: &KeyDownEvent, _, cx| {
                if let Some(hacia) = direccion(&tecla.keystroke.key) {
                    this.mover(hacia, cx);
                }
            }))
            .on_key_up(cx.listener(|this, tecla: &KeyUpEvent, _, cx| {
                if direccion(&tecla.keystroke.key).is_some_and(|d| this.moviendo == Some(d)) {
                    this.soltar(cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .h(px(BARRA))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(estado))
                    .child(self.herramientas(cx))
                    .child(
                        Button::new("vistas")
                            .ghost()
                            .small()
                            .label(if self.tres_vistas {
                                "3 vistas"
                            } else {
                                "2 vistas"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tres_vistas = !this.tres_vistas;
                                this.ampliada = None;
                                cx.notify();
                            })),
                    )
                    .children([("HD", Calidad::Hd), ("SD", Calidad::Sd)].map(
                        |(nombre, calidad)| {
                            Button::new(nombre)
                                .ghost()
                                .small()
                                .label(nombre)
                                .selected(self.calidad == calidad)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.cambiar_calidad(calidad, window, cx)
                                }))
                        },
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(videos)
                    .when(hay_panel, |fila| fila.child(self.panel(cx))),
            )
            .child(
                div()
                    .h(px(PIE))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().truncate().child(match &self.mensaje {
                        Some((texto, desde)) if desde.elapsed() < MENSAJE => texto.clone(),
                        _ => self.medidas.clone(),
                    })),
            )
    }
}

/// Los lentes que una vista abarca: esférico, fijo.
fn lentes_de(ampliada: Option<Vista>) -> [bool; 2] {
    match ampliada {
        Some(Vista::Esferica) => [true, false],
        Some(_) => [false, true],
        None => [true, true],
    }
}

fn con_icono(icono: IconName, texto: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(Icon::new(icono).size(px(14.)).flex_none())
        .child(texto.into())
}

fn direccion(tecla: &str) -> Option<Direccion> {
    match tecla {
        "left" => Some(Direccion::Izquierda),
        "right" => Some(Direccion::Derecha),
        "up" => Some(Direccion::Arriba),
        "down" => Some(Direccion::Abajo),
        _ => None,
    }
}

fn main() -> Result<()> {
    if vincular::desde_args()? {
        return Ok(());
    }
    let acceso = Acceso::leer()
        .context("no hay cámara vinculada; ejecuta `visor-camaras importar` en una terminal")
        .inspect_err(|error| {
            // Abierto desde el menú no hay terminal donde leer el error.
            let _ = std::process::Command::new("notify-send")
                .args(["Visor de cámaras", &error.to_string()])
                .status();
        })?;
    let calidad = match std::env::args().nth(1).as_deref() {
        Some("--sd") => Calidad::Sd,
        _ => Calidad::Hd,
    };
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            let opciones = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1000.), px(900.)), cx)),
                window_min_size: Some(size(px(480.), px(420.))),
                app_id: Some("visor-camaras".into()),
                ..Default::default()
            };
            gpui_kit::open_window(opciones, cx, move |window, cx| {
                window.set_window_title("Visor de cámaras");
                cx.new(|cx| Visor::new(acceso, calidad, window, cx))
            })
            .detach_and_log_err(cx);
        });
    camara::cerrar_todas();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Vista, lentes_de};

    #[test]
    fn la_vista_elige_los_lentes() {
        assert_eq!(lentes_de(None), [true, true]);
        assert_eq!(lentes_de(Some(Vista::Esferica)), [true, false]);
        assert_eq!(lentes_de(Some(Vista::FijaEntera)), [false, true]);
        assert_eq!(lentes_de(Some(Vista::FijaIzquierda)), [false, true]);
        assert_eq!(lentes_de(Some(Vista::FijaDerecha)), [false, true]);
    }
}
