#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"
#include "mcp2518fd.h"

/* Start the UART0 BSTP link and its receive task. */
esp_err_t bstp_link_start(void);

/* Send one received CAN frame as RX_FRAME. ts_us is already in the CAN-FD 1
 * master domain (zero if unsynchronized). Valid endpoint IDs are 0 and 3. */
void bstp_link_send_rx(const mcp2518fd_frame_t *frame, uint8_t channel,
                       uint64_t ts_us);

/* Send bounded RX_FRAME packets. Frame timestamps must already be converted
 * by the RX task to the CAN-FD 1 master domain; the link does not convert twice. */
void bstp_link_send_rx_batch(const mcp2518fd_frame_t *frames, size_t count,
                             uint8_t channel);

/* Echo with F_TX. Unlike RX, input timestamps here are controller-local TBC;
 * the link converts to the master domain (zero while unsynchronized). */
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
