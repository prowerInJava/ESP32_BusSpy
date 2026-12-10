#include "bstp_link.h"
#include "clock_sync.h"
#include "esp_app_desc.h"
#include "esp_mac.h"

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
    {3, EP_BUS_CAN, false,
     EP_MODE_CLASSIC | EP_MODE_FD | EP_MODE_ISO | EP_MODE_NON_ISO |
         EP_MODE_BRS,
     1000, 8000, 0, "CAN-FD 2"},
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
static SemaphoreHandle_t s_tx_lock;
static SemaphoreHandle_t s_can_tx_lock;
static volatile bool s_bus_fault;
static uint32_t s_bus_probe_fail;
#define BUS_PROBE_ID 0x7F0u
#define BUS_PROBE_PERIOD_MS 2000
#define BUS_PROBE_FAIL_LIMIT 3
/* After the controller has been error-passive/bus-off for too long it can
 * stop transmitting probes; reset it so the bus is re-checked when a peer
 * appears, instead of requiring a host-initiated RESET. */
#define BUS_PROBE_RECOVER_LIMIT 8
static uint8_t s_rx_buf[BSTP_BUF_SIZE];
static size_t s_rx_len;
static uint32_t s_rx_frames;
static uint32_t s_tx_frames;
static uint32_t s_tx_fail;
static uint32_t s_tx_echo_count;
static uint16_t s_rx_seq;
static TickType_t s_last_host_tick;
static uint8_t s_opt_flags = CFG_OPT_ECHO_TX | CFG_OPT_AUTO_STATS;
static uint32_t s_peak_load_permille;
static e2e_group_t s_e2e[MAX_E2E_GROUPS];
static mcp_filter_t s_hw_filters[MAX_HW_FILTERS];
static uint8_t s_hw_filter_count;

#define JITTER_SAMPLES 256
static uint32_t s_jitter_us[JITTER_SAMPLES];
static uint32_t s_jitter_count;
static uint32_t s_jitter_index;
static uint64_t s_bus_busy_us;
static int64_t s_load_last_us;

#define MAX_CYC_SLOTS 32
typedef struct {
    bool used;
    bool no_comp;
    bool paused;
    bool precise;
    uint16_t slot_id;
    uint16_t e2e_idx;
    uint32_t period_us;
    int64_t next_due_mcp_us;
    int64_t pause_phase_us;
    uint32_t miss;
    mcp2518fd_frame_t frame;
} cyc_slot_t;

static int64_t timebase_now_mcp(void)
{
    clock_sync_status_t sync;
    clock_sync_get_status(&sync);
    const int64_t esp = esp_timer_get_time();
    return sync.valid ? clock_sync_esp_to_mcp(esp) : esp;
}

static int64_t timebase_mcp_to_esp(int64_t mcp_us)
{
    clock_sync_status_t sync;
    clock_sync_get_status(&sync);
    return sync.valid ? clock_sync_mcp_to_esp(mcp_us) : mcp_us;
}

static cyc_slot_t s_cyc[MAX_CYC_SLOTS];
static SemaphoreHandle_t s_cyc_lock;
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

static void note_jitter(int64_t error_us)
{
    uint32_t value = (uint32_t)(error_us < 0 ? -error_us : error_us);
    s_jitter_us[s_jitter_index] = value;
    s_jitter_index = (s_jitter_index + 1) % JITTER_SAMPLES;
    if (s_jitter_count < JITTER_SAMPLES) {
        s_jitter_count++;
    }
}

static uint32_t jitter_p99(void)
{
    if (s_jitter_count == 0) {
        return 0;
    }
    uint32_t copy[JITTER_SAMPLES];
    memcpy(copy, s_jitter_us, s_jitter_count * sizeof(uint32_t));
    /* Insertion sort: at most 256 values once per STAT request. */
    for (uint32_t i = 1; i < s_jitter_count; i++) {
        const uint32_t value = copy[i];
        uint32_t j = i;
        while (j > 0 && copy[j - 1] > value) {
            copy[j] = copy[j - 1];
            j--;
        }
        copy[j] = value;
    }
    uint32_t index = (s_jitter_count * 99u) / 100u;
    if (index >= s_jitter_count) {
        index = s_jitter_count - 1;
    }
    return copy[index];
}

