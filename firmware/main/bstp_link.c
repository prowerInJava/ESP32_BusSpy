#include "bstp_link.h"

#include <string.h>

#include "driver/uart.h"
#include "esp_check.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/stream_buffer.h"
#include "freertos/task.h"

#include "usb_link.h"
#define BSTP_MAGIC 0x50545342u
#define BSTP_VERSION 1
#define BSTP_UART UART_NUM_0
#define BSTP_BAUD 115200
#define BSTP_BUF_SIZE 1024
#define BSTP_MAX_PAYLOAD 512

#define MSG_HELLO 0x01
#define MSG_CFG_SET 0x02
#define MSG_TX_FRAME 0x10
#define MSG_CYC_SET 0x11
#define MSG_CTRL 0x13
#define MSG_CFG_CALIBRATE 0x14
#define MSG_HELLO_ACK 0x81
#define MSG_CFG_ACK 0x82
#define MSG_RX_FRAME 0x90
#define MSG_STAT 0x91

#define CTRL_BUS_ON 4
#define CTRL_BUS_OFF 5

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

static const char *TAG = "bstp";
static SemaphoreHandle_t s_tx_lock;
static uint8_t s_rx_buf[BSTP_BUF_SIZE];
static size_t s_rx_len;
static uint32_t s_rx_frames;
static uint32_t s_tx_frames;
static uint32_t s_tx_fail;
static TickType_t s_last_host_tick;

#define MAX_CYC_SLOTS 32
typedef struct {
    bool used;
    uint16_t slot_id;
    uint32_t period_us;
    int64_t next_due_us;
    uint32_t miss;
    mcp2518fd_frame_t frame;
} cyc_slot_t;

static cyc_slot_t s_cyc[MAX_CYC_SLOTS];
static SemaphoreHandle_t s_cyc_lock;
static StreamBufferHandle_t s_usb_stream;

_Static_assert(sizeof(bstp_header_t) == 12, "BSTP header must be 12 bytes");
_Static_assert(sizeof(bstp_frame_hdr_t) == 16, "BSTP frame header must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_t) == 16, "BSTP config must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_ack_t) == 16, "BSTP ack must be 16 bytes");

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

static uint64_t get_u64(const uint8_t *p)
{
    return (uint64_t)get_u32(p) | ((uint64_t)get_u32(p + 4) << 32);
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

void bstp_link_note_tx(bool ok)
{
    if (ok) {
        s_tx_frames++;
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

void bstp_link_send_rx(const mcp2518fd_frame_t *frame, uint8_t channel,
                       uint32_t ts_us)
{
    if (frame == NULL || frame->dlc > 64) {
        return;
    }
    uint8_t payload[16 + 64 + 3];
    bstp_frame_hdr_t *header = (bstp_frame_hdr_t *)payload;
    header->ts_us = ts_us;
    header->raw_id = frame->id & 0x1FFFFFFF;
    if (frame->extended) header->raw_id |= ID_IDE;
    header->chn = channel;
    header->len = frame->dlc;
    header->flags = (frame->fd ? F_FD : 0) |
                    (frame->brs ? F_BRS : 0) |
                    (frame->esi ? F_ESI : 0);
    header->reserved = 0;
    memcpy(payload + 16, frame->data, frame->dlc);
    const uint16_t padded = (uint16_t)((frame->dlc + 3u) & ~3u);
    memset(payload + 16 + frame->dlc, 0, padded - frame->dlc);
    send_packet(MSG_RX_FRAME, 0, payload, (uint16_t)(16 + padded));
    s_rx_frames++;
}

static void handle_tx_frames(const uint8_t *payload, uint16_t length)
{
    uint16_t offset = 0;
    while (offset + sizeof(bstp_frame_hdr_t) <= length) {
        bstp_frame_hdr_t header;
        memcpy(&header, payload + offset, sizeof(header));
        offset += sizeof(header);
        if (header.len > 64 || offset + header.len > length) {
            break;
        }

        mcp2518fd_frame_t frame = {
            .id = header.raw_id & 0x1FFFFFFF,
            .dlc = header.len,
            .extended = (header.raw_id & ID_IDE) != 0,
            .fd = (header.flags & F_FD) != 0,
            .brs = (header.flags & F_BRS) != 0,
            .esi = (header.flags & F_ESI) != 0,
        };
        memcpy(frame.data, payload + offset, header.len);
        const esp_err_t err = mcp2518fd_send(&frame, pdMS_TO_TICKS(100));
        bstp_link_note_tx(err == ESP_OK);
        if (err != ESP_OK) {
            ESP_LOGW(TAG, "host TX failed: %s", esp_err_to_name(err));
        }
        offset += (uint16_t)((header.len + 3u) & ~3u);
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
    send_packet(MSG_CFG_ACK, seq, (const uint8_t *)&ack, sizeof(ack));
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

    if (cfg.arb_kbps != 500 || cfg.data_kbps != 2000 ||
        cfg.sample_point != 80 ||
        cfg.tdc_mode > MCP_TDC_MANUAL) {
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }

    const esp_err_t err = mcp2518fd_set_tdc(cfg.tdc_mode, cfg.tdc_offset);
    uint8_t mode;
    int8_t offset;
    if (err == ESP_OK) {
        mcp2518fd_get_tdc(&mode, &offset);
        cfg.tdc_mode = mode;
        cfg.tdc_offset = offset;
    }
    send_cfg_ack(seq, err == ESP_OK ? 0 : 2, &cfg, -1);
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
        bstp_frame_hdr_t header;
        memcpy(&header, payload + offset + 12, sizeof(header));
        const uint16_t data_off = (uint16_t)(offset + 12 + sizeof(header));
        if (header.len > 64 || data_off + header.len > length) {
            break;
        }
        const uint16_t record_len = (uint16_t)(12 + sizeof(header) +
                                  ((header.len + 3u) & ~3u));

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
        if (period_us == 0) {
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
                        slot->next_due_us = esp_timer_get_time() + period_us;
                        break;
                    }
                }
            }
            if (slot != NULL) {
                slot->period_us = period_us;
                slot->frame.id = header.raw_id & 0x1FFFFFFF;
                slot->frame.dlc = header.len;
                slot->frame.extended = (header.raw_id & ID_IDE) != 0;
                slot->frame.fd = (header.flags & F_FD) != 0;
                slot->frame.brs = (header.flags & F_BRS) != 0;
                memcpy(slot->frame.data, payload + data_off, header.len);
            }
        }
        if (s_cyc_lock != NULL) {
            xSemaphoreGive(s_cyc_lock);
        }
        offset = (uint16_t)(offset + record_len);
    }
}

