// Guarda en Matroska lo que manda la cámara, sin recomprimir.
#include <libavformat/avformat.h>
#include <string.h>
#include <time.h>

int grabador_cerrar(AVFormatContext *f) {
    if (!f) return 0;
    int r = av_write_trailer(f);
    int c = avio_closep(&f->pb);
    avformat_free_context(f);
    return r < 0 ? r : c;
}

AVFormatContext *grabador_abrir(const char *ruta, int ancho, int alto,
                                const uint8_t *parametros, int largo) {
    AVFormatContext *f = NULL;
    if (avformat_alloc_output_context2(&f, NULL, "matroska", ruta) < 0) return NULL;
    AVStream *v = avformat_new_stream(f, NULL);
    AVStream *a = avformat_new_stream(f, NULL);
    if (!v || !a) goto fallo;
    v->time_base = a->time_base = (AVRational){1, 1000};
    v->codecpar->codec_type = AVMEDIA_TYPE_VIDEO;
    v->codecpar->codec_id = AV_CODEC_ID_H264;
    v->codecpar->width = ancho;
    v->codecpar->height = alto;
    v->codecpar->extradata = av_mallocz(largo + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!v->codecpar->extradata) goto fallo;
    memcpy(v->codecpar->extradata, parametros, largo);
    v->codecpar->extradata_size = largo;
    a->codecpar->codec_type = AVMEDIA_TYPE_AUDIO;
    a->codecpar->codec_id = AV_CODEC_ID_PCM_ALAW;
    a->codecpar->sample_rate = 8000;
    a->codecpar->bits_per_coded_sample = 8;
    av_channel_layout_default(&a->codecpar->ch_layout, 1);
    // Si la app se cae, lo grabado hasta ahí queda en el disco.
    f->flags |= AVFMT_FLAG_FLUSH_PACKETS;
    if (avio_open(&f->pb, ruta, AVIO_FLAG_WRITE) < 0) goto fallo;
    if (avformat_write_header(f, NULL) < 0) {
        avio_closep(&f->pb);
        goto fallo;
    }
    return f;
fallo:
    avformat_free_context(f);
    return NULL;
}

// `pista`: 0 video, 1 sonido. `ms` desde el inicio de la grabación.
int grabador_escribir(AVFormatContext *f, int pista, const uint8_t *datos, int largo,
                      int64_t ms, int duracion, int clave) {
    AVPacket *p = av_packet_alloc();
    if (!p) return AVERROR(ENOMEM);
    int r = av_new_packet(p, largo);
    if (r >= 0) {
        memcpy(p->data, datos, largo);
        p->stream_index = pista;
        p->pts = p->dts = ms;
        p->duration = duracion;
        if (clave) p->flags |= AV_PKT_FLAG_KEY;
        av_packet_rescale_ts(p, (AVRational){1, 1000}, f->streams[pista]->time_base);
        r = av_interleaved_write_frame(f, p);
    }
    av_packet_free(&p);
    return r;
}

// Fecha y hora local para nombres de archivo. `salida` mide 32 bytes.
void hora_local(char *salida) {
    time_t ahora = time(NULL);
    struct tm partes;
    localtime_r(&ahora, &partes);
    strftime(salida, 32, "%Y-%m-%d_%H-%M-%S", &partes);
}
