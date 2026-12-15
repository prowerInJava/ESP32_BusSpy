#include "bstp_link.h"
#include "clock_sync.h"
#include "esp_app_desc.h"
#include "esp_mac.h"

#include <stdio.h>
#include <string.h>

#include "driver/uart.h"
#include "esp_check.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "soc/rtc_cntl_reg.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/stream_buffer.h"
#include "freertos/task.h"

#include "clock_ref.h"
#include "rgb_status.h"
#include "usb_link.h"
#include "wifi_portal.h"
#define BSTP_MAGIC 0x50545342u
#define BSTP_VERSION 1
#if CONFIG_BUSSPY_HW_SINGLE_MCP
#define HW_VERSION "BSP-HW-0.1.0"
#define HW_PROFILE "ESP32-S3 + 1x MCP2518FD (single CAN-FD)"
#else
#define HW_VERSION "BSP-HW-0.2.0"
#define HW_PROFILE "ESP32-S3 + 2x MCP2518FD (dual CAN-FD)"
#endif
#define BSTP_UART UART_NUM_0
#define BSTP_BAUD 115200
#define BSTP_BUF_SIZE 1024
#define BSTP_MAX_PAYLOAD 512

#define MSG_HELLO 0x01
#define MSG_CFG_SET 0x02
#define MSG_CFG_GET 0x03
#define MSG_GET_DEVICE_INFO 0x04
#define MSG_TX_FRAME 0x10
#define MSG_CYC_SET 0x11
#define MSG_FILTER_SET 0x12
#define MSG_CTRL 0x13
#define MSG_CFG_CALIBRATE 0x14
#define MSG_E2E_SET 0x17
#define MSG_HELLO_ACK 0x81
#define MSG_CFG_ACK 0x82
#define MSG_CFG_INFO 0x84
#define MSG_DEVICE_INFO 0x85
#define MSG_CTRL_ACK 0x83
#define MSG_RX_FRAME 0x90
#define MSG_STAT 0x91
#define MSG_TX_ACK 0x92

/* HELLO_ACK feature flags. Bit 0: RX_FRAME.seq is a real packet counter. */
#define HELLO_FLAG_RX_SEQ 0x01
#define HELLO_FLAG_TX_ECHO 0x02
#define HELLO_FLAG_DEVICE_INFO 0x04

/* Packet header flags: request a TX_ACK for this TX_FRAME batch. */
#define HDR_FLAG_ACK_REQ 0x01

/* CFG_SET extension options. */
#define CFG_OPT_ECHO_TX 0x01
#define CFG_OPT_AUTO_STATS 0x02

/* CFG_INFO capability bits (must match core/bstp.py Capability). */
#define CAP_RAW_TIMING (1u << 0)
#define CAP_HW_FILTER (1u << 1)
#define CAP_CLASSIC (1u << 2)
#define CAP_ISO_FD (1u << 3)
#define CAP_NON_ISO_FD (1u << 4)
#define CAP_LISTEN_ONLY (1u << 5)
#define CAP_ECHO_TX (1u << 6)
#define CAP_AUTO_STATS (1u << 7)
#define CAP_CYC_PAUSE (1u << 8)
#define CAP_NO_COMPENSATION (1u << 9)
#define CAP_E2E_PRETX (1u << 10)
#define CAP_TYPED_STATS (1u << 11)
#define CAP_TX_ACK (1u << 12)
#define CAP_CFG_GET (1u << 13)

/* CYC_SET record operations and mode flags. */
#define CYC_OP_SET 0
#define CYC_OP_DELETE 1
#define CYC_OP_PAUSE 2
#define CYC_OP_RESUME 3
#define CYC_FLAG_NO_COMPENSATION 0x01

#define MAX_E2E_GROUPS 16
#define MAX_HW_FILTERS 8

/* DEVICE_INFO TLV types and endpoint capability bits (BSTP 0x85). */
#define DEVT_MODEL 1
#define DEVT_HW_VERSION 2
#define DEVT_HW_PROFILE 3
#define DEVT_SERIAL 4
#define DEVT_ENDPOINT 5
#define DEVT_FIRMWARE 6
#define DEVT_POWER_POLICY 7

#if CONFIG_BUSSPY_DEEP_SLEEP
#define POWER_POLICY "auto-sleep"
#else
#define POWER_POLICY "no-sleep"
#endif

#define EP_BUS_CAN 0
#define EP_BUS_ETH 1

#define EP_MODE_CLASSIC (1u << 0)
#define EP_MODE_FD (1u << 1)
#define EP_MODE_ISO (1u << 2)
#define EP_MODE_NON_ISO (1u << 3)
#define EP_MODE_BRS (1u << 4)
#define EP_MODE_LISTEN (1u << 5)
#define EP_MODE_LOOPBACK (1u << 6)

#define EP_FEAT_HW_FILTER (1u << 0)
#define EP_FEAT_TIMESTAMP (1u << 1)
#define EP_FEAT_TX_ACK (1u << 2)
#define EP_FEAT_E2E_PRETX (1u << 3)
#define EP_FEAT_CYC_PAUSE (1u << 4)
#define EP_FEAT_NO_COMP (1u << 5)

typedef struct {
    uint8_t id;
    uint8_t bus_type;
    bool present;
    uint8_t mode_bits;
    uint32_t max_arb_kbps;
    uint32_t max_data_kbps;
    uint16_t feature_bits;
    const char *label;
} bstp_endpoint_desc_t;

/* Static SKU profile: no board EEPROM/strap is available, so the firmware
 * declares what this build was compiled for instead of faking detection. */
static const bstp_endpoint_desc_t s_endpoints[] = {
    {0, EP_BUS_CAN, true,
     EP_MODE_CLASSIC | EP_MODE_FD | EP_MODE_ISO | EP_MODE_NON_ISO |
         EP_MODE_BRS | EP_MODE_LISTEN | EP_MODE_LOOPBACK,
     1000, 8000,
     EP_FEAT_HW_FILTER | EP_FEAT_TIMESTAMP | EP_FEAT_TX_ACK |
         EP_FEAT_E2E_PRETX | EP_FEAT_CYC_PAUSE | EP_FEAT_NO_COMP,
     "CAN-FD 1"},
    {1, EP_BUS_CAN, false, EP_MODE_CLASSIC, 1000, 0, 0, "CAN 2.0B 1"},
    {2, EP_BUS_ETH, false, 0, 0, 0, 0, "Ethernet"},
    {3, EP_BUS_CAN, MCP2518FD_COUNT > 1,
     EP_MODE_CLASSIC | EP_MODE_FD | EP_MODE_ISO | EP_MODE_NON_ISO |
         EP_MODE_BRS | EP_MODE_LISTEN | EP_MODE_LOOPBACK,
     1000, 8000,
     EP_FEAT_HW_FILTER | EP_FEAT_TIMESTAMP | EP_FEAT_TX_ACK |
         EP_FEAT_E2E_PRETX | EP_FEAT_CYC_PAUSE | EP_FEAT_NO_COMP,
     "CAN-FD 2"},
    {4, EP_BUS_CAN, false, EP_MODE_CLASSIC, 1000, 0, 0, "CAN 2.0B 2"},
    {5, EP_BUS_CAN, false, EP_MODE_CLASSIC, 1000, 0, 0, "CAN 2.0B 3"},
};
#define ENDPOINT_COUNT (sizeof(s_endpoints) / sizeof(s_endpoints[0]))

#define CTRL_BUS_ON 4
#define CTRL_BUS_OFF 5
#define CTRL_RESET 3
#define CTRL_WIFI_ON 8
#define CTRL_WIFI_OFF 9
#define CTRL_WIFI_POWER 11
#define CTRL_DOWNLOAD 12

#define ID_IDE (1u << 31)
#define ID_RTR (1u << 30)
#define ID_ERR (1u << 29)

#define F_FD 0x01
#define F_BRS 0x02
#define F_ESI 0x04
#define F_TX 0x08

typedef struct __attribute__((packed)) {
    uint32_t magic;
    uint8_t version;
    uint8_t msg_type;
    uint16_t seq;
    uint16_t payload_len;
    uint8_t flags;
    uint8_t reserved;
} bstp_header_t;

typedef struct __attribute__((packed)) {
    uint64_t ts_us;
    uint32_t raw_id;
    uint8_t chn;
    uint8_t len;
    uint8_t flags;
    uint8_t reserved;
} bstp_frame_hdr_t;

typedef struct __attribute__((packed)) {
    uint8_t channel;
    uint8_t tdc_mode;
    int8_t tdc_offset;
    uint8_t sample_point;
    uint32_t arb_kbps;
    uint32_t data_kbps;
    uint8_t flags;
    uint8_t reserved[3];
} bstp_cfg_t;

typedef struct __attribute__((packed)) {
    uint8_t status;
    uint8_t tdc_mode;
    int8_t tdc_offset;
    uint8_t sample_point;
    uint32_t arb_kbps;
    uint32_t data_kbps;
    int8_t recommended;
    uint8_t reserved[3];
} bstp_cfg_ack_t;

typedef struct __attribute__((packed)) {
    uint8_t ctrl_type;      /* 0 classic, 1 ISO FD, 2 non-ISO FD */
    uint8_t ctrl_mode;      /* 0 normal, 1 listen-only, 2 loopback */
    uint8_t timing_mode;    /* 0 baudrate, 1 raw NBTCFG/DBTCFG */
    uint8_t opt_flags;      /* CFG_OPT_* */
    uint32_t arb_nbcfg;
    uint32_t data_nbcfg;
    uint32_t reserved;
} bstp_cfg_ext_t;

typedef struct __attribute__((packed)) {
    uint8_t ctrl_type;
    uint8_t ctrl_mode;
    uint8_t filter_count;
    uint8_t opt_flags;
    uint32_t arb_nbcfg;
    uint32_t data_nbcfg;
    uint8_t reserved[4];
} bstp_cfg_ack_ext_t;

typedef struct __attribute__((packed)) {
    uint8_t profile;         /* 1 or 11 (0 = legacy G is host-side) */
    uint8_t counter_mod;
    uint8_t byte_offset;
    uint8_t data_length_bytes;
    uint16_t data_id;
    uint16_t counter_offset_bits;
    uint8_t crc_offset_bits;
    uint8_t data_id_mode;
    uint8_t counter_bits;
    uint8_t reserved;
    uint32_t counter_init;
} bstp_e2e_entry_t;

typedef struct {
    bool used;
    uint8_t profile;
    uint8_t counter_mod;
    uint8_t byte_offset;
    uint8_t data_length_bytes;
    uint16_t data_id;
    uint16_t counter_offset_bits;
    uint8_t crc_offset_bits;
    uint8_t data_id_mode;
    uint8_t counter_bits;
    uint32_t counter;
} e2e_group_t;

