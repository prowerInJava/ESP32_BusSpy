#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"
#include "mcp2518fd.h"

/* Start the UART0 BSTP link and its receive task. */
esp_err_t bstp_link_start(void);

/* Run one due bus-health probe pass from the status task. */
void bstp_link_poll_bus_health(void);

/* Queue one received CAN frame for batched host delivery. ts_us is already in
 * the CAN-FD 1 master domain (zero if unsynchronized). Valid endpoints are 0 and 3. */
void bstp_link_send_rx(const mcp2518fd_frame_t *frame, uint8_t channel,
                       uint64_t ts_us);

/* Queue bounded RX_FRAME batches in the per-endpoint host ring. Timestamps
 * must already be converted by the RX task to the CAN-FD 1 master domain. */
void bstp_link_send_rx_batch(const mcp2518fd_frame_t *frames, size_t count,
                             uint8_t channel);

/* Queue F_TX echoes for batched host delivery. Input timestamps are
 * controller-local TBC; count is capped at six frames per call. */
void bstp_link_send_tx_batch(const mcp2518fd_frame_t *frames, size_t count,
                             uint8_t channel);

/* Queue one F_TX echo for batched host delivery. The CAN frame is already on
 * the bus; input timestamps are controller-local TBC. */
void bstp_link_send_tx(const mcp2518fd_frame_t *frame, uint8_t channel);

/* Update the selected endpoint's device-side TX counters used in STAT. */
void bstp_link_note_tx(uint8_t channel, bool ok, const mcp2518fd_frame_t *frame);

/* Atomic counter snapshot; unsupported endpoints return zero counters. */
void bstp_link_get_counters(uint8_t channel, uint32_t *rx, uint32_t *tx,
                            uint32_t *fail);

/* True when a host packet was seen within the last 3 seconds. */
bool bstp_link_host_connected(void);

/* True when repeated bus probe frames were not acknowledged. */
bool bstp_link_bus_fault(uint8_t channel);

/* True only after a bus probe has been acknowledged since the last failure. */
bool bstp_link_bus_ack_confirmed(uint8_t channel);

/* Feed bytes received from the native USB CDC endpoint. */
void bstp_link_usb_rx(const uint8_t *data, size_t length);
