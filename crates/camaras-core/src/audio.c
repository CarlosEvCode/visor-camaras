// Sonido del sistema por PulseAudio (o PipeWire): 8 kHz, mono, 16 bits.
#include <pulse/error.h>
#include <pulse/simple.h>
#include <stdint.h>

// `retardo` en milisegundos. Devuelve nulo si no hay servidor o dispositivo.
pa_simple *audio_abrir(int grabar, int retardo) {
    pa_sample_spec forma = {.format = PA_SAMPLE_S16NE, .rate = 8000, .channels = 1};
    uint32_t bytes = pa_usec_to_bytes(retardo * 1000, &forma);
    pa_buffer_attr espera = {
        .maxlength = bytes * 4,
        .tlength = bytes,
        .prebuf = bytes / 2,
        .minreq = (uint32_t)-1,
        .fragsize = pa_usec_to_bytes(20000, &forma),
    };
    return pa_simple_new(NULL, "Visor de cámaras",
                         grabar ? PA_STREAM_RECORD : PA_STREAM_PLAYBACK, NULL,
                         grabar ? "Hablar por la cámara" : "Sonido de la cámara",
                         &forma, NULL, &espera, NULL);
}

int audio_escribir(pa_simple *a, const int16_t *muestras, int n) {
    return pa_simple_write(a, muestras, n * 2, NULL);
}

int audio_leer(pa_simple *a, int16_t *muestras, int n) {
    return pa_simple_read(a, muestras, n * 2, NULL);
}

void audio_cerrar(pa_simple *a) { pa_simple_free(a); }