static const char *TAG = "bstp";
/* Only transport writes are global. CAN transactions and cyclic tables have
 * independent per-controller mutexes; never hold a spinlock across SPI/IO. */
static SemaphoreHandle_t s_tx_lock;
static portMUX_TYPE s_state_mux = portMUX_INITIALIZER_UNLOCKED;
#define BUS_PROBE_ID 0x7F0u
#define BUS_PROBE_PERIOD_MS 2000
#define BUS_PROBE_FAIL_LIMIT 3
#define BUS_PROBE_RECOVER_LIMIT 8
#define CAN_SEND_WAIT pdMS_TO_TICKS(3)
#define CAN_CONTROL_WAIT pdMS_TO_TICKS(20)
static uint8_t s_rx_buf[BSTP_BUF_SIZE];
static size_t s_rx_len;
static uint16_t s_rx_seq;              /* protected by the transport mutex */
static TickType_t s_last_host_tick;    /* protected by s_state_mux */

#define JITTER_SAMPLES 256
#define MAX_CYC_SLOTS 32              /* per endpoint */
typedef struct {
    bool used;
    bool no_comp;
    bool paused;
    bool precise;
    uint8_t channel;
    uint16_t slot_id;
    uint16_t e2e_idx;
    uint32_t period_us;
    int64_t next_due_mcp_us;
    int64_t pause_phase_us;
    uint32_t miss;
    mcp2518fd_frame_t frame;
} cyc_slot_t;

typedef struct {
    uint32_t rx_frames;
    uint32_t tx_frames;
    uint32_t tx_fail;
    uint32_t tx_echo_count;
    uint32_t peak_load_permille;
    uint32_t bus_probe_fail;
    bool bus_probe_seen;
    bool bus_fault;
    uint32_t jitter_us[JITTER_SAMPLES];
    uint32_t jitter_count;
    uint32_t jitter_index;
    uint64_t bus_busy_us;
    int64_t load_last_us;
} channel_stats_t;

typedef struct {
    const uint8_t channel;
    const unsigned physical_index;
    SemaphoreHandle_t can_lock;
    SemaphoreHandle_t cyc_lock;
    uint8_t opt_flags;                  /* s_state_mux */
    channel_stats_t stats;              /* s_state_mux */
    e2e_group_t e2e[MAX_E2E_GROUPS];      /* cyc_lock */
    cyc_slot_t cyc[MAX_CYC_SLOTS];       /* cyc_lock */
    mcp_filter_t hw_filters[MAX_HW_FILTERS]; /* can_lock */
    uint8_t hw_filter_count;
} channel_ctx_t;

static channel_ctx_t s_channels[] = {
    {.channel = 0, .physical_index = 0,
     .opt_flags = CFG_OPT_ECHO_TX | CFG_OPT_AUTO_STATS},
#if MCP2518FD_COUNT > 1
    {.channel = 3, .physical_index = 1,
     .opt_flags = CFG_OPT_ECHO_TX | CFG_OPT_AUTO_STATS},
#endif
};
#define CAN_CHANNEL_COUNT (sizeof(s_channels) / sizeof(s_channels[0]))
_Static_assert(MCP2518FD_COUNT == CAN_CHANNEL_COUNT,
               "BSTP channels must match the hardware profile");

/* Endpoint IDs are not physical indices. Unknown IDs must never fall back to
 * CAN1, including queries and malformed requests. */
static channel_ctx_t *channel_context(uint8_t channel)
{
    switch (channel) {
    case 0: return &s_channels[0];
#if MCP2518FD_COUNT > 1
    case 3: return &s_channels[1];
#endif
    default: return NULL;
    }
}

static mcp2518fd_t *channel_device(const channel_ctx_t *ctx)
{
    return ctx != NULL ? mcp2518fd_get(ctx->physical_index) : NULL;
}

static bool channel_ready(const channel_ctx_t *ctx)
{
    mcp2518fd_t *dev = channel_device(ctx);
    return dev != NULL && mcp2518fd_is_ready(dev);
}

static bool channel_can_transmit(const channel_ctx_t *ctx)
{
    mcp2518fd_t *dev = channel_device(ctx);
    return channel_ready(ctx) && !mcp2518fd_is_offline(dev) &&
           mcp2518fd_get_ctrl_mode(dev) != MCP_MODE_LISTEN_ONLY;
}

static uint8_t channel_options(channel_ctx_t *ctx)
{
    portENTER_CRITICAL(&s_state_mux);
    const uint8_t flags = ctx->opt_flags;
    portEXIT_CRITICAL(&s_state_mux);
    return flags;
}

static int64_t timebase_now_mcp(void)
{
    if (!clock_sync_channel_valid(0)) {
        return 0;
    }
    const int64_t now = clock_sync_esp_to_mcp(esp_timer_get_time());
    return now > 0 ? now : 0;
}

static int64_t timebase_mcp_to_esp(int64_t mcp_us)
{
    return mcp_us > 0 && clock_sync_channel_valid(0)
               ? clock_sync_mcp_to_esp((uint64_t)mcp_us) : 0;
}

static StreamBufferHandle_t s_usb_stream;

_Static_assert(sizeof(bstp_header_t) == 12, "BSTP header must be 12 bytes");
_Static_assert(sizeof(bstp_frame_hdr_t) == 16, "BSTP frame header must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_t) == 16, "BSTP config must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_ack_t) == 16, "BSTP ack must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_ext_t) == 16, "BSTP cfg ext must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_ack_ext_t) == 16, "BSTP ack ext must be 16 bytes");
_Static_assert(sizeof(bstp_e2e_entry_t) == 16, "BSTP E2E entry must be 16 bytes");

static void put_u32(uint8_t *p, uint32_t value)
{
    p[0] = (uint8_t)value;
    p[1] = (uint8_t)(value >> 8);
    p[2] = (uint8_t)(value >> 16);
    p[3] = (uint8_t)(value >> 24);
}

static uint32_t get_u32(const uint8_t *p)
{
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static void put_u64(uint8_t *p, uint64_t value)
{
    put_u32(p, (uint32_t)value);
    put_u32(p + 4, (uint32_t)(value >> 32));
}

static void note_jitter(channel_ctx_t *ctx, int64_t error_us)
{
    const uint32_t value = (uint32_t)(error_us < 0 ? -error_us : error_us);
    portENTER_CRITICAL(&s_state_mux);
    channel_stats_t *stats = &ctx->stats;
    stats->jitter_us[stats->jitter_index] = value;
    stats->jitter_index = (stats->jitter_index + 1) % JITTER_SAMPLES;
    if (stats->jitter_count < JITTER_SAMPLES) {
        stats->jitter_count++;
    }
    portEXIT_CRITICAL(&s_state_mux);
}

/* Sort only the private snapshot, never while holding a spinlock. */
static uint32_t jitter_p99(channel_stats_t *stats)
{
    const uint32_t count = stats->jitter_count;
    if (count == 0) {
        return 0;
    }
    uint32_t *copy = stats->jitter_us;
    for (uint32_t i = 1; i < count; i++) {
        const uint32_t value = copy[i];
        uint32_t j = i;
        while (j > 0 && copy[j - 1] > value) {
            copy[j] = copy[j - 1];
            j--;
        }
        copy[j] = value;
    }
    return copy[(count * 99u) / 100u];
}

/* Rough bus-time estimate; exact stuffing/CRC bits are not modelled. */
static uint32_t frame_bus_time(const mcp2518fd_frame_t *frame)
{
    if (frame == NULL) {
        return 0;
    }
    const uint32_t overhead = frame->extended ? 67u : 47u;
    return frame->fd ? overhead * 2u + (uint32_t)frame->dlc * 4u
                    : (overhead + (uint32_t)frame->dlc * 8u) * 2u;
}

static void send_packet(uint8_t msg_type, uint16_t seq,
                        const uint8_t *payload, uint16_t length)
{
    if (s_tx_lock == NULL) {
        return;
    }
    bstp_header_t header = {
        .magic = BSTP_MAGIC,
        .version = BSTP_VERSION,
        .msg_type = msg_type,
        .seq = seq,
        .payload_len = length,
        .flags = 0,
        .reserved = 0,
    };
    if (s_tx_lock != NULL) {
        xSemaphoreTake(s_tx_lock, portMAX_DELAY);
    }
    /* Allocate RX/echo sequence numbers in exactly the same order as writes.
     * Both CAN RX tasks and both cyclic tasks share this transport. */
    if (msg_type == MSG_RX_FRAME) {
        header.seq = s_rx_seq++;
    }
    if (usb_link_connected() && length <= BSTP_MAX_PAYLOAD) {
        uint8_t frame[sizeof(header) + BSTP_MAX_PAYLOAD];
        memcpy(frame, &header, sizeof(header));
        if (length != 0 && payload != NULL) {
            memcpy(frame + sizeof(header), payload, length);
        }
        esp_err_t usb_err = usb_link_write(frame, sizeof(header) + length);
        /* Control/STAT must win briefly over a full bulk RX queue. */
        if (usb_err == ESP_ERR_NO_MEM && msg_type != MSG_RX_FRAME) {
            for (int attempt = 0;
                 attempt < 20 && usb_err == ESP_ERR_NO_MEM &&
                 usb_link_connected(); attempt++) {
                vTaskDelay(pdMS_TO_TICKS(1));
                usb_err = usb_link_write(frame, sizeof(header) + length);
            }
        }
        if (usb_err == ESP_OK) {
            if (s_tx_lock != NULL) {
                xSemaphoreGive(s_tx_lock);
            }
            return;
        }
    }
    uart_write_bytes(BSTP_UART, &header, sizeof(header));
    if (length != 0 && payload != NULL) {
        uart_write_bytes(BSTP_UART, payload, length);
    }
    if (s_tx_lock != NULL) {
        xSemaphoreGive(s_tx_lock);
    }
}

/* Caller owns this channel's CAN mutex. No global CAN serialization. */
static esp_err_t can_send(channel_ctx_t *ctx, mcp2518fd_frame_t *frame)
{
    if (!channel_can_transmit(ctx)) {
        return ESP_ERR_INVALID_STATE;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    const esp_err_t err = mcp2518fd_read_timestamp(
        dev, &frame->timestamp_us, &frame->timestamp_generation);
    return err == ESP_OK ? mcp2518fd_send(dev, frame, CAN_SEND_WAIT) : err;
}

static esp_err_t can_send_locked(channel_ctx_t *ctx,
                                 mcp2518fd_frame_t *frame)
{
    if (ctx == NULL) {
        return ESP_ERR_INVALID_ARG;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_SEND_WAIT) != pdTRUE) {
        bstp_link_note_tx(ctx->channel, false, frame);
        return ESP_ERR_TIMEOUT;
    }
    const esp_err_t err = can_send(ctx, frame);
    bstp_link_note_tx(ctx->channel, err == ESP_OK, frame);
    xSemaphoreGive(ctx->can_lock);
    return err;
}

bool bstp_link_bus_fault(uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    portENTER_CRITICAL(&s_state_mux);
    const bool fault = ctx != NULL && ctx->stats.bus_fault;
    portEXIT_CRITICAL(&s_state_mux);
    return fault;
}

bool bstp_link_bus_ack_confirmed(uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    portENTER_CRITICAL(&s_state_mux);
    const bool confirmed = ctx != NULL && ctx->stats.bus_probe_seen &&
                           ctx->stats.bus_probe_fail == 0 &&
                           !ctx->stats.bus_fault;
    portEXIT_CRITICAL(&s_state_mux);
    return confirmed;
}

void bstp_link_note_tx(uint8_t channel, bool ok,
                        const mcp2518fd_frame_t *frame)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx == NULL) {
        return;
    }
    const uint32_t busy_us = ok ? frame_bus_time(frame) : 0;
    portENTER_CRITICAL(&s_state_mux);
    if (ok) {
        ctx->stats.tx_frames++;
        ctx->stats.bus_busy_us += busy_us;
    } else {
        ctx->stats.tx_fail++;
    }
    portEXIT_CRITICAL(&s_state_mux);
    if (ok) {
        rgb_status_note_tx();
    }
}

