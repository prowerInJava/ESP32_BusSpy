#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"
#include "mcp2518fd.h"

/* Start the UART0 BSTP link and its receive task. */
esp_err_t bstp_link_start(void);

/* Send one received CAN frame to the host as an RX_FRAME packet. */
void bstp_link_send_rx(const mcp2518fd_frame_t *frame, uint8_t channel,
                       uint64_t ts_us);

/* Send several received frames in one or more bounded RX_FRAME packets. */
void bstp_link_send_rx_batch(const mcp2518fd_frame_t *frames, size_t count,
                             uint8_t channel);

/* Echo a device-transmitted frame, with its MCP TBC timestamp and F_TX. */
void bstp_link_send_tx(const mcp2518fd_frame_t *frame, uint8_t channel);

/* Update the device-side TX counters used in STAT. */
void bstp_link_note_tx(bool ok, const mcp2518fd_frame_t *frame);

/* Read the device-side counters for the local display. */
void bstp_link_get_counters(uint32_t *rx, uint32_t *tx, uint32_t *fail);

/* True when a host packet was seen within the last 3 seconds. */
bool bstp_link_host_connected(void);

/* True when repeated bus probe frames were not acknowledged. */
bool bstp_link_bus_fault(void);

/* Feed bytes received from the native USB CDC endpoint. */
void bstp_link_usb_rx(const uint8_t *data, size_t length);