/* Rough bus-time estimate; exact stuffing/CRC bits are not modelled. */
static void note_bus_time(const mcp2518fd_frame_t *frame)
{
    if (frame == NULL) {
        return;
    }
    const uint32_t overhead = frame->extended ? 67u : 47u;
    uint32_t duration_us;
    if (frame->fd) {
        duration_us = overhead * 2u + (uint32_t)frame->dlc * 4u;
    } else {
        duration_us = (overhead + (uint32_t)frame->dlc * 8u) * 2u;
    }
    s_bus_busy_us += duration_us;
}

static void send_packet(uint8_t msg_type, uint16_t seq,
                        const uint8_t *payload, uint16_t length)
{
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
    if (usb_link_connected() && length <= BSTP_MAX_PAYLOAD) {
        uint8_t frame[sizeof(header) + BSTP_MAX_PAYLOAD];
        memcpy(frame, &header, sizeof(header));
        if (length != 0 && payload != NULL) {
            memcpy(frame + sizeof(header), payload, length);
        }
        if (usb_link_write(frame, sizeof(header) + length) == ESP_OK) {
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

static esp_err_t can_send_locked(const mcp2518fd_frame_t *frame,
                                 TickType_t timeout)
{
    if (s_can_tx_lock != NULL) {
        xSemaphoreTake(s_can_tx_lock, portMAX_DELAY);
    }
    const esp_err_t err = mcp2518fd_send(frame, timeout);
    if (s_can_tx_lock != NULL) {
        xSemaphoreGive(s_can_tx_lock);
    }
    return err;
}

bool bstp_link_bus_fault(void)
{
    return s_bus_fault;
}

void bstp_link_note_tx(bool ok, const mcp2518fd_frame_t *frame)
{
    if (ok) {
        rgb_status_note_tx();
        s_tx_frames++;
        note_bus_time(frame);
    } else {
        s_tx_fail++;
    }
}

void bstp_link_get_counters(uint32_t *rx, uint32_t *tx, uint32_t *fail)
{
    if (rx) *rx = s_rx_frames;
    if (tx) *tx = s_tx_frames;
    if (fail) *fail = s_tx_fail;
}

bool bstp_link_host_connected(void)
{
    if (s_last_host_tick == 0) {
        return false;
    }
    return (xTaskGetTickCount() - s_last_host_tick) < pdMS_TO_TICKS(3000);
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
    if (frames == NULL || count == 0) {
        return;
    }
    uint8_t payload[BSTP_MAX_PAYLOAD];
    uint16_t used = 0;
    uint32_t sent = 0;

    for (size_t i = 0; i < count; i++) {
        const mcp2518fd_frame_t *frame = &frames[i];
        if (frame->dlc > 64) {
            continue;
        }
        const uint16_t padded = (uint16_t)((frame->dlc + 3u) & ~3u);
        const uint16_t record_len = (uint16_t)(16 + padded);
        if (used + record_len > sizeof(payload)) {
            send_packet(MSG_RX_FRAME, s_rx_seq++, payload, used);
            used = 0;
        }
        bstp_frame_hdr_t *header = (bstp_frame_hdr_t *)(payload + used);
        header->ts_us = frame->timestamp_us;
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
        note_bus_time(frame);
    }
    if (used > 0) {
        send_packet(MSG_RX_FRAME, s_rx_seq++, payload, used);
    }
    s_rx_frames += sent;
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
    if (frame == NULL || frame->dlc > 64 || !bstp_link_host_connected()) {
        return;
    }
    if ((s_opt_flags & CFG_OPT_ECHO_TX) == 0) {
        return;
    }
    s_tx_echo_count++;
    uint8_t payload[16 + 64];
    const uint16_t padded = (uint16_t)((frame->dlc + 3u) & ~3u);
    bstp_frame_hdr_t *header = (bstp_frame_hdr_t *)payload;
    header->ts_us = frame->timestamp_us;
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
    send_packet(MSG_RX_FRAME, s_rx_seq++, payload, 16 + padded);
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

        if (header.chn != 0) {
            /* Only endpoint 0 exists on BSP-HW-0.1.0. */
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
        frame.timestamp_us = mcp2518fd_timestamp_us64();
        const esp_err_t err = can_send_locked(&frame, pdMS_TO_TICKS(100));
        bstp_link_note_tx(err == ESP_OK, &frame);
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
        .reserved = {0, 0, 0},
    };
    bstp_cfg_ack_ext_t ext = {
        .ctrl_type = mcp2518fd_get_ctrl_type(),
        .ctrl_mode = mcp2518fd_get_ctrl_mode(),
        .filter_count = (uint8_t)mcp2518fd_get_filter_count(),
        .opt_flags = s_opt_flags,
        .arb_nbcfg = 0,
        .data_nbcfg = 0,
        .reserved = {0, 0, 0, 0},
    };
    uint32_t nbcfg = 0;
    uint32_t dbcfg = 0;
    (void)mcp2518fd_get_active_timing(&nbcfg, &dbcfg);
    ext.arb_nbcfg = nbcfg;
    ext.data_nbcfg = dbcfg;
    uint8_t payload[sizeof(ack) + sizeof(ext)];
    memcpy(payload, &ack, sizeof(ack));
    memcpy(payload + sizeof(ack), &ext, sizeof(ext));
    send_packet(MSG_CFG_ACK, seq, payload, sizeof(payload));
}

static void send_cfg_info(uint16_t seq)
{
    uint8_t payload[32] = {0};
    uint32_t caps = CAP_RAW_TIMING | CAP_HW_FILTER | CAP_CLASSIC |
                    CAP_ISO_FD | CAP_NON_ISO_FD | CAP_LISTEN_ONLY |
                    CAP_ECHO_TX | CAP_AUTO_STATS | CAP_CYC_PAUSE |
                    CAP_NO_COMPENSATION | CAP_E2E_PRETX | CAP_TYPED_STATS |
                    CAP_TX_ACK | CAP_CFG_GET;
    uint32_t nbcfg = 0, dbcfg = 0;
    (void)mcp2518fd_get_active_timing(&nbcfg, &dbcfg);
    uint8_t tdc_mode = 0;
    int8_t tdc_offset = 0;
    (void)mcp2518fd_get_tdc(&tdc_mode, &tdc_offset);

    put_u32(payload, caps);
    payload[4] = mcp2518fd_get_ctrl_type();
    payload[5] = mcp2518fd_get_ctrl_mode();
    payload[6] = mcp2518fd_is_raw_timing() ? 1 : 0;
    payload[7] = mcp2518fd_sample_point();
    payload[8] = tdc_mode;
    payload[9] = (uint8_t)tdc_offset;
    payload[10] = (uint8_t)mcp2518fd_get_filter_count();
    payload[11] = s_opt_flags;
    put_u32(payload + 12, mcp2518fd_arb_kbps());
    put_u32(payload + 16, mcp2518fd_data_kbps());
    put_u32(payload + 20, nbcfg);
    put_u32(payload + 24, dbcfg);
    put_u32(payload + 28, 0);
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
    static const char hw_version[] = "BSP-HW-0.1.0";
    static const char hw_profile[] =
        "ESP32-S3 + MCP2518FD (single CAN-FD)";
    (void)tlv_add(payload, &used, DEVT_MODEL, model,
                  (uint8_t)(sizeof(model) - 1));
    (void)tlv_add(payload, &used, DEVT_HW_VERSION, hw_version,
                  (uint8_t)(sizeof(hw_version) - 1));
    (void)tlv_add(payload, &used, DEVT_HW_PROFILE, hw_profile,
                  (uint8_t)(sizeof(hw_profile) - 1));
    const esp_app_desc_t *desc = esp_app_get_description();
    (void)tlv_add(payload, &used, DEVT_FIRMWARE, desc->version,
                  (uint8_t)strlen(desc->version));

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
        bstp_cfg_t empty = {0};
        send_cfg_ack(seq, 1, &empty, -1);
        return;
    }
    bstp_cfg_t cfg;
    memcpy(&cfg, payload, sizeof(cfg));
    bstp_cfg_ext_t ext;
    const bool has_ext = length >= sizeof(cfg) + sizeof(ext);
    if (has_ext) {
        memcpy(&ext, payload + sizeof(cfg), sizeof(ext));
    } else {
        memset(&ext, 0, sizeof(ext));
        ext.ctrl_type = mcp2518fd_get_ctrl_type();
        ext.ctrl_mode = mcp2518fd_get_ctrl_mode();
        ext.opt_flags = s_opt_flags;
    }

    if (cfg.tdc_mode > MCP_TDC_MANUAL ||
        cfg.channel != 0 ||
        (ext.timing_mode == 0 && cfg.sample_point == 0) ||
        ext.ctrl_type > MCP_CTRL_NON_ISO_FD ||
        ext.ctrl_mode > MCP_MODE_INTERNAL_LOOPBACK ||
        ext.timing_mode > 1) {
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }

    esp_err_t err = ESP_OK;
    if (ext.ctrl_type != mcp2518fd_get_ctrl_type()) {
        err = mcp2518fd_set_ctrl_type(ext.ctrl_type);
    }
    if (err == ESP_OK && ext.ctrl_mode != mcp2518fd_get_ctrl_mode()) {
        err = mcp2518fd_set_ctrl_mode(ext.ctrl_mode);
    }
    if (err == ESP_OK) {
        if (ext.timing_mode == 1) {
            err = mcp2518fd_set_raw_timing(ext.arb_nbcfg, ext.data_nbcfg);
        } else {
            err = mcp2518fd_set_bitrate(cfg.arb_kbps, cfg.data_kbps,
                                        cfg.sample_point);
        }
    }
    if (err == ESP_OK) {
        err = mcp2518fd_set_tdc(cfg.tdc_mode, cfg.tdc_offset);
    }
    if (err == ESP_OK) {
        s_opt_flags = ext.opt_flags & (CFG_OPT_ECHO_TX |
                                       CFG_OPT_AUTO_STATS);
    }
    uint8_t mode;
    int8_t offset;
    if (err == ESP_OK) {
        mcp2518fd_get_tdc(&mode, &offset);
        cfg.tdc_mode = mode;
        cfg.tdc_offset = offset;
        cfg.arb_kbps = mcp2518fd_arb_kbps();
        cfg.data_kbps = mcp2518fd_data_kbps();
        cfg.sample_point = mcp2518fd_sample_point();
    }
    send_cfg_ack(seq, err == ESP_OK ? 0 : 2, &cfg, -1);
}

static void handle_cfg_get(const uint8_t *payload, uint16_t length,
                           uint16_t seq)
{
    const uint8_t channel = length >= 1 ? payload[0] : 0;
    if (channel != 0) {
        uint8_t empty[32] = {0};
        send_packet(MSG_CFG_INFO, seq, empty, sizeof(empty));
        return;
    }
    send_cfg_info(seq);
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

static void e2e_apply(cyc_slot_t *slot)
{
    if (slot->e2e_idx >= MAX_E2E_GROUPS) {
        return;
    }
    e2e_group_t *group = &s_e2e[slot->e2e_idx];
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
    const uint8_t count = payload[0] > MAX_E2E_GROUPS
                              ? MAX_E2E_GROUPS : payload[0];
    if (s_cyc_lock != NULL) {
        xSemaphoreTake(s_cyc_lock, portMAX_DELAY);
    }
    memset(s_e2e, 0, sizeof(s_e2e));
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
        s_e2e[i].used = true;
        s_e2e[i].profile = entry.profile;
        s_e2e[i].counter_mod = entry.counter_mod ? entry.counter_mod : 15;
        s_e2e[i].byte_offset = entry.byte_offset;
        s_e2e[i].data_length_bytes = entry.data_length_bytes;
        s_e2e[i].data_id = entry.data_id;
        s_e2e[i].counter_offset_bits = entry.counter_offset_bits;
        s_e2e[i].crc_offset_bits = entry.crc_offset_bits;
        s_e2e[i].data_id_mode = entry.data_id_mode;
        s_e2e[i].counter_bits = entry.counter_bits ? entry.counter_bits : 4;
        s_e2e[i].counter = entry.counter_init;
    }
    if (s_cyc_lock != NULL) {
        xSemaphoreGive(s_cyc_lock);
    }
    ESP_LOGI(TAG, "E2E pre-TX groups: %u", (unsigned)count);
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
    if (channel != 0) {
        return;
    }
    if (target != 0) {
        /* Software filtering is performed by the host before dispatch. */
        return;
    }
    if (action == 2) {
        s_hw_filter_count = 0;
        (void)mcp2518fd_set_filters(NULL, 0);
        return;
    }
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
            if (s_hw_filter_count < MAX_HW_FILTERS) {
                s_hw_filters[s_hw_filter_count].id = id & 0x1FFFFFFF;
                s_hw_filters[s_hw_filter_count].mask = mask & 0x1FFFFFFF;
                s_hw_filters[s_hw_filter_count].extended =
                    (flags & 0x01) != 0;
                s_hw_filter_count++;
            }
        } else if (action == 0) {
            for (uint8_t n = 0; n < s_hw_filter_count; n++) {
                if (id == 0 || s_hw_filters[n].id == (id & 0x1FFFFFFF)) {
                    memmove(&s_hw_filters[n], &s_hw_filters[n + 1],
                            (s_hw_filter_count - n - 1) *
                            sizeof(mcp_filter_t));
                    s_hw_filter_count--;
                    if (id != 0) {
                        break;
                    }
                    n--;
                }
            }
        }
    }
    (void)mcp2518fd_set_filters(s_hw_filters, s_hw_filter_count);
    ESP_LOGI(TAG, "Hardware filters: %u", (unsigned)s_hw_filter_count);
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
    }
    if (mcp2518fd_set_bitrate(cfg.arb_kbps, cfg.data_kbps,
                              cfg.sample_point) != ESP_OK) {
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }
    const int8_t best = mcp2518fd_calibrate_tdc();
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
        if (header.chn != 0) {
            offset = (uint16_t)(offset + record_len);
            continue;
        }

        if (s_cyc_lock != NULL) {
            xSemaphoreTake(s_cyc_lock, portMAX_DELAY);
        }
        cyc_slot_t *slot = NULL;
        for (int i = 0; i < MAX_CYC_SLOTS; i++) {
            if (s_cyc[i].used && s_cyc[i].slot_id == slot_id) {
                slot = &s_cyc[i];
                break;
            }
        }
        const bool delete = (op == CYC_OP_DELETE) || period_us == 0;
        if (delete) {
            if (slot != NULL) {
                slot->used = false;
            }
        } else {
            if (slot == NULL) {
                for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                    if (!s_cyc[i].used) {
                        slot = &s_cyc[i];
                        memset(slot, 0, sizeof(*slot));
                        slot->used = true;
                        slot->slot_id = slot_id;
                        slot->next_due_mcp_us = timebase_now_mcp() + period_us;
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
                    const int64_t now = timebase_now_mcp();
                    slot->paused = false;
                    if (slot->period_us != 0 &&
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
        if (s_cyc_lock != NULL) {
            xSemaphoreGive(s_cyc_lock);
        }
        offset = (uint16_t)(offset + record_len);
    }
}

static void bus_health_task(void *arg)
{
    (void)arg;
    while (true) {
        if (!mcp2518fd_is_ready() || mcp2518fd_is_offline()) {
            s_bus_probe_fail = 0;
            s_bus_fault = false;
        } else {
            mcp2518fd_frame_t probe = {
                .id = BUS_PROBE_ID,
                .dlc = 0,
                .extended = false,
                .fd = false,
            };
            const esp_err_t err = can_send_locked(
                &probe, pdMS_TO_TICKS(100));
            if (err == ESP_OK) {
                s_bus_probe_fail = 0;
                s_bus_fault = false;
            } else {
                s_bus_probe_fail++;
                if (s_bus_probe_fail >= BUS_PROBE_FAIL_LIMIT) {
                    s_bus_fault = true;
                }
                if (s_bus_probe_fail >= BUS_PROBE_RECOVER_LIMIT) {
                    ESP_LOGW(TAG,
                             "Bus probes failing; resetting CAN controller");
                    if (mcp2518fd_reset() == ESP_OK) {
                        s_bus_probe_fail = 0;
                        s_bus_fault = false;
                    }
                }
            }
        }
        vTaskDelay(pdMS_TO_TICKS(BUS_PROBE_PERIOD_MS));
    }
}

static void cyc_task(void *arg)
{
    (void)arg;
    /* FreeRTOS ticks are 1 ms, too coarse for a <500 us p99 target. Sleep
     * until shortly before the earliest deadline, then spin on the 64-bit
     * microsecond timer for the last couple of milliseconds. The lock is
     * released while sleeping, so CYC_SET can update slots concurrently. */
    const int64_t pre_spin_us = 1500;
    const int64_t pre_spin_precise_us = 3000;
    while (true) {
        /* A cyclic slot is host-owned. If the host disappears, stop sending
         * instead of leaving a stale transmitter running on the bus. */
        if (!bstp_link_host_connected()) {
            if (s_cyc_lock != NULL &&
                xSemaphoreTake(s_cyc_lock, pdMS_TO_TICKS(20)) == pdTRUE) {
                for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                    s_cyc[i].used = false;
                }
                xSemaphoreGive(s_cyc_lock);
            }
            vTaskDelay(pdMS_TO_TICKS(100));
            continue;
        }

        int64_t earliest = INT64_MAX;
        bool precise_due = false;
        if (s_cyc_lock != NULL &&
            xSemaphoreTake(s_cyc_lock, pdMS_TO_TICKS(5)) == pdTRUE) {
            for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                const cyc_slot_t *slot = &s_cyc[i];
                if (slot->used && !slot->paused && slot->period_us != 0 &&
                    slot->next_due_mcp_us < earliest) {
                    earliest = slot->next_due_mcp_us;
                    precise_due = slot->precise;
                }
            }
            xSemaphoreGive(s_cyc_lock);
        }
        if (earliest == INT64_MAX) {
            vTaskDelay(pdMS_TO_TICKS(5));
            continue;
        }

        const int64_t spin_us = precise_due ? pre_spin_precise_us
                                            : pre_spin_us;
        int64_t now_esp = esp_timer_get_time();
        const int64_t earliest_esp = timebase_mcp_to_esp(earliest);
        if (now_esp + spin_us < earliest_esp) {
            int64_t sleep_us = earliest_esp - now_esp - spin_us;
            /* Cap the nap so a newly created slot is noticed quickly. */
            if (sleep_us > 2000) sleep_us = 2000;
            /* Floor, never ceil: waking up early is harmless (we spin the
             * rest), overshooting the deadline would show up as jitter. */
            const TickType_t ticks =
                pdMS_TO_TICKS((uint32_t)(sleep_us / 1000));
            if (ticks > 0) {
                vTaskDelay(ticks);
                continue;
            }
        }

        while (esp_timer_get_time() < earliest_esp) {
            /* Short busy wait: the 1 ms tick cannot hit sub-500 us. */
        }

        if (s_cyc_lock != NULL &&
            xSemaphoreTake(s_cyc_lock, pdMS_TO_TICKS(5)) == pdTRUE) {
            const int64_t now_mcp = timebase_now_mcp();
            for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                cyc_slot_t *slot = &s_cyc[i];
                if (!slot->used || slot->paused || slot->period_us == 0 ||
                    now_mcp < slot->next_due_mcp_us) {
                    continue;
                }
                if (mcp2518fd_is_offline()) {
                    /* Intentional offline is not a scheduling miss. */
                    slot->next_due_mcp_us += slot->period_us;
                    if (slot->next_due_mcp_us < now_mcp) {
                        slot->next_due_mcp_us = now_mcp + slot->period_us;
                    }
                    continue;
                }
                e2e_apply(slot);
                const int64_t start_us = esp_timer_get_time();
                const int64_t due_esp = timebase_mcp_to_esp(
                    slot->next_due_mcp_us);
                slot->frame.timestamp_us = mcp2518fd_timestamp_us64();
                const esp_err_t err =
                    can_send_locked(&slot->frame, pdMS_TO_TICKS(3));
                if (err == ESP_OK) {
                    note_jitter(start_us - due_esp);
                    bstp_link_send_tx(&slot->frame, 0);
                }
                bstp_link_note_tx(err == ESP_OK, &slot->frame);
                if (slot->no_comp) {
                    /* wo_compensation: next period starts at the actual send
                     * time, so drift accumulates by design. */
                    slot->next_due_mcp_us = now_mcp + slot->period_us;
                } else {
                    slot->next_due_mcp_us += slot->period_us;
                    if (slot->next_due_mcp_us < now_mcp) {
                        slot->miss++;
                        slot->next_due_mcp_us = now_mcp + slot->period_us;
                    }
                }
                /* A failed bus transmission is counted in STAT.tx_fail, not
                 * as a scheduling miss; otherwise an intermittent peer would
                 * make the cyclic timing metric meaningless. */
            }
            xSemaphoreGive(s_cyc_lock);
        }
    }
}

