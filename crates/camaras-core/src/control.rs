//! Órdenes para cámaras Hopeway: JSON sin cifrar por el puerto de control.

use crate::hopeway::PUERTO_CONTROL;
use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use std::{
    io::{Read as _, Write as _},
    net::{TcpStream, ToSocketAddrs as _},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

/// La cámara sigue girando hasta recibir `Parar`: nunca más que esto.
const GIRO_MAXIMO: Duration = Duration::from_secs(12);
const DETENER: u8 = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direccion {
    Izquierda,
    Derecha,
    Arriba,
    Abajo,
}

impl Direccion {
    fn paso(self) -> u8 {
        match self {
            Self::Izquierda => 1,
            Self::Derecha => 2,
            Self::Arriba => 3,
            Self::Abajo => 4,
        }
    }

    fn continuo(self) -> u8 {
        self.paso() + 17
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vision {
    Automatica,
    Color,
    Inteligente,
}

impl Vision {
    pub fn codigo(self) -> u8 {
        match self {
            Self::Automatica => 0,
            Self::Color => 1,
            Self::Inteligente => 2,
        }
    }

    pub fn desde(codigo: u8) -> Option<Self> {
        [Self::Automatica, Self::Color, Self::Inteligente]
            .into_iter()
            .find(|vision| vision.codigo() == codigo)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orden {
    /// Un paso corto.
    Paso(Direccion),
    /// Gira hasta `Parar`.
    Seguir(Direccion),
    Parar,
    Leer,
    Vision(Vision),
    Alarma(bool),
    Seguimiento(bool),
    Borde(bool),
    Girada(bool),
}

/// Ajustes confirmados por la cámara. `None` es que aún no se conocen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ajustes {
    pub vision: Option<Vision>,
    pub girada: Option<bool>,
    pub alarma: Option<bool>,
    pub seguimiento: Option<bool>,
    pub borde: Option<bool>,
}

#[derive(Clone)]
pub struct Credencial {
    pub clave: String,
    pub id: String,
}

struct Conexion(TcpStream);

impl Conexion {
    fn abrir(equipo: &str) -> Result<Self> {
        let destino = (equipo, PUERTO_CONTROL)
            .to_socket_addrs()?
            .next()
            .context("dirección inválida")?;
        let conexion = TcpStream::connect_timeout(&destino, Duration::from_secs(3))
            .context("la cámara no acepta órdenes")?;
        conexion.set_read_timeout(Some(Duration::from_secs(5)))?;
        conexion.set_write_timeout(Some(Duration::from_secs(3)))?;
        conexion.set_nodelay(true)?;
        Ok(Self(conexion))
    }

    fn pedir(&mut self, credencial: &Credencial, mut orden: Value) -> Result<Value> {
        orden["ipc_pwd"] = json!(credencial.clave);
        orden["ipc_id"] = json!(credencial.id);
        self.0.write_all(orden.to_string().as_bytes())?;
        let mut recibido = Vec::new();
        let mut parte = [0; 4096];
        loop {
            let n = self.0.read(&mut parte).context("la cámara no respondió")?;
            if n == 0 {
                bail!("la cámara cerró la conexión");
            }
            recibido.extend_from_slice(&parte[..n]);
            let respuesta: Value = match serde_json::from_slice(&recibido) {
                Ok(respuesta) => respuesta,
                Err(e) if e.is_eof() && recibido.len() < 256 * 1024 => continue,
                Err(e) => return Err(e).context("respuesta inesperada"),
            };
            if respuesta["ret"] != 0 {
                let motivo = respuesta["ret_desc"].as_str().unwrap_or("sin motivo");
                bail!("la cámara no aceptó la orden: {motivo}");
            }
            return Ok(respuesta);
        }
    }
}

fn motor(accion: u8) -> Value {
    json!({"msg_index": 1, "msg_name": "MotorControl", "action": accion, "from": 0})
}

fn inteligente(actual: &Value, campo: &str, valor: bool) -> Value {
    let canales = actual["intelligent_conf_list"].as_array();
    let lista: Vec<_> = canales
        .into_iter()
        .flatten()
        .map(|canal| {
            let mut nuevo = json!({
                "channel": canal["channel"],
                "smart_md_type": canal["smart_md_type"],
                "move_track": actual["move_track"],
                "smart_rect_flag": actual["smart_rect_flag"],
            });
            nuevo[campo] = json!(valor);
            nuevo
        })
        .collect();
    json!({"msg_index": 39, "msg_name": "SetIntelligentConf", "intelligent_conf_list": lista})
}

const LEER_INFO: &str = r#"{"msg_index":16,"msg_name":"GetIpcInfo","msg_type":3}"#;
const LEER_INTELIGENTE: &str = r#"{"msg_index":38,"msg_name":"GetIntelligentConf"}"#;

/// ¿Responde esta IP como la cámara de esta credencial? Para localizarla en la red.
pub fn verificar(equipo: &str, credencial: &Credencial) -> bool {
    let Ok(mut conexion) = Conexion::abrir(equipo) else {
        return false;
    };
    let orden = match serde_json::from_str(LEER_INFO) {
        Ok(orden) => orden,
        Err(_) => return false,
    };
    conexion.pedir(credencial, orden).is_ok()
}

/// Cumple una orden que no es de movimiento y devuelve los ajustes que quedaron.
fn ajustar(
    equipo: &str,
    credencial: &Credencial,
    orden: Orden,
    mut ajustes: Ajustes,
) -> Result<Ajustes> {
    // La app oficial también abre una conexión por orden.
    let pedir = |orden: Value| Conexion::abrir(equipo)?.pedir(credencial, orden);
    let leer = |texto: &str| pedir(serde_json::from_str(texto)?);
    match orden {
        Orden::Leer => {
            ajustes.alarma = leer(LEER_INFO)?["alarm_voice"].as_bool();
            let conf = leer(LEER_INTELIGENTE)?;
            ajustes.seguimiento = conf["move_track"].as_bool();
            ajustes.borde = conf["smart_rect_flag"].as_bool();
        }
        Orden::Vision(vision) => {
            pedir(json!({
                "msg_index": 28,
                "msg_name": "LightModeControl",
                "light_mode": vision.codigo(),
            }))?;
            ajustes.vision = Some(vision);
        }
        Orden::Alarma(si) => {
            // Va junto con la detección de movimiento, que se deja como está.
            let detecta = leer(LEER_INFO)?["motion_detect"].clone();
            pedir(json!({
                "msg_index": 4,
                "msg_name": "IpcSwitch",
                "motion_detect": detecta,
                "external_alarm": false,
                "alarm_voice": si,
            }))?;
            ajustes.alarma = Some(si);
        }
        Orden::Seguimiento(si) => {
            pedir(inteligente(&leer(LEER_INTELIGENTE)?, "move_track", si))?;
            ajustes.seguimiento = Some(si);
        }
        Orden::Borde(si) => {
            pedir(inteligente(&leer(LEER_INTELIGENTE)?, "smart_rect_flag", si))?;
            ajustes.borde = Some(si);
        }
        Orden::Girada(si) => {
            pedir(json!({
                "msg_index": 4,
                "msg_name": "IpcSwitch",
                "reverse_type": if si { 3 } else { 0 },
            }))?;
            ajustes.girada = Some(si);
        }
        Orden::Paso(_) | Orden::Seguir(_) | Orden::Parar => {}
    }
    Ok(ajustes)
}

/// Mueve la cámara por una conexión que queda abierta, para responder rápido.
struct Motor {
    conexion: Option<Conexion>,
    girando: Option<Instant>,
}

impl Motor {
    fn mover(&mut self, equipo: &str, credencial: &Credencial, accion: u8) -> Result<()> {
        // La cámara cierra las conexiones sin uso: se reintenta una vez.
        for intento in 0..2 {
            let conexion = match &mut self.conexion {
                Some(conexion) => conexion,
                vacia => vacia.insert(Conexion::abrir(equipo)?),
            };
            match conexion.pedir(credencial, motor(accion)) {
                Ok(_) => return Ok(()),
                Err(fallo) => {
                    self.conexion = None;
                    if intento == 1 {
                        return Err(fallo);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Atiende las órdenes en su propio hilo. Al soltar el emisor, termina.
/// `equipo` se consulta cada vez porque la dirección puede cambiar.
pub fn iniciar(
    credencial: Credencial,
    equipo: impl Fn() -> String + Send + 'static,
    informar: impl Fn(Result<Ajustes>) + Send + 'static,
) -> mpsc::Sender<Orden> {
    let (emisor, ordenes) = mpsc::channel();
    thread::spawn(move || {
        let mut ajustes = Ajustes::default();
        let mut motor = Motor {
            conexion: None,
            girando: None,
        };
        loop {
            let orden = match motor.girando {
                None => ordenes.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(inicio) => ordenes.recv_timeout(GIRO_MAXIMO.saturating_sub(inicio.elapsed())),
            };
            let accion = match orden {
                Ok(Orden::Paso(hacia)) => hacia.paso(),
                Ok(Orden::Seguir(hacia)) => {
                    motor.girando = Some(Instant::now());
                    hacia.continuo()
                }
                Ok(Orden::Parar) | Err(_) if motor.girando.is_some() => DETENER,
                Ok(Orden::Parar) => continue,
                Err(_) => break,
                Ok(orden) => {
                    let resultado = ajustar(&equipo(), &credencial, orden, ajustes);
                    if let Ok(nuevos) = resultado {
                        ajustes = nuevos;
                    }
                    informar(resultado);
                    continue;
                }
            };
            let resultado = motor.mover(&equipo(), &credencial, accion);
            if accion == DETENER {
                motor.girando = None;
            }
            if let Err(fallo) = resultado {
                informar(Err(fallo));
            }
            if let Err(RecvTimeoutError::Disconnected) = orden {
                break;
            }
        }
    });
    emisor
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, sync::mpsc};

    #[test]
    fn cambia_solo_el_ajuste_pedido() {
        let actual = json!({
            "move_track": true, "smart_rect_flag": false,
            "intelligent_conf_list": [
                {"channel": 0, "smart_md_type": 1, "move_track": true, "sensitivity": 1},
                {"channel": 1, "smart_md_type": 1, "move_track": false},
            ],
        });
        // Igual a lo que mandó la app oficial al activar el borde.
        assert_eq!(
            inteligente(&actual, "smart_rect_flag", true)["intelligent_conf_list"],
            json!([
                {"smart_md_type": 1, "move_track": true, "channel": 0, "smart_rect_flag": true},
                {"smart_md_type": 1, "move_track": true, "channel": 1, "smart_rect_flag": true},
            ])
        );
    }

    #[test]
    fn codigos_de_movimiento() {
        use Direccion::*;
        let codigos = [Izquierda, Derecha, Arriba, Abajo].map(|d| (d.paso(), d.continuo()));
        assert_eq!(codigos, [(1, 18), (2, 19), (3, 20), (4, 21)]);
    }

    /// Una cámara falsa: si la app se cierra girando, igual recibe el alto.
    #[test]
    fn se_detiene_al_soltar_el_control() {
        let Ok(puerta) = TcpListener::bind(("127.0.0.77", PUERTO_CONTROL)) else {
            return;
        };
        let (avisar, acciones) = mpsc::channel();
        thread::spawn(move || {
            let (mut cliente, _) = puerta.accept().unwrap();
            let mut parte = [0; 4096];
            while let Ok(n @ 1..) = cliente.read(&mut parte) {
                let orden: Value = serde_json::from_slice(&parte[..n]).unwrap();
                avisar.send(orden["action"].as_u64().unwrap()).unwrap();
                cliente.write_all(b"{\"ret\": 0}\n").unwrap();
            }
        });
        let credencial = Credencial {
            clave: "c".into(),
            id: "i".into(),
        };
        let control = iniciar(credencial, || "127.0.0.77".into(), |_| {});
        control.send(Orden::Paso(Direccion::Arriba)).unwrap();
        control.send(Orden::Seguir(Direccion::Arriba)).unwrap();
        drop(control);
        assert_eq!(acciones.iter().collect::<Vec<_>>(), [3, 20, 22]);
    }
}
