//! Búsqueda de cámaras en la red local.

use crate::control::{self, Credencial};
use crate::hopeway::PUERTO_CONTROL;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    thread,
    time::Duration,
};

/// Dirección de esta computadora en su red. No envía nada.
fn propia() -> Option<Ipv4Addr> {
    let enchufe = UdpSocket::bind("0.0.0.0:0").ok()?;
    enchufe.connect("192.0.2.1:9").ok()?;
    match enchufe.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if ip.is_private() => Some(ip),
        _ => None,
    }
}

/// Equipos de la misma red /24 con el puerto de control de Hopeway abierto.
pub fn buscar_hopeway() -> Vec<Ipv4Addr> {
    let Some(propia) = propia() else {
        return Vec::new();
    };
    let [a, b, c, yo] = propia.octets();
    let pruebas: Vec<_> = (1..255)
        .filter(|&d| d != yo)
        .map(|d| {
            let ip = Ipv4Addr::new(a, b, c, d);
            thread::spawn(move || {
                let destino = SocketAddr::from((ip, PUERTO_CONTROL));
                TcpStream::connect_timeout(&destino, Duration::from_millis(1500))
                    .is_ok()
                    .then_some(ip)
            })
        })
        .collect();
    pruebas
        .into_iter()
        .filter_map(|prueba| prueba.join().ok().flatten())
        .collect()
}

/// Busca en la red la cámara de esta credencial y devuelve su IP, si está.
pub fn localizar(credencial: &Credencial) -> Option<String> {
    buscar_hopeway()
        .into_iter()
        .map(|ip| ip.to_string())
        .find(|equipo| control::verificar(equipo, credencial))
}