static void send_stat(uint16_t seq)
{
    uint32_t trec = mcp2518fd_debug_trec();
    const uint8_t tec = (uint8_t)((trec >> 8) & 0xFF);
    const uint8_t rec = (uint8_t)(trec & 0xFF);
    const bool controller_fault =
        (trec & ((1u << 21) | (1u << 20) | (1u << 19))) != 0;
    uint8_t err = 0;
    if (!mcp2518fd_is_ready()) {
        err = 4;                                  /* SPI/controller lost */
    } else if (mcp2518fd_is_offline()) {
        err = 3;                                  /* host-requested offline */
    } else if (s_bus_fault ||
               (controller_fault && s_rx_frames == 0)) {
        err = 5;                                  /* NO ACK: no peer seen */
    } else if (trec & (1u << 21)) {
        err = 3;                                  /* TXBO */
    } else if (trec & ((1u << 20) | (1u << 19))) {
        err = 2;                                  /* TXBP/RXBP */
    } else if (tec > 96 || rec > 96) {
        err = 2;
    } else if (tec > 0 || rec > 0) {
        err = 1;
    }

    uint8_t payload[75] = {0};
    uint32_t cyc_active = 0;
    uint32_t cyc_miss = 0;
    uint32_t jitter = 0;
    if (s_cyc_lock != NULL &&
        xSemaphoreTake(s_cyc_lock, pdMS_TO_TICKS(10)) == pdTRUE) {
        for (int i = 0; i < MAX_CYC_SLOTS; i++) {
            if (s_cyc[i].used && !s_cyc[i].paused &&
                s_cyc[i].period_us != 0) {
                cyc_active++;
                cyc_miss += s_cyc[i].miss;
            }
        }
        jitter = jitter_p99();
        xSemaphoreGive(s_cyc_lock);
    }
    const int64_t now_us = esp_timer_get_time();
    const uint64_t busy_us = s_bus_busy_us;
    uint32_t elapsed_us = 0;
    if (s_load_last_us != 0 && now_us > s_load_last_us) {
        elapsed_us = (uint32_t)(now_us - s_load_last_us);
    }
    uint32_t load = 0;
    if (elapsed_us > 0) {
        load = (uint32_t)(((uint64_t)busy_us * 1000u) / elapsed_us);
        if (load > 1000u) {
            load = 1000u;
        }
    }
    if (load > s_peak_load_permille) {
        s_peak_load_permille = load;
    }
    s_bus_busy_us = 0;
    s_load_last_us = now_us;

    put_u64(payload, (uint64_t)now_us);
    put_u32(payload + 8, s_rx_frames);
    put_u32(payload + 12, s_tx_frames);
    put_u32(payload + 16, mcp2518fd_get_rx_drop());
    put_u32(payload + 20, s_tx_fail);
    put_u32(payload + 24, cyc_active);
    put_u32(payload + 28, cyc_miss);
    put_u32(payload + 32, jitter);
    payload[36] = (uint8_t)(load & 0xFF);
    payload[37] = (uint8_t)(load >> 8);
    payload[38] = err;
    payload[39] = tec;
    payload[40] = rec;
    payload[41] = 0;                       /* link_up: no Ethernet yet */
    payload[42] = wifi_portal_is_enabled() ? 1 : 0;

    /* Extension: peak load and per-type counters (firmware >= 0.3.0). */
    put_u32(payload + 43, s_peak_load_permille);
    uint32_t rx_std = 0, rx_ext = 0, rx_remote = 0, rx_fd = 0, rx_classic = 0;
    mcp2518fd_get_rx_stats(&rx_std, &rx_ext, &rx_remote, &rx_fd,
                           &rx_classic);
    put_u32(payload + 47, rx_std);
    put_u32(payload + 51, rx_ext);
    put_u32(payload + 55, rx_remote);
    put_u32(payload + 59, rx_fd);
    put_u32(payload + 63, rx_classic);
    put_u32(payload + 67, s_tx_echo_count);
    payload[71] = mcp2518fd_rx_pending() ? 1 : 0;
    payload[72] = 0;                       /* TXQ free: one-shot queue */
    payload[73] = (uint8_t)wifi_portal_get_tx_power();
    payload[74] = 0;
    s_peak_load_permille = 0;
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
    REG_SET_BIT(RTC_CNTL_OPTION1_REG, RTC_CNTL_FORCE_DOWNLOAD_BOOT);
    esp_restart();
    vTaskDelete(NULL);
}

