/* Minimal C wrapper around the vendored miniaudio single-header library.
 * All original Krypton Egg DIG tracks are 8-bit unsigned mono PCM at 11025 Hz.
 * We ask miniaudio for F32 mono @ 11025 Hz; miniaudio converts to the native
 * backend format/sample rate internally on Linux, Windows and macOS.
 */
#define MINIAUDIO_IMPLEMENTATION
#include "miniaudio.h"
#include <stdlib.h>

typedef void (*ke_audio_callback_t)(void *user, float *output, unsigned int frame_count);

typedef struct ke_audio_handle {
    ma_device device;
    ke_audio_callback_t callback;
    void *user;
} ke_audio_handle;

static void ke_audio_data_callback(ma_device *device, void *output, const void *input, ma_uint32 frame_count) {
    (void)input;
    ke_audio_handle *h = (ke_audio_handle *)device->pUserData;
    h->callback(h->user, (float *)output, frame_count);
}

void *ke_audio_start(unsigned int sample_rate, unsigned int channels, ke_audio_callback_t callback, void *user) {
    ke_audio_handle *h = (ke_audio_handle *)calloc(1, sizeof(ke_audio_handle));
    if (!h) {
        return NULL;
    }
    h->callback = callback;
    h->user = user;

    ma_device_config config = ma_device_config_init(ma_device_type_playback);
    config.playback.format = ma_format_f32;
    config.playback.channels = channels;
    config.sampleRate = sample_rate;
    config.dataCallback = ke_audio_data_callback;
    config.pUserData = h;

    if (ma_device_init(NULL, &config, &h->device) != MA_SUCCESS) {
        free(h);
        return NULL;
    }
    if (ma_device_start(&h->device) != MA_SUCCESS) {
        ma_device_uninit(&h->device);
        free(h);
        return NULL;
    }
    return h;
}

void ke_audio_stop(void *handle) {
    if (!handle) {
        return;
    }
    ke_audio_handle *h = (ke_audio_handle *)handle;
    ma_device_uninit(&h->device);
    free(h);
}
