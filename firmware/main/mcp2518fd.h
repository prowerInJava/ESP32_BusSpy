#pragma once

#include <stdbool.h>
#include <stdint.h>

#include "esp_err.h"
#include "freertos/FreeRTOS.h"

#define MCP2518FD_MAX_DATA 64

typedef struct {
    uint32_t id;
    uint8_t dlc;
    bool extended;
    bool fd;
    bool brs;
    bool esi;
    uint64_t timestamp_us;   /* RX only; 64-bit extended hardware TBC */
    uint8_t data[MCP2518FD_MAX_DATA];
} mcp2518fd_frame_t;

typedef enum {
    MCP_TDC_OFF = 0,
    MCP_TDC_AUTO = 1,
    MCP_TDC_MANUAL = 2,
} mcp_tdc_mode_t;

/* Off/Auto/Manual. Manual offset is -64..63 system-clock counts (25 ns @ 40 MHz). */
esp_err_t mcp2518fd_set_tdc(uint8_t mode, int8_t offset);
esp_err_t mcp2518fd_get_tdc(uint8_t *mode, int8_t *offset);

/* Sweep manual TDCO against the live bus and return the best offset, or -1
 * when no offset could transmit cleanly. Blocks for a few seconds. */
int8_t mcp2518fd_calibrate_tdc(void);

/* Initialize SPI2 and the controller at 500 kbit/s nominal, no data phase. */
esp_err_t mcp2518fd_init(void);

/* Reconfigure the controller for the configured CAN-FD timing. */
esp_err_t mcp2518fd_set_normal(void);
/* Change arbitration/data bitrate and sample point at runtime. */
esp_err_t mcp2518fd_set_bitrate(uint32_t arb_kbps, uint32_t data_kbps,
                                uint8_t sample_point);
esp_err_t mcp2518fd_set_internal_loopback(void);

/* Stop/restore CAN traffic without touching the saved TDC setting.
 * Offline enters Configuration mode and aborts the pending TXQ object. */
esp_err_t mcp2518fd_set_offline(void);
bool mcp2518fd_is_offline(void);
bool mcp2518fd_is_ready(void);

/* Full controller reset: reset registers, reapply timing/FIFO/TDC, Normal FD. */
esp_err_t mcp2518fd_reset(void);

esp_err_t mcp2518fd_send(const mcp2518fd_frame_t *frame, TickType_t timeout);
/* Poll the RX FIFO. Returns ESP_ERR_NOT_FOUND when no frame is pending. */
esp_err_t mcp2518fd_receive(mcp2518fd_frame_t *frame);

esp_err_t mcp2518fd_read_reg(uint16_t address, uint32_t *value);
esp_err_t mcp2518fd_write_reg(uint16_t address, uint32_t value);

/* Diagnostics */
uint32_t mcp2518fd_debug_devinfo(void);
uint32_t mcp2518fd_debug_osc(void);
uint32_t mcp2518fd_debug_trec(void);
uint32_t mcp2518fd_timestamp_us(void);
/* 32-bit TBC extended to a monotonic 64-bit microsecond counter. */
uint64_t mcp2518fd_timestamp_us64(void);
void mcp2518fd_poll_timestamp(void);
/* RX FIFO overflow count since init/reset. */
uint32_t mcp2518fd_get_rx_drop(void);
