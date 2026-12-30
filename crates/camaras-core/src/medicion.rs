//! CPU y memoria de un proceso, leídas de `/proc`.

use std::fs;

/// Tiempo de CPU usado hasta ahora, en centésimas de segundo.
pub fn cpu(proceso: u32) -> u64 {
    let texto = fs::read_to_string(format!("/proc/{proceso}/stat")).unwrap_or_default();
    // El nombre puede tener espacios: se cuenta desde el último paréntesis.
    let campos = texto.rsplit(')').next().unwrap_or_default();
    campos
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|campo| campo.parse::<u64>().ok())
        .sum()
}

/// Memoria propia en MB, sin contar bibliotecas compartidas.
pub fn memoria(proceso: u32) -> u64 {
    let texto = fs::read_to_string(format!("/proc/{proceso}/status")).unwrap_or_default();
    let kb: u64 = texto
        .lines()
        .find_map(|linea| linea.strip_prefix("RssAnon:"))
        .and_then(|valor| valor.split_whitespace().next()?.parse().ok())
        .unwrap_or_default();
    kb / 1024
}