static void send_ctrl_ack(uint16_t seq, uint8_t command, uint8_t status)
{
    const uint8_t payload[2] = {command, status};
    send_packet(MSG_CTRL_ACK, seq, payload, sizeof(payload));
}

static void reset_runtime_state(void)
{
    /* Take the cyclic lock so an in-flight send cannot increment the TX
     * counter after we clear it. */
    if (s_cyc_lock != NULL) {
        xSemaphoreTake(s_cyc_lock, portMAX_DELAY);
    }
    s_rx_frames = 0;
    s_tx_frames = 0;
    s_tx_fail = 0;
    s_tx_echo_count = 0;
    s_peak_load_permille = 0;
    s_rx_seq = 0;
    for (int i = 0; i < MAX_E2E_GROUPS; i++) {
        s_e2e[i].counter = 0;
    }
    s_jitter_count = 0;
    s_jitter_index = 0;
    memset(s_jitter_us, 0, sizeof(s_jitter_us));
    s_bus_busy_us = 0;
    s_load_last_us = 0;
    s_bus_probe_fail = 0;
    s_bus_fault = false;
    memset(s_cyc, 0, sizeof(s_cyc));
    if (s_cyc_lock != NULL) {
        xSemaphoreGive(s_cyc_lock);
    }
}

static void handle_packet(uint8_t msg_type, uint16_t seq, uint8_t flags,
                          const uint8_t *payload, uint16_t length)
{
    s_last_host_tick = xTaskGetTickCount();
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
        send_stat(seq);
        break;
    case MSG_CTRL: {
        if (length < 1) {
            send_ctrl_ack(seq, 0, 1);
            break;
        }
        const uint8_t command = payload[0];
        esp_err_t err = ESP_ERR_INVALID_ARG;
        if (command == CTRL_BUS_ON) {
            err = mcp2518fd_set_normal();
        } else if (command == CTRL_BUS_OFF) {
            err = mcp2518fd_set_offline();
        } else if (command == CTRL_RESET) {
            err = mcp2518fd_reset();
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
        if (err == ESP_OK && command == CTRL_RESET) {
            reset_runtime_state();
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
    (void)uart_write_bytes(BSTP_UART, text, (size_t)length);
    /* Mirror the human-readable console to the native USB CDC so a board
     * connected only through USB OTG can still be inspected manually. */
    if (usb_link_connected()) {
        (void)usb_link_write((const uint8_t *)text, (size_t)length);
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
            "  stat     - device status\r\n"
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
            "hardware=BSP-HW-0.1.0\r\n"
            "profile=ESP32-S3 + MCP2518FD (single CAN-FD)\r\n"
            "serial=%s\r\n"
            "endpoints=%u (only present ones are routable)\r\n",
            esp_app_get_description()->version, serial,
            (unsigned)ENDPOINT_COUNT);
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
    } else if (strcmp(line, "stat") == 0) {
        uint32_t rx = 0, tx = 0, fail = 0;
        bstp_link_get_counters(&rx, &tx, &fail);
        uint32_t slots = 0;
        uint32_t miss = 0;
        if (s_cyc_lock != NULL &&
            xSemaphoreTake(s_cyc_lock, pdMS_TO_TICKS(20)) == pdTRUE) {
            for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                if (s_cyc[i].used) {
                    slots++;
                    miss += s_cyc[i].miss;
                }
            }
            xSemaphoreGive(s_cyc_lock);
        }
        const uint32_t trec = mcp2518fd_debug_trec();
        clock_sync_status_t sync;
        clock_sync_get_status(&sync);
        const char *state = !mcp2518fd_is_ready() ? "BUS FAIL" :
                            (mcp2518fd_is_offline() ? "OFFLINE" :
                             (bstp_link_bus_fault() ? "NO ACK" : "READY"));
        length = snprintf(reply, sizeof(reply),
            "BusSpy %s\r\n"
            "state=%s  host=%s\r\n"
            "uptime=%lld us\r\n"
            "rx=%lu tx=%lu fail=%lu\r\n"
            "cyc_slots=%lu cyc_miss=%lu p99=%lu us\r\n"
            "TEC=%lu REC=%lu\r\n"
            "clock_valid=%d offset=%lld us drift=%ld ppm clko=%lu Hz\r\n",
            esp_app_get_description()->version, state,
            bstp_link_host_connected() ? "UP" : "DOWN",
            (long long)esp_timer_get_time(),
            (unsigned long)rx, (unsigned long)tx, (unsigned long)fail,
            (unsigned long)slots, (unsigned long)miss,
            (unsigned long)jitter_p99(),
            (unsigned long)((trec >> 8) & 0xFF),
            (unsigned long)(trec & 0xFF),
            (int)sync.valid, (long long)sync.offset_us,
            (long)sync.drift_ppm, (unsigned long)clock_ref_hz());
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
    s_can_tx_lock = xSemaphoreCreateMutex();
    s_cyc_lock = xSemaphoreCreateMutex();
    s_usb_stream = xStreamBufferCreate(2048, 1);
    if (s_tx_lock == NULL || s_can_tx_lock == NULL ||
        s_cyc_lock == NULL || s_usb_stream == NULL) {
        return ESP_ERR_NO_MEM;
    }
    if (xTaskCreate(bstp_task, "bstp", 4096, NULL, 6, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    if (xTaskCreate(cyc_task, "cyc", 4096, NULL, 5, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    if (xTaskCreate(bus_health_task, "bus_health", 3072, NULL, 2, NULL) !=
        pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    ESP_LOGI(TAG, "BSTP over UART0 at %d baud", BSTP_BAUD);
    return ESP_OK;
}
