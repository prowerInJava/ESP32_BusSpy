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
    uint8_t data[MCP2518FD_MAX_DATA];
} mcp2518fd_frame_t;

/* Initialize SPI2 and the controller at 500 kbit/s nominal, no data phase. */
esp_err_t mcp2518fd_init(void);

/* Reconfigure the controller for 500 kbit/s classic CAN. */
esp_err_t mcp2518fd_set_normal(void);
esp_err_t mcp2518fd_set_internal_loopback(void);

esp_err_t mcp2518fd_send(const mcp2518fd_frame_t *frame, TickType_t timeout);
/* Poll the RX FIFO. Returns ESP_ERR_NOT_FOUND when no frame is pending. */
esp_err_t mcp2518fd_receive(mcp2518fd_frame_t *frame);

esp_err_t mcp2518fd_read_reg(uint16_t address, uint32_t *value);
esp_err_t mcp2518fd_write_reg(uint16_t address, uint32_t value);

/* Diagnostics */
uint32_t mcp2518fd_debug_devinfo(void);
uint32_t mcp2518fd_debug_osc(void);
uint32_t mcp2518fd_debug_trec(void);
