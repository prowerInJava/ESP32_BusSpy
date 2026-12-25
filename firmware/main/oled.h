#pragma once

#include <stdbool.h>
#include <stdint.h>

#include "esp_err.h"

#define OLED_WIDTH 128
#define OLED_HEIGHT 64
#define OLED_PAGES (OLED_HEIGHT / 8)

/* Probe 0x3C/0x3D, configure the panel, and leave the display on. */
esp_err_t oled_init(void);

/* Write a full-screen pattern (0x00 = black, 0xFF = white) and flush it.
 * This overwrites every GDDRAM byte, clearing any image left by a previous
 * firmware or by the panel retaining RAM across an ESP32 reset. */
esp_err_t oled_fill(uint8_t pattern);

/* Clear only the in-RAM framebuffer; call oled_flush() to push it. */
void oled_clear_buffer(void);

/* Draw 5x7 ASCII text at (x, y). Unsupported characters are skipped. */
void oled_draw_text(const char *text, int x, int y);

/* Single pixel and line primitives (for small status icons). */
void oled_set_pixel(int x, int y, bool on);
void oled_draw_line(int x0, int y0, int x1, int y1);

/* Right-align text ending at right_x. */
void oled_draw_text_right(const char *text, int right_x, int y);

/* Push the framebuffer to the panel. Only pages whose content changed since
 * the last flush are written; the first flush after oled_init() and every
 * oled_fill() write all of them. */
esp_err_t oled_flush(void);

/* Pages written and time spent in the most recent oled_flush(). */
uint8_t oled_last_pages(void);
uint32_t oled_last_flush_us(void);

/* Set SSD1306 contrast (0x00..0x7F); used for the low-brightness sleep screen. */
esp_err_t oled_set_contrast(uint8_t value);