void bstp_link_get_counters(uint8_t channel, uint32_t *rx, uint32_t *tx,
                            uint32_t *fail)
{
    channel_ctx_t *ctx = channel_context(channel);
    portENTER_CRITICAL(&s_state_mux);
    if (rx) *rx = ctx != NULL ? ctx->stats.rx_frames : 0;
    if (tx) *tx = ctx != NULL ? ctx->stats.tx_frames : 0;
    if (fail) *fail = ctx != NULL ? ctx->stats.tx_fail : 0;
    portEXIT_CRITICAL(&s_state_mux);
}

bool bstp_link_host_connected(void)
{
    portENTER_CRITICAL(&s_state_mux);
    const TickType_t last = s_last_host_tick;
    portEXIT_CRITICAL(&s_state_mux);
    return last != 0 && (xTaskGetTickCount() - last) < pdMS_TO_TICKS(3000);
}

void bstp_link_usb_rx(const uint8_t *data, size_t length)
{
    if (s_usb_stream != NULL && data != NULL && length > 0) {
        xStreamBufferSend(s_usb_stream, data, length, 0);
    }
}

void bstp_link_send_rx_batch(const mcp2518fd_frame_t *frames, size_t count,
                             uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (frames == NULL || count == 0 || !channel_ready(ctx)) {
        return;
    }
    uint8_t payload[BSTP_MAX_PAYLOAD];
    uint16_t used = 0;
    uint32_t sent = 0;
    uint64_t busy_us = 0;

    for (size_t i = 0; i < count; i++) {
        const mcp2518fd_frame_t *frame = &frames[i];
        if (frame->dlc > 64) {
            continue;
        }
        const uint16_t padded = (uint16_t)((frame->dlc + 3u) & ~3u);
        const uint16_t record_len = (uint16_t)(16 + padded);
        if (used + record_len > sizeof(payload)) {
            send_packet(MSG_RX_FRAME, 0, payload, used);
            used = 0;
        }
        bstp_frame_hdr_t *header = (bstp_frame_hdr_t *)(payload + used);
        /* main's RX task already translated the controller-local TBC. */
        header->ts_us = clock_sync_channel_valid(ctx->physical_index)
                            ? frame->timestamp_us : 0;
        header->raw_id = frame->id & 0x1FFFFFFF;
        if (frame->extended) header->raw_id |= ID_IDE;
        if (frame->rtr) header->raw_id |= ID_RTR;
        header->chn = channel;
        header->len = frame->dlc;
        header->flags = (frame->fd ? F_FD : 0) |
                        (frame->brs ? F_BRS : 0) |
                        (frame->esi ? F_ESI : 0);
        header->reserved = 0;
        memcpy(payload + used + 16, frame->data, frame->dlc);
        memset(payload + used + 16 + frame->dlc, 0, padded - frame->dlc);
        used += record_len;
        sent++;
        busy_us += frame_bus_time(frame);
    }
    if (used > 0) {
        send_packet(MSG_RX_FRAME, 0, payload, used);
    }
    portENTER_CRITICAL(&s_state_mux);
    ctx->stats.rx_frames += sent;
    ctx->stats.bus_busy_us += busy_us;
    portEXIT_CRITICAL(&s_state_mux);
}

void bstp_link_send_rx(const mcp2518fd_frame_t *frame, uint8_t channel,
                       uint64_t ts_us)
{
    if (frame == NULL) {
        return;
    }
    mcp2518fd_frame_t copy = *frame;
    copy.timestamp_us = ts_us;
    bstp_link_send_rx_batch(&copy, 1, channel);
}

void bstp_link_send_tx(const mcp2518fd_frame_t *frame, uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (frame == NULL || frame->dlc > 64 || !channel_ready(ctx) ||
        !bstp_link_host_connected()) {
        return;
    }
    if ((channel_options(ctx) & CFG_OPT_ECHO_TX) == 0) {
        return;
    }
    portENTER_CRITICAL(&s_state_mux);
    ctx->stats.tx_echo_count++;
    portEXIT_CRITICAL(&s_state_mux);
    uint8_t payload[16 + 64];
    const uint16_t padded = (uint16_t)((frame->dlc + 3u) & ~3u);
    bstp_frame_hdr_t *header = (bstp_frame_hdr_t *)payload;
    header->ts_us = clock_sync_local_to_master(ctx->physical_index,
                                               frame->timestamp_us,
                                               frame->timestamp_generation);
    header->raw_id = frame->id & 0x1FFFFFFF;
    if (frame->extended) header->raw_id |= ID_IDE;
    if (frame->rtr) header->raw_id |= ID_RTR;
    header->chn = channel;
    header->len = frame->dlc;
    header->flags = F_TX | (frame->fd ? F_FD : 0) |
                    (frame->brs ? F_BRS : 0) | (frame->esi ? F_ESI : 0);
    header->reserved = 0;
    memcpy(payload + 16, frame->data, frame->dlc);
    memset(payload + 16 + frame->dlc, 0, padded - frame->dlc);
    send_packet(MSG_RX_FRAME, 0, payload, 16 + padded);
}

static void handle_tx_frames(const uint8_t *payload, uint16_t length,
                             uint16_t seq, bool ack_req)
{
    uint16_t offset = 0;
    uint8_t ok_count = 0;
    uint8_t fail_count = 0;
    uint32_t first_error = 0xFFFFFFFFu;
    uint16_t frame_index = 0;
    while (offset + sizeof(bstp_frame_hdr_t) <= length) {
        bstp_frame_hdr_t header;
        memcpy(&header, payload + offset, sizeof(header));
        offset += sizeof(header);
        const uint16_t padded = (uint16_t)((header.len + 3u) & ~3u);
        if (header.len > 64 || offset + padded > length) {
            break;
        }
        for (uint16_t i = header.len; i < padded; i++) {
            if (payload[offset + i] != 0) {
                return;                 /* malformed padding: drop whole packet */
            }
        }

        channel_ctx_t *ctx = channel_context(header.chn);
        if (ctx == NULL) {
            /* Reject absent/unknown endpoints without touching either CAN. */
            if (fail_count < 255) {
                fail_count++;
            }
            if (first_error == 0xFFFFFFFFu) {
                first_error = frame_index;
            }
            frame_index++;
            offset += padded;
            continue;
        }

        mcp2518fd_frame_t frame = {
            .id = header.raw_id & 0x1FFFFFFF,
            .dlc = header.len,
            .extended = (header.raw_id & ID_IDE) != 0,
            .fd = (header.flags & F_FD) != 0,
            .brs = (header.flags & F_BRS) != 0,
            .esi = (header.flags & F_ESI) != 0,
            .rtr = (header.raw_id & ID_RTR) != 0,
        };
        memcpy(frame.data, payload + offset, header.len);
        const esp_err_t err = can_send_locked(ctx, &frame);
        if (err == ESP_OK) {
            ok_count++;
            bstp_link_send_tx(&frame, (uint8_t)header.chn);
        } else {
            if (fail_count < 255) {
                fail_count++;
            }
            if (first_error == 0xFFFFFFFFu) {
                first_error = frame_index;
            }
            ESP_LOGW(TAG, "host TX failed: %s", esp_err_to_name(err));
        }
        frame_index++;
        offset += padded;
    }
    if (ack_req) {
        uint8_t ack[12] = {0};
        ack[0] = ok_count;
        ack[1] = fail_count;
        put_u32(ack + 4, first_error);
        put_u32(ack + 8, fail_count == 0 ? 0u : (ok_count == 0 ? 2u : 1u));
        send_packet(MSG_TX_ACK, seq, ack, sizeof(ack));
    }
}

static void send_cfg_ack(uint16_t seq, uint8_t status,
                         const bstp_cfg_t *cfg, int8_t recommended)
{
    bstp_cfg_ack_t ack = {
        .status = status,
        .tdc_mode = cfg ? cfg->tdc_mode : 0,
        .tdc_offset = cfg ? cfg->tdc_offset : 0,
        .sample_point = cfg ? cfg->sample_point : 80,
        .arb_kbps = cfg ? cfg->arb_kbps : 500,
        .data_kbps = cfg ? cfg->data_kbps : 2000,
        .recommended = recommended,
        .reserved = {cfg ? cfg->channel : 0, 0, 0}, /* byte 13: endpoint */
    };
    bstp_cfg_ack_ext_t ext = {0};
    channel_ctx_t *ctx = channel_context(ack.reserved[0]);
    if (ctx != NULL && ctx->can_lock != NULL &&
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
        if (channel_ready(ctx)) {
            mcp2518fd_t *dev = channel_device(ctx);
            ext.ctrl_type = mcp2518fd_get_ctrl_type(dev);
            ext.ctrl_mode = mcp2518fd_get_ctrl_mode(dev);
            ext.filter_count = (uint8_t)mcp2518fd_get_filter_count(dev);
            ext.opt_flags = channel_options(ctx);
            uint32_t nbcfg = 0, dbcfg = 0;
            (void)mcp2518fd_get_active_timing(dev, &nbcfg, &dbcfg);
            ext.arb_nbcfg = nbcfg;
            ext.data_nbcfg = dbcfg;
        }
        xSemaphoreGive(ctx->can_lock);
    }
    uint8_t payload[sizeof(ack) + sizeof(ext)];
    memcpy(payload, &ack, sizeof(ack));
    memcpy(payload + sizeof(ack), &ext, sizeof(ext));
    send_packet(MSG_CFG_ACK, seq, payload, sizeof(payload));
}

