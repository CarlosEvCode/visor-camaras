fn main() {
    let mut c = cc::Build::new();
    c.warnings(true);
    for fuente in ["src/video.c", "src/audio.c", "src/grabador.c"] {
        println!("cargo:rerun-if-changed={fuente}");
        c.file(fuente);
    }
    let mut enlaces = Vec::new();
    for nombre in [
        "libavformat",
        "libavcodec",
        "libswscale",
        "libavutil",
        "libpulse-simple",
    ] {
        let biblioteca = pkg_config::Config::new()
            .cargo_metadata(false)
            .probe(nombre)
            .unwrap_or_else(|e| panic!("falta {nombre} (paquetes ffmpeg y libpulse): {e}"));
        c.includes(&biblioteca.include_paths);
        enlaces.extend(biblioteca.libs);
    }
    c.compile("video");
    // Después de `video`, que es quien las usa.
    for enlace in enlaces {
        println!("cargo:rustc-link-lib={enlace}");
    }
}
