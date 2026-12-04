/*
 * BusSpy board map - ESP32-S3-N16R8 DevKitC-compatible third-party board.
 *
 * Header order was read from the back silkscreen and verified on 2026-12-01
 * by pulling every safe GPIO up and shorting it to GND with
 * demo/gpio_scan_firmware. See docs/BOARD_PINOUT.md.
 *
 * Keep this file as the single source of truth for pin assignments. Do not
 * move P0 (CAN-FD 1 + OLED) pins: they are wired on the current prototype.
 */
#pragma once

/* OLED (SSD1306/SSD1315), 128x64, I2C address 0x3C or 0x3D. */
#define BOARD_OLED_SDA_GPIO 7   /* J1.7  */
#define BOARD_OLED_SCL_GPIO 8   /* J1.12 */

/* P0: MCP2518FD CAN-FD controller #1 on SPI2. */
#define BOARD_CAN1_INT_GPIO  9  /* J1.15 */
#define BOARD_CAN1_CS_GPIO  10  /* J1.16 */
#define BOARD_CAN1_MOSI_GPIO 11 /* J1.17 */
#define BOARD_CAN1_SCK_GPIO 12  /* J1.18 */
#define BOARD_CAN1_MISO_GPIO 13 /* J1.19 */
/* Optional MCP CLKO reference; development wiring, conflicts with CAN2.0B2 INT. */
#define BOARD_CAN1_CLKO_GPIO 14 /* J1.20 */

/* P1: second CAN-FD controller, SPI3. */
#define BOARD_CAN2_INT_GPIO  5  /* J1.5  */
#define BOARD_CAN2_CS_GPIO   6  /* J1.6  */
#define BOARD_SPI3_SCK_GPIO  18 /* J1.11 */
#define BOARD_SPI3_MOSI_GPIO 17 /* J1.10 */
#define BOARD_SPI3_MISO_GPIO 16 /* J1.9  */

/* On-board WS2812 RGB LED. */
#define BOARD_RGB_LED_GPIO  48  /* J2.16 */

/* BOOT button; GPIO0 is also an ESP32-S3 boot strap. */
#define BOARD_BOOT_GPIO     0

/*
 * Reserved / do not use:
 *   GPIO19/20     native USB D-/D+
 *   GPIO35-37     Octal PSRAM (chip-level GPIO33-37)
 *   GPIO39-42     JTAG
 *   GPIO43/44     UART0 / CH343P console
 *   GPIO0/3/45/46 boot straps
 */
