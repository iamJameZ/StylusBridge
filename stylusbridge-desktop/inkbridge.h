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