static void cyc_task(void *arg)
{
    (void)arg;
    while (true) {
        const int64_t now = esp_timer_get_time();
        if (s_cyc_lock != NULL &&
            xSemaphoreTake(s_cyc_lock, pdMS_TO_TICKS(5)) == pdTRUE) {
            for (int i = 0; i < MAX_CYC_SLOTS; i++) {
                cyc_slot_t *slot = &s_cyc[i];
                if (!slot->used || slot->period_us == 0 ||
                    now < slot->next_due_us) {
                    continue;
                }
                const esp_err_t err =
                    mcp2518fd_send(&slot->frame, pdMS_TO_TICKS(10));
                bstp_link_note_tx(err == ESP_OK);
                if (err != ESP_OK) {
                    slot->miss++;
                }
                slot->next_due_us += slot->period_us;
                if (slot->next_due_us < now) {
                    slot->miss++;
                    slot->next_due_us = now + slot->period_us;
                }
            }
            xSemaphoreGive(s_cyc_lock);
        }
        vTaskDelay(pdMS_TO_TICKS(1));
    }
}

static void send_stat(uint16_t seq)
{
    uint32_t trec = mcp2518fd_debug_trec();
    uint8_t err = 0;
    if (trec & (1u << 21)) err = 3;       /* TXBO */
    else if (trec & (1u << 20)) err = 2;  /* TXBP */
    else if (trec & (1u << 19)) err = 2;  /* RXBP */

    uint8_t payload[43] = {0};
    uint32_t cyc_active = 0;
    uint32_t cyc_miss = 0;
    if (s_cyc_lock != NULL &&
        xSemaphoreTake(s_cyc_lock, pdMS_TO_TICKS(10)) == pdTRUE) {
        for (int i = 0; i < MAX_CYC_SLOTS; i++) {
            if (s_cyc[i].used && s_cyc[i].period_us != 0) {
                cyc_active++;
                cyc_miss += s_cyc[i].miss;
            }
        }
        xSemaphoreGive(s_cyc_lock);
    }
    put_u64(payload, (uint64_t)esp_timer_get_time());
    put_u32(payload + 8, s_rx_frames);
    put_u32(payload + 12, s_tx_frames);
    put_u32(payload + 16, 0);             /* rx_drop */
    put_u32(payload + 20, s_tx_fail);
    put_u32(payload + 24, cyc_active);
    put_u32(payload + 28, cyc_miss);
    put_u32(payload + 32, 0);             /* jitter_p99_us */
    payload[36] = 0;                       /* bus_load low byte */
    payload[37] = 0;
    payload[38] = err;
    payload[39] = (uint8_t)((trec >> 8) & 0xFF);
    payload[40] = (uint8_t)(trec & 0xFF);
    payload[41] = 1;                       /* link_up */
    payload[42] = 0;                       /* wifi_up */
    send_packet(MSG_STAT, seq, payload, sizeof(payload));
}

static void handle_packet(uint8_t msg_type, uint16_t seq,
                          const uint8_t *payload, uint16_t length)
{
    s_last_host_tick = xTaskGetTickCount();
    switch (msg_type) {
    case MSG_HELLO: {
        uint8_t info[4] = {1, 0, 0, 0};
        send_packet(MSG_HELLO_ACK, seq, info, sizeof(info));
        break;
    }
    case MSG_TX_FRAME:
        handle_tx_frames(payload, length);
        break;
    case MSG_CYC_SET:
        handle_cyc_set(payload, length);
        break;
    case MSG_CFG_SET:
        handle_cfg_set(payload, length, seq);
        break;
    case MSG_CFG_CALIBRATE:
        handle_calibrate(payload, length, seq);
        break;
    case MSG_STAT:
        send_stat(seq);
        break;
    case MSG_CTRL:
        if (length >= 1) {
            if (payload[0] == CTRL_BUS_ON) {
                mcp2518fd_set_normal();
            } else if (payload[0] == CTRL_BUS_OFF) {
                mcp2518fd_set_tdc(MCP_TDC_OFF, 0);
            }
        }
        break;
    default:
        break;
    }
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
            handle_packet(header.msg_type, header.seq,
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
    s_cyc_lock = xSemaphoreCreateMutex();
    s_usb_stream = xStreamBufferCreate(2048, 1);
    if (s_tx_lock == NULL || s_cyc_lock == NULL || s_usb_stream == NULL) {
        return ESP_ERR_NO_MEM;
    }
    if (xTaskCreate(bstp_task, "bstp", 4096, NULL, 6, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    if (xTaskCreate(cyc_task, "cyc", 4096, NULL, 5, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    ESP_LOGI(TAG, "BSTP over UART0 at %d baud", BSTP_BAUD);
    return ESP_OK;
}
