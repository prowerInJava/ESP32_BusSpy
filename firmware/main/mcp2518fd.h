#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"
#include "freertos/FreeRTOS.h"
#include "sdkconfig.h"

#if CONFIG_BUSSPY_HW_SINGLE_MCP
#define MCP2518FD_COUNT 1
#else
#define MCP2518FD_COUNT 2
#endif
#define MCP2518FD_MAX_DATA 64

typedef struct mcp2518fd mcp2518fd_t;

mcp2518fd_t *mcp2518fd_get(unsigned index);

typedef struct {
    uint32_t id;
    uint8_t dlc;
    bool extended;
    bool fd;
    bool brs;
    bool esi;
    bool rtr;
    uint64_t timestamp_us;   /* Controller-local 64-bit hardware TBC */
    uint32_t timestamp_generation;
    uint8_t data[MCP2518FD_MAX_DATA];
} mcp2518fd_frame_t;

typedef enum {
    MCP_TDC_OFF = 0,
    MCP_TDC_AUTO = 1,
    MCP_TDC_MANUAL = 2,
} mcp_tdc_mode_t;

/* TOSUN TLIBCANFDControllerType equivalent. */
typedef enum {
    MCP_CTRL_CLASSIC = 0,
    MCP_CTRL_ISO_FD = 1,
    MCP_CTRL_NON_ISO_FD = 2,
} mcp_ctrl_type_t;

/* Normal / ACK-off (listen-only) / internal loopback. */
typedef enum {
    MCP_MODE_NORMAL = 0,
    MCP_MODE_LISTEN_ONLY = 1,
    MCP_MODE_INTERNAL_LOOPBACK = 2,
} mcp_ctrl_mode_t;

#define MCP_MAX_FILTERS 8

typedef struct {
    uint32_t id;        /* 29-bit identifier value */
    uint32_t mask;      /* 0 = accept everything */
    bool extended;
} mcp_filter_t;

/* Off/Auto/Manual. Manual offset is -64..63 system-clock counts (25 ns @ 40 MHz). */
esp_err_t mcp2518fd_set_tdc(mcp2518fd_t *dev, uint8_t mode, int8_t offset);
esp_err_t mcp2518fd_get_tdc(mcp2518fd_t *dev, uint8_t *mode, int8_t *offset);

/* Sweep manual TDCO against the live bus and return the best offset, or -1
 * when no offset could transmit cleanly. Blocks for a few seconds. */
int8_t mcp2518fd_calibrate_tdc(mcp2518fd_t *dev);

/* Initialize the selected SPI bus/controller, leaving it offline in Configuration. */
esp_err_t mcp2518fd_init(mcp2518fd_t *dev);

/* Reconfigure the controller for the configured CAN-FD timing. */
esp_err_t mcp2518fd_set_normal(mcp2518fd_t *dev);
/* Change arbitration/data bitrate and sample point at runtime. */
esp_err_t mcp2518fd_set_bitrate(mcp2518fd_t *dev, uint32_t arb_kbps,
                                uint32_t data_kbps, uint8_t sample_point);
esp_err_t mcp2518fd_set_internal_loopback(mcp2518fd_t *dev);

/* Controller type (Classic / ISO FD / non-ISO FD) and mode. Persisted. */
esp_err_t mcp2518fd_set_ctrl_type(mcp2518fd_t *dev, uint8_t type);
esp_err_t mcp2518fd_set_ctrl_mode(mcp2518fd_t *dev, uint8_t mode);
uint8_t mcp2518fd_get_ctrl_type(mcp2518fd_t *dev);
uint8_t mcp2518fd_get_ctrl_mode(mcp2518fd_t *dev);

/* Raw MCP2518FD NBTCFG/DBTCFG registers (TOSUN raw-parameter mode). */
esp_err_t mcp2518fd_set_raw_timing(mcp2518fd_t *dev, uint32_t nbcfg, uint32_t dbcfg);
bool mcp2518fd_get_raw_timing(mcp2518fd_t *dev, uint32_t *nbcfg, uint32_t *dbcfg);
bool mcp2518fd_is_raw_timing(mcp2518fd_t *dev);

/* Hardware acceptance filters mapped onto FIFO1. count=0 accepts all. */
esp_err_t mcp2518fd_set_filters(mcp2518fd_t *dev, const mcp_filter_t *filters,
                                size_t count);