static void send_cfg_info(uint16_t seq, uint8_t channel)
{
    uint8_t payload[32] = {0};
    payload[28] = channel;              /* formerly reserved */
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx != NULL) {
        const uint32_t caps = CAP_RAW_TIMING | CAP_HW_FILTER | CAP_CLASSIC |
            CAP_ISO_FD | CAP_NON_ISO_FD | CAP_LISTEN_ONLY | CAP_ECHO_TX |
            CAP_AUTO_STATS | CAP_CYC_PAUSE | CAP_NO_COMPENSATION |
            CAP_E2E_PRETX | CAP_TYPED_STATS | CAP_TX_ACK | CAP_CFG_GET;
        /* Capabilities describe this SKU, not transient controller readiness. */
        put_u32(payload, caps);
        payload[11] = channel_options(ctx);
        if (ctx->can_lock != NULL &&
            xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
            if (channel_ready(ctx)) {
                mcp2518fd_t *dev = channel_device(ctx);
                uint32_t nbcfg = 0, dbcfg = 0;
                uint8_t tdc_mode = 0;
                int8_t tdc_offset = 0;
                (void)mcp2518fd_get_active_timing(dev, &nbcfg, &dbcfg);
                (void)mcp2518fd_get_tdc(dev, &tdc_mode, &tdc_offset);
                payload[4] = mcp2518fd_get_ctrl_type(dev);
                payload[5] = mcp2518fd_get_ctrl_mode(dev);
                payload[6] = mcp2518fd_is_raw_timing(dev) ? 1 : 0;
                payload[7] = mcp2518fd_sample_point(dev);
                payload[8] = tdc_mode;
                payload[9] = (uint8_t)tdc_offset;
                payload[10] = (uint8_t)mcp2518fd_get_filter_count(dev);
                put_u32(payload + 12, mcp2518fd_arb_kbps(dev));
                put_u32(payload + 16, mcp2518fd_data_kbps(dev));
                put_u32(payload + 20, nbcfg);
                put_u32(payload + 24, dbcfg);
            }
            xSemaphoreGive(ctx->can_lock);
        }
    }
    send_packet(MSG_CFG_INFO, seq, payload, sizeof(payload));
}

static bool tlv_add(uint8_t *buffer, uint16_t *used, uint8_t type,
                    const void *value, uint8_t length)
{
    if ((uint32_t)*used + 2u + length > BSTP_MAX_PAYLOAD) {
        return false;
    }
    buffer[(*used)++] = type;
    buffer[(*used)++] = length;
    if (length != 0 && value != NULL) {
        memcpy(&buffer[*used], value, length);
    }
    *used = (uint16_t)(*used + length);
    return true;
}

