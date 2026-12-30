// Puente mínimo a libavcodec: un cuadro H.264 comprimido entra, uno BGRA sale.
// En C para que el compilador conozca las estructuras de la versión instalada.
#include <libavcodec/avcodec.h>
#include <libswscale/swscale.h>
#include <string.h>

typedef struct {
    AVCodecContext *codec;
    AVPacket *paquete;
    AVFrame *cuadro;
    struct SwsContext *conversor;
} Video;

void video_cerrar(Video *v) {
    if (!v) return;
    avcodec_free_context(&v->codec);
    av_packet_free(&v->paquete);
    av_frame_free(&v->cuadro);
    sws_freeContext(v->conversor);
    av_free(v);
}

Video *video_abrir(void) {
    const AVCodec *tipo = avcodec_find_decoder(AV_CODEC_ID_H264);
    Video *v = av_mallocz(sizeof *v);
    if (!tipo || !v) goto fallo;
    v->codec = avcodec_alloc_context3(tipo);
    v->paquete = av_packet_alloc();
    v->cuadro = av_frame_alloc();
    if (!v->codec || !v->paquete || !v->cuadro) goto fallo;
    v->codec->thread_count = 1;  // con varios hilos retiene cuadros
    v->codec->flags |= AV_CODEC_FLAG_LOW_DELAY;
    if (avcodec_open2(v->codec, tipo, NULL) < 0) goto fallo;
    return v;
fallo:
    video_cerrar(v);
    return NULL;
}

// 1: hay imagen en `salida` (ancho * alto * 4 bytes). 0: aún no. Negativo: error.
int video_decodificar(Video *v, const uint8_t *datos, int largo,
                      uint8_t *salida, int ancho, int alto) {
    int r = av_new_packet(v->paquete, largo);
    if (r < 0) return r;
    memcpy(v->paquete->data, datos, largo);
    r = avcodec_send_packet(v->codec, v->paquete);
    av_packet_unref(v->paquete);
    if (r < 0) return r;
    r = avcodec_receive_frame(v->codec, v->cuadro);
    if (r == AVERROR(EAGAIN)) return 0;
    if (r < 0) return r;
    AVFrame *c = v->cuadro;
    int danado = c->decode_error_flags || (c->flags & AV_FRAME_FLAG_CORRUPT);
    v->conversor = sws_getCachedContext(v->conversor, c->width, c->height, c->format,
                                        ancho, alto, AV_PIX_FMT_BGRA,
                                        SWS_BILINEAR, NULL, NULL, NULL);
    if (v->conversor && !danado) {
        uint8_t *planos[4] = {salida};
        int pasos[4] = {ancho * 4};
        r = sws_scale(v->conversor, (const uint8_t *const *)c->data, c->linesize,
                      0, c->height, planos, pasos);
    } else {
        r = AVERROR_INVALIDDATA;
    }
    av_frame_unref(c);
    return r < 0 ? r : 1;
}