size_t mcp2518fd_get_filter_count(mcp2518fd_t *dev);

/* Active timing as actually programmed, plus decoded kbit/s. */
esp_err_t mcp2518fd_get_active_timing(mcp2518fd_t *dev, uint32_t *arb_nbcfg,
                                      uint32_t *data_nbcfg);
uint32_t mcp2518fd_arb_kbps(mcp2518fd_t *dev);
uint32_t mcp2518fd_data_kbps(mcp2518fd_t *dev);
uint8_t mcp2518fd_sample_point(mcp2518fd_t *dev);

/* RX FIFO still holds at least one frame. */
bool mcp2518fd_rx_pending(mcp2518fd_t *dev);

/* Per-type RX counters since init/reset. */
void mcp2518fd_get_rx_stats(mcp2518fd_t *dev, uint32_t *standard, uint32_t *extended,
                            uint32_t *remote, uint32_t *fd, uint32_t *classic);

/* Stop/restore CAN traffic without touching the saved TDC setting.
 * Offline enters Configuration mode and aborts the pending TXQ object. */
esp_err_t mcp2518fd_set_offline(mcp2518fd_t *dev);
bool mcp2518fd_is_offline(mcp2518fd_t *dev);
bool mcp2518fd_is_ready(mcp2518fd_t *dev);

/* Full controller reset: reset registers, reapply timing/FIFO/TDC, Normal FD. */
esp_err_t mcp2518fd_reset(mcp2518fd_t *dev);

esp_err_t mcp2518fd_send(mcp2518fd_t *dev, const mcp2518fd_frame_t *frame,
                        TickType_t timeout);
/* Wait until the TXQ can accept one more frame and return the object address
 * to fill. Callers that must not commit state (E2E counters, deadlines) before
 * the frame is guaranteed to be queued reserve first, then queue at the
 * address. The object is not held: the caller must serialize every TXQ writer
 * until it queues. */
esp_err_t mcp2518fd_txq_reserve(mcp2518fd_t *dev, int64_t timeout_us,
                                uint32_t *address_out);
/* Queue a frame into the object address returned by mcp2518fd_txq_reserve(). */
esp_err_t mcp2518fd_send_queued_at(mcp2518fd_t *dev,
                                   const mcp2518fd_frame_t *frame,
                                   uint32_t user_address);
/* Wait for a queued frame to leave the controller and report whether it went
 * out cleanly. Releases the device mutex between samples. */
esp_err_t mcp2518fd_txq_drain_result(mcp2518fd_t *dev, int64_t timeout_us);
/* Number of times the TXQ had to be dropped to get past a one-shot message
 * whose transmission already failed. */
uint32_t mcp2518fd_txq_flush_count(mcp2518fd_t *dev);
/* Poll the RX FIFO. Returns ESP_ERR_NOT_FOUND when no frame is pending. */
esp_err_t mcp2518fd_receive(mcp2518fd_t *dev, mcp2518fd_frame_t *frame);

esp_err_t mcp2518fd_read_reg(mcp2518fd_t *dev, uint16_t address, uint32_t *value);
esp_err_t mcp2518fd_write_reg(mcp2518fd_t *dev, uint16_t address, uint32_t value);

/* Diagnostics */
uint32_t mcp2518fd_debug_devinfo(mcp2518fd_t *dev);
uint32_t mcp2518fd_debug_osc(mcp2518fd_t *dev);
uint32_t mcp2518fd_debug_trec(mcp2518fd_t *dev);
uint32_t mcp2518fd_timestamp_us(mcp2518fd_t *dev);
esp_err_t mcp2518fd_read_timestamp(mcp2518fd_t *dev, uint64_t *timestamp_us,
                                    uint32_t *generation);
/* Poll each initialized controller and drain RX at least once per 2^32 us.
 * RX timestamps may predate the latest poll; reset restarts the time base. */
uint64_t mcp2518fd_timestamp_us64(mcp2518fd_t *dev);
void mcp2518fd_poll_timestamp(mcp2518fd_t *dev);
/* RX FIFO overflow events since init/reset, not an exact lost-frame count. */
uint32_t mcp2518fd_get_rx_drop(mcp2518fd_t *dev);
