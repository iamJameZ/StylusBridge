/* C ABI for stylusbridge-core (Rust). Mirrors stylusbridge-core/src/ffi.rs.
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */
#ifndef INKBRIDGE_H
#define INKBRIDGE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct InkStylus InkStylus;

InkStylus* ink_stylus_new(void);
void       ink_stylus_free(InkStylus* handle);

/* Returns 0 on success, -1 on error (message copied into err_buf). */
int  ink_stylus_init_uinput(InkStylus* handle, const char* name, char* err_buf, size_t err_len);
void ink_stylus_destroy_uinput(InkStylus* handle);

/* Feeds raw wire bytes; returns bitmask: 1 = pen frames written,
 * 2 = tablet size changed, negative = write error. */
int  ink_stylus_feed(InkStylus* handle, const uint8_t* data, size_t len);
void ink_stylus_note_stream_alive(InkStylus* handle);
void ink_stylus_release_pen(InkStylus* handle);
void ink_stylus_watchdog_tick(InkStylus* handle);
void ink_stylus_reset_decoder(InkStylus* handle);

/* Mapped sample for the native canvas companion. x/y are the same 0..65535
 * absolute values placed in uinput ABS_X/ABS_Y; pressure is post-curve, 0..1. */
typedef struct InkPenSample {
    int32_t x, y;
    float pressure;
    int32_t tilt_x, tilt_y;
    uint8_t tool;           /* 1 = pen, 2 = eraser */
    uint8_t touching;       /* 0 or 1 */
    uint8_t button_pressed;
    uint8_t hovering;       /* 1 while stylus is in hover proximity */
    uint64_t timestamp_ns;
} InkPenSample;

typedef void (*InkPenSampleCb)(void* ctx, const InkPenSample* sample);
/* Idempotent; cb == NULL unregisters; NULL handle is a no-op. The callback is
 * invoked with the core handle locked and must not block. */
void ink_stylus_set_canvas_sink(InkStylus* handle, InkPenSampleCb cb, void* ctx);
/* When disabled, pen frames are only delivered to the canvas sink (no uinput writes). */
void ink_stylus_set_uinput_enabled(InkStylus* handle, bool enabled);

void ink_stylus_set_target_screen(InkStylus* handle, int32_t x, int32_t y, int32_t w, int32_t h);
void ink_stylus_set_total_geometry(InkStylus* handle, int32_t x, int32_t y, int32_t w, int32_t h);
void ink_stylus_set_input_resolution(InkStylus* handle, int32_t w, int32_t h);
int  ink_stylus_set_tablet_size(InkStylus* handle, int32_t w, int32_t h);
bool ink_stylus_tablet_size(InkStylus* handle, int32_t* w, int32_t* h);
void ink_stylus_set_swap_axis(InkStylus* handle, bool swap);
void ink_stylus_set_keep_proportions(InkStylus* handle, bool keep);
void ink_stylus_set_pen_button(InkStylus* handle, int32_t function);
void ink_stylus_set_pressure_curve(InkStylus* handle, const double* xy_points, size_t count);
float ink_stylus_current_pressure(InkStylus* handle);

/* Wi-Fi transport (Rust-owned TCP/UDP discovery + handshake). Event codes:
 * 0 status(text), 1 connected(address), 2 disconnected, 3 notFound,
 * 4 passwordRejected, 5 losesTablet(local IPv4 text). */
typedef struct InkWifiTransport InkWifiTransport;
typedef void (*InkWifiEventCb)(void* ctx, int event, const char* text);
typedef void (*InkWifiDataCb)(void* ctx, const uint8_t* data, size_t len);
typedef uint32_t (*InkWifiAddressesCb)(void* ctx, int kind, uint32_t* out, size_t cap);
InkWifiTransport* ink_wifi_new(void* ctx, InkWifiEventCb event_cb,
                               InkWifiDataCb data_cb, InkWifiAddressesCb addresses_cb);
void ink_wifi_free(InkWifiTransport* handle);
/* known_ipv4 == 0 means no known address. raw_data_path reflects onRawData. */
void ink_wifi_start(InkWifiTransport* handle, uint16_t port, const char* password,
                    uint32_t known_ipv4, uint64_t link_timeout_ms, bool raw_data_path);
void ink_wifi_stop(InkWifiTransport* handle);

/* Wi-Fi handshake v2 HMAC helpers (nonce size 16, MAC size 32). */
int ink_pc_proof(const char* password, const uint8_t* tablet_nonce,
                 const uint8_t* pc_nonce, uint8_t* out_mac);
int ink_tablet_proof(const char* password, const uint8_t* tablet_nonce,
                     const uint8_t* pc_nonce, uint8_t* out_mac);
int ink_packet_size(void);
const char* ink_version_string(void);

#ifdef __cplusplus
}
#endif

#endif /* INKBRIDGE_H */