static void send_device_info(uint16_t seq)
{
    uint8_t payload[BSTP_MAX_PAYLOAD];
    uint16_t used = 4;
    payload[0] = 1;                                  /* TLV version */
    payload[1] = (uint8_t)ENDPOINT_COUNT;
    payload[2] = 0;
    payload[3] = 0;

    static const char model[] = "BusSpy CAN-FD";
    static const char hw_version[] = HW_VERSION;
    static const char hw_profile[] = HW_PROFILE;
    static const char power_policy[] = POWER_POLICY;
    (void)tlv_add(payload, &used, DEVT_MODEL, model,
                  (uint8_t)(sizeof(model) - 1));
    (void)tlv_add(payload, &used, DEVT_HW_VERSION, hw_version,
                  (uint8_t)(sizeof(hw_version) - 1));
    (void)tlv_add(payload, &used, DEVT_HW_PROFILE, hw_profile,
                  (uint8_t)(sizeof(hw_profile) - 1));
    const esp_app_desc_t *desc = esp_app_get_description();
    (void)tlv_add(payload, &used, DEVT_FIRMWARE, desc->version,
                  (uint8_t)strlen(desc->version));
    (void)tlv_add(payload, &used, DEVT_POWER_POLICY, power_policy,
                  (uint8_t)(sizeof(power_policy) - 1));

    uint8_t mac[6] = {0};
    char serial[13] = {0};
    if (esp_read_mac(mac, ESP_MAC_WIFI_STA) == ESP_OK) {
        snprintf(serial, sizeof(serial), "%02X%02X%02X%02X%02X%02X",
                 mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
        (void)tlv_add(payload, &used, DEVT_SERIAL, serial,
                      (uint8_t)strlen(serial));
    }

    for (size_t i = 0; i < ENDPOINT_COUNT; i++) {
        const bstp_endpoint_desc_t *endpoint = &s_endpoints[i];
        uint8_t descriptor[16 + 64] = {0};
        descriptor[0] = endpoint->id;
        descriptor[1] = endpoint->bus_type;
        descriptor[2] = endpoint->present ? 1 : 0;
        descriptor[3] = endpoint->mode_bits;
        put_u32(descriptor + 4, endpoint->max_arb_kbps);
        put_u32(descriptor + 8, endpoint->max_data_kbps);
        descriptor[12] = (uint8_t)(endpoint->feature_bits & 0xFF);
        descriptor[13] = (uint8_t)(endpoint->feature_bits >> 8);
        uint8_t label_len = (uint8_t)strlen(endpoint->label);
        if (label_len > sizeof(descriptor) - 16) {
            label_len = (uint8_t)(sizeof(descriptor) - 16);
        }
        descriptor[14] = label_len;
        memcpy(descriptor + 16, endpoint->label, label_len);
        if (!tlv_add(payload, &used, DEVT_ENDPOINT, descriptor,
                     (uint8_t)(16 + label_len))) {
            break;
        }
    }
    send_packet(MSG_DEVICE_INFO, seq, payload, used);
}

static void handle_cfg_set(const uint8_t *payload, uint16_t length,
                           uint16_t seq)
{
    if (length < sizeof(bstp_cfg_t)) {
        bstp_cfg_t empty = {.channel = length != 0 ? payload[0] : UINT8_MAX};
        send_cfg_ack(seq, 1, &empty, -1);
        return;
    }
    bstp_cfg_t cfg;
    memcpy(&cfg, payload, sizeof(cfg));
    channel_ctx_t *ctx = channel_context(cfg.channel);
    if (ctx == NULL || cfg.tdc_mode > MCP_TDC_MANUAL) {
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    if (!channel_ready(ctx)) {
        xSemaphoreGive(ctx->can_lock);
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    bstp_cfg_ext_t ext = {0};
    if (length >= sizeof(cfg) + sizeof(ext)) {
        memcpy(&ext, payload + sizeof(cfg), sizeof(ext));
    } else {
        ext.ctrl_type = mcp2518fd_get_ctrl_type(dev);
        ext.ctrl_mode = mcp2518fd_get_ctrl_mode(dev);
        ext.opt_flags = channel_options(ctx);
    }
    if ((ext.timing_mode == 0 && cfg.sample_point == 0) ||
        ext.ctrl_type > MCP_CTRL_NON_ISO_FD ||
        ext.ctrl_mode > MCP_MODE_INTERNAL_LOOPBACK || ext.timing_mode > 1) {
        xSemaphoreGive(ctx->can_lock);
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }

    esp_err_t err = ESP_OK;
    if (ext.ctrl_type != mcp2518fd_get_ctrl_type(dev)) {
        err = mcp2518fd_set_ctrl_type(dev, ext.ctrl_type);
    }
    if (err == ESP_OK && ext.ctrl_mode != mcp2518fd_get_ctrl_mode(dev)) {
        err = mcp2518fd_set_ctrl_mode(dev, ext.ctrl_mode);
    }
    if (err == ESP_OK) {
        if (ext.timing_mode == 1) {
            err = mcp2518fd_set_raw_timing(dev, ext.arb_nbcfg, ext.data_nbcfg);
        } else {
            err = mcp2518fd_set_bitrate(dev, cfg.arb_kbps, cfg.data_kbps,
                                       cfg.sample_point);
        }
    }
    if (err == ESP_OK) {
        err = mcp2518fd_set_tdc(dev, cfg.tdc_mode, cfg.tdc_offset);
    }
    if (err == ESP_OK) {
        portENTER_CRITICAL(&s_state_mux);
        ctx->opt_flags = ext.opt_flags & (CFG_OPT_ECHO_TX | CFG_OPT_AUTO_STATS);
        portEXIT_CRITICAL(&s_state_mux);
        uint8_t mode = 0;
        int8_t offset = 0;
        (void)mcp2518fd_get_tdc(dev, &mode, &offset);
        cfg.tdc_mode = mode;
        cfg.tdc_offset = offset;
        cfg.arb_kbps = mcp2518fd_arb_kbps(dev);
        cfg.data_kbps = mcp2518fd_data_kbps(dev);
        cfg.sample_point = mcp2518fd_sample_point(dev);
    }
    xSemaphoreGive(ctx->can_lock);
    send_cfg_ack(seq, err == ESP_OK ? 0 : 2, &cfg, -1);
}

static void handle_cfg_get(const uint8_t *payload, uint16_t length,
                           uint16_t seq)
{
    const uint8_t channel = length >= 1 ? payload[0] : 0;
    send_cfg_info(seq, channel);
}

static uint8_t e2e_crc8_zero(const uint8_t *data, size_t length)
{
    uint8_t crc = 0;
    for (size_t i = 0; i < length; i++) {
        crc ^= data[i];
        for (int bit = 0; bit < 8; bit++) {
            crc = (crc & 0x80) ? (uint8_t)((crc << 1) ^ 0x1D)
                               : (uint8_t)(crc << 1);
        }
    }
    return crc;
}

static void e2e_write_bits(uint8_t *data, size_t length, uint16_t bit_offset,
                           uint8_t bits, uint32_t value)
{
    for (uint8_t i = 0; i < bits; i++) {
        const uint16_t bit = (uint16_t)(bit_offset + i);
        const uint16_t byte = (uint16_t)(bit / 8);
        if (byte >= length) {
            return;
        }
        const uint8_t mask = (uint8_t)(1u << (bit % 8));
        if ((value >> i) & 1u) {
            data[byte] |= mask;
        } else {
            data[byte] &= (uint8_t)~mask;
        }
    }
}

static void e2e_apply(channel_ctx_t *ctx, cyc_slot_t *slot)
{
    if (slot->e2e_idx >= MAX_E2E_GROUPS) {
        return;
    }
    e2e_group_t *group = &ctx->e2e[slot->e2e_idx];
    if (!group->used || group->profile == 0) {
        return;
    }
    if (slot->frame.dlc > 64) {
        return;
    }
    size_t length = group->data_length_bytes != 0
                        ? group->data_length_bytes : slot->frame.dlc;
    if (length > slot->frame.dlc || length < 2) {
        length = slot->frame.dlc;
    }
    if (length < 2) {
        return;
    }
    const uint32_t counter =
        group->counter % (group->counter_mod ? group->counter_mod : 15);
    e2e_write_bits(slot->frame.data, length, group->counter_offset_bits,
                   group->counter_bits ? group->counter_bits : 4, counter);
    uint8_t feed[80];
    size_t used = 0;
    const uint8_t mode = group->data_id_mode;
    if (group->profile == 11 || group->profile == 1) {
        if (mode == 3) {
            feed[used++] = (uint8_t)(group->data_id & 0xFF);
            feed[used++] = 0;
            e2e_write_bits(slot->frame.data, length,
                           (uint16_t)(group->counter_offset_bits + 4), 4,
                           (group->data_id >> 8) & 0x0F);
        } else if (mode == 1 && group->profile == 1) {
            feed[used++] = (counter & 1)
                               ? (uint8_t)(group->data_id >> 8)
                               : (uint8_t)(group->data_id & 0xFF);
        } else if (mode == 2 && group->profile == 1) {
            feed[used++] = (uint8_t)(group->data_id & 0xFF);
        } else {
            feed[used++] = (uint8_t)(group->data_id & 0xFF);
            feed[used++] = (uint8_t)(group->data_id >> 8);
        }
        const uint8_t start = group->byte_offset;
        for (size_t i = (size_t)start + 1; i < length && used < sizeof(feed);
             i++) {
            feed[used++] = slot->frame.data[i];
        }
        const uint8_t crc = e2e_crc8_zero(feed, used);
        const uint16_t crc_bit = group->crc_offset_bits;
        if (crc_bit % 8 == 0) {
            const uint16_t byte = (uint16_t)(crc_bit / 8);
            if (byte < length) {
                slot->frame.data[byte] = crc;
            }
        } else {
            e2e_write_bits(slot->frame.data, length, crc_bit, 8, crc);
        }
    }
    group->counter = (counter + 1) %
                     (group->counter_mod ? group->counter_mod : 15);
}

static void handle_e2e_set(const uint8_t *payload, uint16_t length)
{
    if (length < 4) {
        return;
    }
    /* Prefix byte 1 was reserved/zero in legacy channel-0 packets. */
    channel_ctx_t *ctx = channel_context(payload[1]);
    if (!channel_ready(ctx)) {
        return;
    }
    const uint8_t count = payload[0] > MAX_E2E_GROUPS
                              ? MAX_E2E_GROUPS : payload[0];
    if (length < 4u + (uint16_t)count * sizeof(bstp_e2e_entry_t)) {
        return;
    }
    uint16_t validation_offset = 4;
    for (uint8_t i = 0; i < count; i++) {
        bstp_e2e_entry_t entry;
        memcpy(&entry, payload + validation_offset, sizeof(entry));
        validation_offset += sizeof(entry);
        if ((entry.profile != 1 && entry.profile != 11) ||
            entry.counter_bits > 32 || entry.counter_offset_bits > 511 ||
            entry.byte_offset > 63 || entry.data_length_bytes > 64) {
            return;
        }
    }
    if (ctx->cyc_lock != NULL) {
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
    }
    memset(ctx->e2e, 0, sizeof(ctx->e2e));
    uint16_t offset = 4;
    for (uint8_t i = 0; i < count; i++) {
        if (offset + sizeof(bstp_e2e_entry_t) > length) {
            break;
        }
        bstp_e2e_entry_t entry;
        memcpy(&entry, payload + offset, sizeof(entry));
        offset += sizeof(entry);
        if (entry.profile != 1 && entry.profile != 11) {
            continue;
        }
        ctx->e2e[i].used = true;
        ctx->e2e[i].profile = entry.profile;
        ctx->e2e[i].counter_mod = entry.counter_mod ? entry.counter_mod : 15;
        ctx->e2e[i].byte_offset = entry.byte_offset;
        ctx->e2e[i].data_length_bytes = entry.data_length_bytes;
        ctx->e2e[i].data_id = entry.data_id;
        ctx->e2e[i].counter_offset_bits = entry.counter_offset_bits;
        ctx->e2e[i].crc_offset_bits = entry.crc_offset_bits;
        ctx->e2e[i].data_id_mode = entry.data_id_mode;
        ctx->e2e[i].counter_bits = entry.counter_bits ? entry.counter_bits : 4;
        ctx->e2e[i].counter = entry.counter_init;
    }
    if (ctx->cyc_lock != NULL) {
        xSemaphoreGive(ctx->cyc_lock);
    }
    ESP_LOGI(TAG, "CAN ep%u E2E pre-TX groups: %u", ctx->channel,
             (unsigned)count);
}

static void handle_filter_set(const uint8_t *payload, uint16_t length)
{
    if (length < 4) {
        return;
    }
    const uint8_t action = payload[0];
    const uint8_t target = payload[1];
    const uint8_t count = payload[2];
    const uint8_t channel = payload[3];
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx == NULL || target != 0 || action > 2 ||
        (action != 2 && length < 4u + (uint16_t)count * 12u)) {
        /* Software filtering remains host-side. */
        return;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        return;
    }
    if (!channel_ready(ctx)) {
        xSemaphoreGive(ctx->can_lock);
        return;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    if (action == 2) {
        if (mcp2518fd_set_filters(dev, NULL, 0) == ESP_OK) {
            ctx->hw_filter_count = 0;
        }
        xSemaphoreGive(ctx->can_lock);
        return;
    }
    mcp_filter_t previous[MAX_HW_FILTERS];
    memcpy(previous, ctx->hw_filters, sizeof(previous));
    const uint8_t previous_count = ctx->hw_filter_count;
    uint16_t offset = 4;
    for (uint8_t i = 0; i < count; i++) {
        if (offset + 12 > length) {
            break;
        }
        uint32_t id = get_u32(payload + offset);
        uint32_t mask = get_u32(payload + offset + 4);
        const uint8_t flags = payload[offset + 8];
        offset += 12;
        if (action == 1) {
            if (ctx->hw_filter_count < MAX_HW_FILTERS) {
                ctx->hw_filters[ctx->hw_filter_count].id = id & 0x1FFFFFFF;
                ctx->hw_filters[ctx->hw_filter_count].mask = mask & 0x1FFFFFFF;
                ctx->hw_filters[ctx->hw_filter_count].extended =
                    (flags & 0x01) != 0;
                ctx->hw_filter_count++;
            }
        } else if (action == 0) {
            for (uint8_t n = 0; n < ctx->hw_filter_count; n++) {
                if (id == 0 || ctx->hw_filters[n].id == (id & 0x1FFFFFFF)) {
                    memmove(&ctx->hw_filters[n], &ctx->hw_filters[n + 1],
                            (ctx->hw_filter_count - n - 1) *
                            sizeof(mcp_filter_t));
                    ctx->hw_filter_count--;
                    if (id != 0) {
                        break;
                    }
                    n--;
                }
            }
        }
    }
    if (mcp2518fd_set_filters(dev, ctx->hw_filters,
                              ctx->hw_filter_count) != ESP_OK) {
        memcpy(ctx->hw_filters, previous, sizeof(previous));
        ctx->hw_filter_count = previous_count;
    }
    ESP_LOGI(TAG, "CAN ep%u hardware filters: %u", ctx->channel,
             (unsigned)ctx->hw_filter_count);
    xSemaphoreGive(ctx->can_lock);
}

static void handle_calibrate(const uint8_t *payload, uint16_t length,
                             uint16_t seq)
{
    bstp_cfg_t cfg = {
        .arb_kbps = 500,
        .data_kbps = 2000,
        .sample_point = 80,
        .tdc_mode = MCP_TDC_OFF,
        .tdc_offset = 0,
    };
    if (length >= sizeof(cfg)) {
        memcpy(&cfg, payload, sizeof(cfg));
    } else {
        cfg.channel = length != 0 ? payload[0] : UINT8_MAX;
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }
    channel_ctx_t *ctx = channel_context(cfg.channel);
    if (ctx == NULL) {
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    /* Calibration transmits test frames, so respect offline/listen-only. */
    if (!channel_can_transmit(ctx) ||
        mcp2518fd_set_bitrate(dev, cfg.arb_kbps, cfg.data_kbps,
                              cfg.sample_point) != ESP_OK) {
        xSemaphoreGive(ctx->can_lock);
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    const int8_t best = mcp2518fd_calibrate_tdc(dev);
    xSemaphoreGive(ctx->can_lock);
    cfg.tdc_mode = best >= 0 ? MCP_TDC_MANUAL : MCP_TDC_OFF;
    cfg.tdc_offset = best >= 0 ? best : 0;
    send_cfg_ack(seq, best >= 0 ? 0 : 3, &cfg, best);
}

static void handle_cyc_set(const uint8_t *payload, uint16_t length)
{
    uint16_t offset = 0;
    while (offset + 12 + sizeof(bstp_frame_hdr_t) <= length) {
        const uint32_t period_us = get_u32(payload + offset);
        const uint16_t slot_id = (uint16_t)(payload[offset + 4] |
                                            (payload[offset + 5] << 8));
        const uint16_t e2e_idx = (uint16_t)(payload[offset + 6] |
                                            (payload[offset + 7] << 8));
        const uint8_t mode_flags = payload[offset + 9];
        const uint8_t op = payload[offset + 10];
        bstp_frame_hdr_t header;
        memcpy(&header, payload + offset + 12, sizeof(header));
        const uint16_t data_off = (uint16_t)(offset + 12 + sizeof(header));
        const uint16_t data_pad = (uint16_t)((header.len + 3u) & ~3u);
        if (header.len > 64 || data_off + data_pad > length) {
            break;
        }
        const uint16_t record_len = (uint16_t)(12 + sizeof(header) +
                                  ((header.len + 3u) & ~3u));
        channel_ctx_t *ctx = channel_context(header.chn);
        if (!channel_ready(ctx) || op > CYC_OP_RESUME) {
            offset = (uint16_t)(offset + record_len);
            continue;
        }
        const int64_t now = clock_sync_channel_valid(ctx->physical_index)
                                ? timebase_now_mcp() : 0;
        if (ctx->cyc_lock != NULL) {
            xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        }
        cyc_slot_t *slot = NULL;
        for (int i = 0; i < MAX_CYC_SLOTS; i++) {
            if (ctx->cyc[i].used && ctx->cyc[i].channel == header.chn &&
                ctx->cyc[i].slot_id == slot_id) {
                slot = &ctx->cyc[i];
                break;
            }
        }
        const bool delete = (op == CYC_OP_DELETE) || period_us == 0;
        if (delete) {
            if (slot != NULL) {
                slot->used = false;
            }
        } else {
            if (slot == NULL && op == CYC_OP_SET) {
                for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                    if (!ctx->cyc[i].used) {
                        slot = &ctx->cyc[i];
                        memset(slot, 0, sizeof(*slot));
                        slot->used = true;
                        slot->channel = header.chn;
                        slot->slot_id = slot_id;
                        slot->next_due_mcp_us = now > 0 ? now + period_us : 0;
                        break;
                    }
                }
            }
            if (slot != NULL) {
                if (op == CYC_OP_PAUSE) {
                    slot->paused = true;
                } else if (op == CYC_OP_RESUME) {
                    /* Re-enter the original phase grid at the first future
                     * slot instead of restarting from "now". */
                    slot->paused = false;
                    if (now > 0 && slot->period_us != 0 &&
                        slot->next_due_mcp_us > 0 &&
                        slot->next_due_mcp_us <= now) {
                        const int64_t skipped =
                            (now - slot->next_due_mcp_us) / slot->period_us + 1;
                        slot->next_due_mcp_us += skipped * slot->period_us;
                    }
                } else {
                    slot->period_us = period_us;
                    slot->e2e_idx = e2e_idx;
                    slot->precise = payload[offset + 8] != 0;
                    slot->no_comp =
                        (mode_flags & CYC_FLAG_NO_COMPENSATION) != 0;
                    slot->frame.id = header.raw_id & 0x1FFFFFFF;
                    slot->frame.dlc = header.len;
                    slot->frame.extended = (header.raw_id & ID_IDE) != 0;
                    slot->frame.rtr = (header.raw_id & ID_RTR) != 0;
                    slot->frame.fd = (header.flags & F_FD) != 0;
                    slot->frame.brs = (header.flags & F_BRS) != 0;
                    memcpy(slot->frame.data, payload + data_off, header.len);
                }
            }
        }
        if (ctx->cyc_lock != NULL) {
            xSemaphoreGive(ctx->cyc_lock);
        }
        offset = (uint16_t)(offset + record_len);
    }
}

static void disarm_cyclic_deadlines(channel_ctx_t *ctx)
{
    xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
    for (int i = 0; i < MAX_CYC_SLOTS; i++) {
        ctx->cyc[i].next_due_mcp_us = 0;
    }
    xSemaphoreGive(ctx->cyc_lock);
}

/* Called before and after a TBC reset, even if the reset fails. A master
 * reset invalidates both clock mappings, but does not delete CAN2 slots,
 * E2E state or counters. Sampling/re-establishment belongs to main. */
static void invalidate_channel_time(channel_ctx_t *ctx)
{
    clock_sync_invalidate(ctx->physical_index);
    disarm_cyclic_deadlines(ctx);
    if (ctx->physical_index == 0 && CAN_CHANNEL_COUNT > 1) {
        disarm_cyclic_deadlines(&s_channels[1]);
    }
}

static void bus_health_task(void *arg)
{
    channel_ctx_t *ctx = (channel_ctx_t *)arg;
    while (true) {
        if (xSemaphoreTake(ctx->can_lock, CAN_SEND_WAIT) == pdTRUE) {
            if (!channel_can_transmit(ctx)) {
                portENTER_CRITICAL(&s_state_mux);
                ctx->stats.bus_probe_fail = 0;
                ctx->stats.bus_probe_seen = false;
                ctx->stats.bus_fault = false;
                portEXIT_CRITICAL(&s_state_mux);
            } else {
                mcp2518fd_frame_t probe = {
                    .id = BUS_PROBE_ID, .dlc = 0, .extended = false, .fd = false,
                };
                const esp_err_t err = can_send(ctx, &probe);
                portENTER_CRITICAL(&s_state_mux);
                ctx->stats.bus_probe_seen = true;
                if (err == ESP_OK) {
                    ctx->stats.bus_probe_fail = 0;
                    ctx->stats.bus_fault = false;
                } else {
                    ctx->stats.bus_probe_fail++;
                    if (ctx->stats.bus_probe_fail >= BUS_PROBE_FAIL_LIMIT) {
                        ctx->stats.bus_fault = true;
                    }
                }
                const bool recover =
                    ctx->stats.bus_probe_fail >= BUS_PROBE_RECOVER_LIMIT;
                portEXIT_CRITICAL(&s_state_mux);
                if (recover) {
                    ESP_LOGW(TAG, "CAN ep%u probes failing; resetting controller",
                             ctx->channel);
                    invalidate_channel_time(ctx);
                    const esp_err_t reset = mcp2518fd_reset(channel_device(ctx));
                    invalidate_channel_time(ctx);
                    if (reset == ESP_OK) {
                        portENTER_CRITICAL(&s_state_mux);
                        ctx->stats.bus_probe_fail = 0;
                        portEXIT_CRITICAL(&s_state_mux);
                    }
                }
            }
            xSemaphoreGive(ctx->can_lock);
        }
        vTaskDelay(pdMS_TO_TICKS(BUS_PROBE_PERIOD_MS));
    }
}

static void cyc_task(void *arg)
{
    channel_ctx_t *ctx = (channel_ctx_t *)arg;
    /* One scheduler per physical CAN: an unacknowledged CAN2 send must not
     * stall CAN1. Lock order is can_lock -> cyc_lock -> short stats spinlock.
     * No SPI or transport IO is performed while holding cyc_lock. */
    while (true) {
        if (!bstp_link_host_connected()) {
            xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
            memset(ctx->cyc, 0, sizeof(ctx->cyc));
            xSemaphoreGive(ctx->cyc_lock);
            vTaskDelay(pdMS_TO_TICKS(20));
            continue;
        }
        const int64_t now = timebase_now_mcp();
        if (!channel_can_transmit(ctx) || now == 0 ||
            !clock_sync_channel_valid(ctx->physical_index)) {
            /* Do not compare ESP time with MCP deadlines or catch up stale
             * slots in a burst when synchronization/bus service returns. */
            disarm_cyclic_deadlines(ctx);
            vTaskDelay(pdMS_TO_TICKS(5));
            continue;
        }

        int64_t earliest = INT64_MAX;
        bool precise_due = false;
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        for (int i = 0; i < MAX_CYC_SLOTS; i++) {
            cyc_slot_t *slot = &ctx->cyc[i];
            if (!slot->used || slot->paused || slot->period_us == 0) {
                continue;
            }
            if (slot->next_due_mcp_us == 0) {
                slot->next_due_mcp_us = now + slot->period_us;
            }
            if (slot->next_due_mcp_us < earliest) {
                earliest = slot->next_due_mcp_us;
                precise_due = slot->precise;
            }
        }
        xSemaphoreGive(ctx->cyc_lock);
        if (earliest == INT64_MAX) {
            vTaskDelay(pdMS_TO_TICKS(5));
            continue;
        }

        const int64_t earliest_esp = timebase_mcp_to_esp(earliest);
        if (earliest_esp == 0) {
            vTaskDelay(1);
            continue;
        }
        const int64_t spin_us = precise_due ? 3000 : 1500;
        const int64_t now_esp = esp_timer_get_time();
        if (now_esp + spin_us < earliest_esp) {
            int64_t sleep_us = earliest_esp - now_esp - spin_us;
            if (sleep_us > 2000) sleep_us = 2000;
            const TickType_t ticks = pdMS_TO_TICKS((uint32_t)(sleep_us / 1000));
            if (ticks > 0) {
                vTaskDelay(ticks);
                continue;
            }
        }
        while (esp_timer_get_time() < earliest_esp &&
               clock_sync_channel_valid(ctx->physical_index)) {
            /* Short bounded busy wait for sub-tick deadlines. */
        }

        for (int i = 0; i < MAX_CYC_SLOTS; i++) {
            if (xSemaphoreTake(ctx->can_lock, CAN_SEND_WAIT) != pdTRUE) {
                break;
            }
            const int64_t now_mcp = timebase_now_mcp();
            if (!channel_can_transmit(ctx) || now_mcp == 0 ||
                !clock_sync_channel_valid(ctx->physical_index) ||
                !bstp_link_host_connected()) {
                xSemaphoreGive(ctx->can_lock);
                break;
            }
            xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
            cyc_slot_t *slot = &ctx->cyc[i];
            if (!slot->used || slot->paused || slot->period_us == 0 ||
                slot->next_due_mcp_us == 0 || now_mcp < slot->next_due_mcp_us) {
                xSemaphoreGive(ctx->cyc_lock);
                xSemaphoreGive(ctx->can_lock);
                continue;
            }
            const int64_t due = slot->next_due_mcp_us;
            e2e_apply(ctx, slot);
            mcp2518fd_frame_t frame = slot->frame;
            if (slot->no_comp) {
                slot->next_due_mcp_us = now_mcp + slot->period_us;
            } else {
                slot->next_due_mcp_us += slot->period_us;
                if (slot->next_due_mcp_us <= now_mcp) {
                    slot->miss++;
                    slot->next_due_mcp_us = now_mcp + slot->period_us;
                }
            }
            xSemaphoreGive(ctx->cyc_lock);
            const int64_t due_esp = timebase_mcp_to_esp(due);
            const int64_t start_us = esp_timer_get_time();
            if (due_esp == 0 || !clock_sync_channel_valid(ctx->physical_index)) {
                xSemaphoreGive(ctx->can_lock);
                break;
            }
            const esp_err_t err = can_send(ctx, &frame);
            bstp_link_note_tx(ctx->channel, err == ESP_OK, &frame);
            if (err == ESP_OK) {
                note_jitter(ctx, start_us - due_esp);
            }
            xSemaphoreGive(ctx->can_lock);
            if (err == ESP_OK) {
                bstp_link_send_tx(&frame, ctx->channel);
            }
        }
        /* Yield even with overdue/sub-tick slots; do not starve RX/sampling. */
        taskYIELD();
    }
}

static void send_stat(uint16_t seq, uint8_t channel)
{
    uint8_t payload[77] = {0};
    payload[75] = channel;
    channel_ctx_t *ctx = channel_context(channel);
    channel_stats_t stats = {0};
    uint32_t trec = 0, rx_drop = 0;
    uint32_t rx_std = 0, rx_ext = 0, rx_remote = 0, rx_fd = 0, rx_classic = 0;
    uint32_t cyc_active = 0, cyc_miss = 0;
    bool ready = false, offline = false, pending = false;
    const int64_t now_us = esp_timer_get_time();
    if (ctx != NULL) {
        if (ctx->can_lock != NULL &&
            xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
            ready = channel_ready(ctx);
            if (ready) {
                mcp2518fd_t *dev = channel_device(ctx);
                offline = mcp2518fd_is_offline(dev);
                trec = mcp2518fd_debug_trec(dev);
                rx_drop = mcp2518fd_get_rx_drop(dev);
                mcp2518fd_get_rx_stats(dev, &rx_std, &rx_ext, &rx_remote,
                                       &rx_fd, &rx_classic);
                pending = mcp2518fd_rx_pending(dev);
            }
            xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
            for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                if (ctx->cyc[i].used && !ctx->cyc[i].paused &&
                    ctx->cyc[i].period_us != 0) {
                    cyc_active++;
                    cyc_miss += ctx->cyc[i].miss;
                }
            }
            xSemaphoreGive(ctx->cyc_lock);
            portENTER_CRITICAL(&s_state_mux);
            stats = ctx->stats;
            ctx->stats.bus_busy_us = 0;
            ctx->stats.load_last_us = now_us;
            portEXIT_CRITICAL(&s_state_mux);
            xSemaphoreGive(ctx->can_lock);
        } else {
            /* A busy controller (e.g. calibration) must not prevent a safe
             * counter snapshot or cause us to query the other controller. */
            portENTER_CRITICAL(&s_state_mux);
            stats = ctx->stats;
            portEXIT_CRITICAL(&s_state_mux);
        }
    }

    const uint8_t tec = (uint8_t)((trec >> 8) & 0xFF);
    const uint8_t rec = (uint8_t)(trec & 0xFF);
    const bool controller_fault =
        (trec & ((1u << 21) | (1u << 20) | (1u << 19))) != 0;
    uint8_t err = 0;
    if (!ready) {
        err = 4;                                  /* unavailable/unknown */
    } else if (offline) {
        err = 3;
    } else if (stats.bus_fault || (controller_fault && stats.rx_frames == 0)) {
        err = 5;
    } else if (trec & (1u << 21)) {
        err = 3;
    } else if (trec & ((1u << 20) | (1u << 19)) || tec > 96 || rec > 96) {
        err = 2;
    } else if (tec > 0 || rec > 0) {
        err = 1;
    }
    uint32_t load = 0;
    if (stats.load_last_us != 0 && now_us > stats.load_last_us) {
        const uint64_t elapsed = (uint64_t)(now_us - stats.load_last_us);
        const uint64_t estimate = stats.bus_busy_us * 1000u / elapsed;
        load = estimate > 1000u ? 1000u : (uint32_t)estimate;
    }
    if (load > stats.peak_load_permille) {
        stats.peak_load_permille = load;
        portENTER_CRITICAL(&s_state_mux);
        if (ctx != NULL) ctx->stats.peak_load_permille = load;
        portEXIT_CRITICAL(&s_state_mux);
    }
    const int64_t master_now = ready &&
        clock_sync_channel_valid(ctx->physical_index) ? timebase_now_mcp() : 0;
    put_u64(payload, (uint64_t)master_now);
    put_u32(payload + 8, stats.rx_frames);
    put_u32(payload + 12, stats.tx_frames);
    put_u32(payload + 16, rx_drop);
    put_u32(payload + 20, stats.tx_fail);
    put_u32(payload + 24, cyc_active);
    put_u32(payload + 28, cyc_miss);
    put_u32(payload + 32, jitter_p99(&stats));
    payload[36] = (uint8_t)(load & 0xFF);
    payload[37] = (uint8_t)(load >> 8);
    payload[38] = err;
    payload[39] = tec;
    payload[40] = rec;
    payload[42] = wifi_portal_is_enabled() ? 1 : 0;
    put_u32(payload + 43, stats.peak_load_permille);
    put_u32(payload + 47, rx_std);
    put_u32(payload + 51, rx_ext);
    put_u32(payload + 55, rx_remote);
    put_u32(payload + 59, rx_fd);
    put_u32(payload + 63, rx_classic);
    put_u32(payload + 67, stats.tx_echo_count);
    payload[71] = pending ? 1 : 0;
    payload[73] = (uint8_t)wifi_portal_get_tx_power();
    payload[76] = master_now > 0 ? 1 : 0;
    send_packet(MSG_STAT, seq, payload, sizeof(payload));
}

static void download_mode_task(void *arg)
{
    (void)arg;
    /* Give the CTRL_ACK time to leave the USB/UART queue, then reboot into
     * the ROM downloader.  Doing this in a task avoids holding the BSTP
     * receive path across esp_restart(). */
    vTaskDelay(pdMS_TO_TICKS(500));
    ESP_LOGW(TAG, "Rebooting into ROM download mode");
    vTaskDelay(pdMS_TO_TICKS(50));
    const esp_err_t usb_err = usb_link_stop();
    if (usb_err != ESP_OK) {
        ESP_LOGE(TAG, "Could not stop USB before download: %s",
                 esp_err_to_name(usb_err));
    }
    REG_SET_BIT(RTC_CNTL_OPTION1_REG, RTC_CNTL_FORCE_DOWNLOAD_BOOT);
    esp_restart();
    vTaskDelete(NULL);
}

static void send_ctrl_ack(uint16_t seq, uint8_t command, uint8_t status)
{
    const uint8_t payload[2] = {command, status};
    send_packet(MSG_CTRL_ACK, seq, payload, sizeof(payload));
}

/* Caller owns ctx->can_lock. Never reset the global RX packet sequence or
 * another endpoint's counters/E2E/slots for an endpoint RESET. */
static void reset_runtime_state(channel_ctx_t *ctx)
{
    xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
    for (int i = 0; i < MAX_E2E_GROUPS; i++) {
        ctx->e2e[i].counter = 0;
    }
    memset(ctx->cyc, 0, sizeof(ctx->cyc));
    portENTER_CRITICAL(&s_state_mux);
    memset(&ctx->stats, 0, sizeof(ctx->stats));
    portEXIT_CRITICAL(&s_state_mux);
    xSemaphoreGive(ctx->cyc_lock);
}

static esp_err_t handle_can_control(uint8_t command, uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx == NULL) {
        return ESP_ERR_INVALID_ARG;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        return ESP_ERR_TIMEOUT;
    }
    if (!channel_ready(ctx)) {
        xSemaphoreGive(ctx->can_lock);
        return ESP_ERR_INVALID_STATE;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    esp_err_t err;
    if (command == CTRL_RESET) {
        invalidate_channel_time(ctx);
        err = mcp2518fd_reset(dev);
        invalidate_channel_time(ctx);
        if (err == ESP_OK) {
            reset_runtime_state(ctx);
        }
    } else if (command == CTRL_BUS_ON) {
        err = mcp2518fd_set_normal(dev);
    } else {
        err = mcp2518fd_set_offline(dev);
        if (err == ESP_OK) {
            disarm_cyclic_deadlines(ctx);
            portENTER_CRITICAL(&s_state_mux);
            ctx->stats.bus_probe_fail = 0;
            ctx->stats.bus_probe_seen = false;
            ctx->stats.bus_fault = false;
            portEXIT_CRITICAL(&s_state_mux);
        }
    }
    xSemaphoreGive(ctx->can_lock);
    return err;
}

static void handle_packet(uint8_t msg_type, uint16_t seq, uint8_t flags,
                          const uint8_t *payload, uint16_t length)
{
    const TickType_t host_tick = xTaskGetTickCount();
    portENTER_CRITICAL(&s_state_mux);
    s_last_host_tick = host_tick;
    portEXIT_CRITICAL(&s_state_mux);
    switch (msg_type) {
    case MSG_HELLO: {
        uint8_t info[4 + sizeof(((esp_app_desc_t *)0)->version)] = {
            1, HELLO_FLAG_RX_SEQ | HELLO_FLAG_TX_ECHO |
                   HELLO_FLAG_DEVICE_INFO, 0, 0};
        const esp_app_desc_t *desc = esp_app_get_description();
        memcpy(info + 4, desc->version, sizeof(desc->version));
        send_packet(MSG_HELLO_ACK, seq, info, sizeof(info));
        break;
    }
    case MSG_TX_FRAME:
        handle_tx_frames(payload, length, seq,
                         (flags & HDR_FLAG_ACK_REQ) != 0);
        break;
    case MSG_CYC_SET:
        handle_cyc_set(payload, length);
        break;
    case MSG_FILTER_SET:
        handle_filter_set(payload, length);
        break;
    case MSG_E2E_SET:
        handle_e2e_set(payload, length);
        break;
    case MSG_CFG_SET:
        handle_cfg_set(payload, length, seq);
        break;
    case MSG_CFG_GET:
        handle_cfg_get(payload, length, seq);
        break;
    case MSG_GET_DEVICE_INFO:
        send_device_info(seq);
        break;
    case MSG_CFG_CALIBRATE:
        handle_calibrate(payload, length, seq);
        break;
    case MSG_STAT:
        if (length <= 1) {
            send_stat(seq, length == 1 ? payload[0] : 0);
        }
        break;
    case MSG_CTRL: {
        if (length < 1) {
            send_ctrl_ack(seq, 0, 1);
            break;
        }
        const uint8_t command = payload[0];
        esp_err_t err = ESP_ERR_INVALID_ARG;
        if (command == CTRL_BUS_ON || command == CTRL_BUS_OFF ||
            command == CTRL_RESET) {
            if (length >= 4) {
                err = handle_can_control(command, payload[1]);
            }
        } else if (command == CTRL_WIFI_ON) {
            err = wifi_portal_set_enabled(true);
        } else if (command == CTRL_WIFI_OFF) {
            err = wifi_portal_set_enabled(false);
        } else if (command == CTRL_WIFI_POWER) {
            const uint16_t arg = length >= 4
                                     ? (uint16_t)(payload[2] |
                                                  (payload[3] << 8))
                                     : 2;
            err = wifi_portal_set_tx_power((int)arg);
        } else if (command == CTRL_DOWNLOAD) {
            err = ESP_OK;
        }
        if (err != ESP_OK) {
            ESP_LOGW(TAG, "CTRL %u failed: %s", command,
                     esp_err_to_name(err));
        }
        send_ctrl_ack(seq, command, err == ESP_OK ? 0 : 1);
        if (err == ESP_OK && command == CTRL_DOWNLOAD) {
            /* Reboot into the ROM USB-Serial-JTAG download mode so esptool
             * can flash without holding BOOT. */
            if (xTaskCreate(download_mode_task, "bstp-download", 3072, NULL,
                            5, NULL) != pdPASS) {
                ESP_LOGE(TAG, "Could not start download-mode task");
            }
        }
        break;
    }
    default:
        break;
    }
}

static void text_write(const char *text, int length)
{
    if (text == NULL || length <= 0) {
        return;
    }
    if (s_tx_lock != NULL) {
        xSemaphoreTake(s_tx_lock, portMAX_DELAY);
    }
    (void)uart_write_bytes(BSTP_UART, text, (size_t)length);
    /* Mirror the human-readable console to native USB CDC, without splitting
     * a binary packet being sent by either RX task. */
    if (usb_link_connected()) {
        (void)usb_link_write((const uint8_t *)text, (size_t)length);
    }
    if (s_tx_lock != NULL) {
        xSemaphoreGive(s_tx_lock);
    }
}

static void text_command(const char *line)
{
    char reply[640];
    int length = 0;
    if (strcmp(line, "help") == 0) {
        length = snprintf(reply, sizeof(reply),
            "BusSpy serial console\r\n"
            "  help     - this help\r\n"
            "  stat [0|3] - CAN-FD endpoint status (default 0)\r\n"
            "  devinfo  - model/hardware profile/endpoints\r\n"
            "  reset    - reboot the ESP32\r\n"
            "BSTP binary protocol is active on this UART/USB.\r\n"
            "TDC is configured by the host (Off/Auto/Manual);\r\n"
            "TDC = Transmitter Delay Compensation.\r\n");
    } else if (strcmp(line, "devinfo") == 0) {
        uint8_t mac[6] = {0};
        char serial[13] = {0};
        if (esp_read_mac(mac, ESP_MAC_WIFI_STA) == ESP_OK) {
            snprintf(serial, sizeof(serial), "%02X%02X%02X%02X%02X%02X",
                     mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
        }
        int used = snprintf(reply, sizeof(reply),
            "BusSpy %s\r\n"
            "model=BusSpy CAN-FD\r\n"
            "hardware=%s\r\n"
            "profile=%s\r\n"
            "power_policy=%s\r\n"
            "serial=%s\r\n"
            "endpoints=%u (only present ones are routable)\r\n",
            esp_app_get_description()->version, HW_VERSION, HW_PROFILE,
            POWER_POLICY, serial, (unsigned)ENDPOINT_COUNT);
        for (size_t i = 0; i < ENDPOINT_COUNT && used > 0 &&
               used < (int)sizeof(reply); i++) {
            const int n = snprintf(reply + used,
                sizeof(reply) - (size_t)used,
                "  ep%u %-11s bus=%s present=%u max=%luk/%luk\r\n",
                (unsigned)s_endpoints[i].id, s_endpoints[i].label,
                s_endpoints[i].bus_type == EP_BUS_ETH ? "ETH" : "CAN",
                s_endpoints[i].present ? 1u : 0u,
                (unsigned long)s_endpoints[i].max_arb_kbps,
                (unsigned long)s_endpoints[i].max_data_kbps);
            if (n > 0) {
                used += n;
            }
            if (used >= (int)sizeof(reply)) {
                used = (int)sizeof(reply) - 1;
                break;
            }
        }
        length = used;
    } else if (strcmp(line, "stat") == 0 || strcmp(line, "stat 0") == 0 ||
               strcmp(line, "stat 3") == 0) {
        const uint8_t channel = strcmp(line, "stat 3") == 0 ? 3 : 0;
        channel_ctx_t *ctx = channel_context(channel);
        if (ctx == NULL) {
            length = snprintf(reply, sizeof(reply),
                              "channel=%u present=0\r\n", channel);
            return;
        }
        channel_stats_t stats;
        portENTER_CRITICAL(&s_state_mux);
        stats = ctx->stats;
        portEXIT_CRITICAL(&s_state_mux);
        uint32_t slots = 0, miss = 0, trec = 0;
        bool ready = false, offline = false;
        if (xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
            ready = channel_ready(ctx);
            if (ready) {
                mcp2518fd_t *dev = channel_device(ctx);
                trec = mcp2518fd_debug_trec(dev);
                offline = mcp2518fd_is_offline(dev);
            }
            xSemaphoreGive(ctx->can_lock);
        }
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        for (int i = 0; i < MAX_CYC_SLOTS; i++) {
            if (ctx->cyc[i].used) {
                slots++;
                miss += ctx->cyc[i].miss;
            }
        }
        xSemaphoreGive(ctx->cyc_lock);
        clock_sync_status_t sync;
        clock_sync_get_status(&sync);
        const char *state = !ready ? "BUS FAIL" :
                            (offline ? "OFFLINE" :
                             (stats.bus_fault ? "NO ACK" :
                              (!stats.bus_probe_seen || stats.bus_probe_fail != 0
                                   ? "WAIT BUS" : "READY")));
        length = snprintf(reply, sizeof(reply),
            "BusSpy %s\r\n"
            "channel=%u state=%s host=%s\r\n"
            "uptime=%lld us\r\n"
            "rx=%lu tx=%lu fail=%lu\r\n"
            "cyc_slots=%lu cyc_miss=%lu p99=%lu us\r\n"
            "TEC=%lu REC=%lu\r\n"
            "clock_valid=%d master_offset=%lld us drift=%ld ppm clko=%lu Hz\r\n",
            esp_app_get_description()->version, channel, state,
            bstp_link_host_connected() ? "UP" : "DOWN",
            (long long)esp_timer_get_time(),
            (unsigned long)stats.rx_frames, (unsigned long)stats.tx_frames,
            (unsigned long)stats.tx_fail, (unsigned long)slots,
            (unsigned long)miss, (unsigned long)jitter_p99(&stats),
            (unsigned long)((trec >> 8) & 0xFF),
            (unsigned long)(trec & 0xFF),
            (int)(ready && clock_sync_channel_valid(ctx->physical_index)),
            (long long)sync.offset_us, (long)sync.drift_ppm,
            (unsigned long)clock_ref_hz());
    } else if (strcmp(line, "reset") == 0) {
        length = snprintf(reply, sizeof(reply), "resetting...\r\n");
        text_write(reply, length);
        vTaskDelay(pdMS_TO_TICKS(50));
        esp_restart();
        return;
    } else {
        length = snprintf(reply, sizeof(reply),
                          "unknown command '%s'; type help\r\n", line);
    }
    if (length > 0) {
        if (length > (int)sizeof(reply)) length = (int)sizeof(reply);
        text_write(reply, length);
    }
}

static bool process_text_line(void)
{
    if (s_rx_len >= 4 && memcmp(s_rx_buf, "BSTP", 4) == 0) {
        return false;
    }
    size_t end = 0;
    while (end < s_rx_len && s_rx_buf[end] != '\r' &&
           s_rx_buf[end] != '\n') {
        end++;
    }
    if (end == s_rx_len) {
        return false;
    }
    char line[48];
    size_t copy = end < sizeof(line) - 1 ? end : sizeof(line) - 1;
    memcpy(line, s_rx_buf, copy);
    line[copy] = '\0';
    while (copy > 0 && (line[copy - 1] == ' ' || line[copy - 1] == '\t')) {
        line[--copy] = '\0';
    }
    size_t skip = end;
    while (skip < s_rx_len &&
           (s_rx_buf[skip] == '\r' || s_rx_buf[skip] == '\n')) {
        skip++;
    }
    memmove(s_rx_buf, s_rx_buf + skip, s_rx_len - skip);
    s_rx_len -= skip;
    text_command(line);
    return true;
}

static void bstp_task(void *arg)
{
    (void)arg;
    uint8_t chunk[256];
    while (true) {
        const int got = uart_read_bytes(BSTP_UART, chunk, sizeof(chunk),
                                        pdMS_TO_TICKS(20));
        if (got > 0) {
            if (s_rx_len + (size_t)got > sizeof(s_rx_buf)) {
                s_rx_len = 0;
            }
            memcpy(&s_rx_buf[s_rx_len], chunk, (size_t)got);
            s_rx_len += (size_t)got;
        }

        uint8_t usb_chunk[256];
        const size_t usb_got = s_usb_stream != NULL
            ? xStreamBufferReceive(s_usb_stream, usb_chunk,
                                   sizeof(usb_chunk), 0)
            : 0;
        if (usb_got > 0) {
            if (s_rx_len + usb_got > sizeof(s_rx_buf)) {
                s_rx_len = 0;
            }
            memcpy(&s_rx_buf[s_rx_len], usb_chunk, usb_got);
            s_rx_len += usb_got;
        }

        while (process_text_line()) {
            /* Consume one UART/USB text command at a time. */
        }

        size_t consumed = 0;
        while (s_rx_len - consumed >= sizeof(bstp_header_t)) {
            const uint8_t *p = &s_rx_buf[consumed];
            if (p[0] != 0x42 || p[1] != 0x53 ||
                p[2] != 0x54 || p[3] != 0x50) {
                consumed++;
                continue;
            }
            bstp_header_t header;
            memcpy(&header, p, sizeof(header));
            if (header.version != BSTP_VERSION ||
                header.payload_len > BSTP_MAX_PAYLOAD) {
                consumed++;
                continue;
            }
            const size_t total = sizeof(header) + header.payload_len;
            if (s_rx_len - consumed < total) {
                break;
            }
            handle_packet(header.msg_type, header.seq, header.flags,
                          p + sizeof(header), header.payload_len);
            consumed += total;
        }
        if (consumed > 0) {
            memmove(s_rx_buf, &s_rx_buf[consumed], s_rx_len - consumed);
            s_rx_len -= consumed;
        }
    }
}

esp_err_t bstp_link_start(void)
{
    const uart_config_t config = {
        .baud_rate = BSTP_BAUD,
        .data_bits = UART_DATA_8_BITS,
        .parity = UART_PARITY_DISABLE,
        .stop_bits = UART_STOP_BITS_1,
        .flow_ctrl = UART_HW_FLOWCTRL_DISABLE,
        .source_clk = UART_SCLK_DEFAULT,
    };

    if (!uart_is_driver_installed(BSTP_UART)) {
        esp_err_t err = uart_driver_install(BSTP_UART, 4096, 0, 0, NULL, 0);
        if (err != ESP_OK && err != ESP_ERR_INVALID_STATE) {
            ESP_LOGE(TAG, "UART driver install failed: %s",
                     esp_err_to_name(err));
            return err;
        }
    }
    ESP_RETURN_ON_ERROR(uart_param_config(BSTP_UART, &config), TAG,
                        "UART param config failed");
    ESP_RETURN_ON_ERROR(uart_set_pin(BSTP_UART, 43, 44,
                                     UART_PIN_NO_CHANGE,
                                     UART_PIN_NO_CHANGE), TAG,
                        "UART pin config failed");

    s_tx_lock = xSemaphoreCreateMutex();
    s_usb_stream = xStreamBufferCreate(2048, 1);
    if (s_tx_lock == NULL || s_usb_stream == NULL) {
        return ESP_ERR_NO_MEM;
    }
    for (size_t i = 0; i < CAN_CHANNEL_COUNT; i++) {
        channel_ctx_t *ctx = &s_channels[i];
        ctx->can_lock = xSemaphoreCreateMutex();
        ctx->cyc_lock = xSemaphoreCreateMutex();
        if (ctx->can_lock == NULL || ctx->cyc_lock == NULL) {
            return ESP_ERR_NO_MEM;
        }
    }
    if (xTaskCreate(bstp_task, "bstp", 6144, NULL, 6, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    for (size_t i = 0; i < CAN_CHANNEL_COUNT; i++) {
        channel_ctx_t *ctx = &s_channels[i];
        if (xTaskCreate(cyc_task, i == 0 ? "cyc-can1" : "cyc-can2",
                        4096, ctx, 5, NULL) != pdPASS ||
            xTaskCreate(bus_health_task, i == 0 ? "health-can1" : "health-can2",
                        3072, ctx, 2, NULL) != pdPASS) {
            return ESP_ERR_NO_MEM;
        }
    }
    ESP_LOGI(TAG, "BSTP %s over UART0 at %d baud", HW_PROFILE, BSTP_BAUD);
    return ESP_OK;
}
