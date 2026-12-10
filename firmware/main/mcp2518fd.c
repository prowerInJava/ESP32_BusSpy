#include "mcp2518fd.h"

#include <string.h>

#include "board.h"
#include "driver/gpio.h"
#include "driver/spi_master.h"
#include "esp_log.h"
#include "nvs.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

/*
 * MCP2518FD minimal driver (P0).
 * - SPI2 access to SFRs and the 2 KB message RAM.
 * - 500 kbit/s nominal + 2 Mbit/s data phase.
 * - Configuration / Internal Loopback / Normal FD modes.
 * - TXQ transmit, RX FIFO1 receive.
 * Keep comments short; detailed notes live in docs/FIRMWARE_CODE_GUIDE_CN.md.
 */

#define MCP_SPI_HOST SPI2_HOST
#define MCP_SPI_CLOCK_HZ (10 * 1000 * 1000)

#define REG_C1CON 0x000
#define REG_C1NBTCFG 0x004
#define REG_C1DBTCFG 0x008
#define REG_C1TDC 0x00C
#define REG_C1TBC 0x010
#define MCP_CLOCK_HZ 40000000u
#define REG_IOCON 0xE04
#define REG_C1TSCON 0x014
#define REG_C1TREC 0x034
#define REG_C1TXQCON 0x050
#define REG_C1TXQSTA 0x054
#define REG_C1TXQUA 0x058
#define REG_C1FIFOCON1 0x05C
#define REG_C1FIFOSTA1 0x060
#define REG_C1FIFOUA1 0x064
#define REG_C1FLTCON0 0x1D0
#define REG_C1FLTOBJ0 0x1F0
#define REG_C1MASK0 0x1F4
#define REG_OSC 0xE00
#define REG_DEVID 0xE14

#define REQOP_NORMAL_FD 0x0
#define REQOP_INTERNAL_LOOPBACK 0x2
#define REQOP_LISTEN_ONLY 0x3
#define REQOP_CONFIG 0x4

/* CiFIFOCONm bit 5 enables the per-object RX timestamp. */
#define FIFOCON_RXTSEN (1u << 5)

static const char *TAG = "mcp2518fd";
static spi_device_handle_t s_spi;
static SemaphoreHandle_t s_spi_lock;
static bool s_ready;
static bool s_offline;
static uint32_t s_io_failures;
static uint32_t s_tdc_value;
static uint32_t s_arb_kbps = 500;
static uint32_t s_data_kbps = 2000;
static uint8_t s_sample_point = 80;
static uint8_t s_ctrl_type = MCP_CTRL_ISO_FD;
static uint8_t s_ctrl_mode = MCP_MODE_NORMAL;
static bool s_raw_timing;
static uint32_t s_arb_nbcfg;
static uint32_t s_data_nbcfg;
static mcp_filter_t s_filters[MCP_MAX_FILTERS];
static uint8_t s_filter_count;
static uint32_t s_rx_drop;
static bool s_first_rx = true;
static uint32_t s_rx_std;
static uint32_t s_rx_ext;
static uint32_t s_rx_remote;
static uint32_t s_rx_fd;
static uint32_t s_rx_classic;

static uint8_t mode_to_reqop(uint8_t mode)
{
    if (mode == MCP_MODE_LISTEN_ONLY) {
        return REQOP_LISTEN_ONLY;
    }
    if (mode == MCP_MODE_INTERNAL_LOOPBACK) {
        return REQOP_INTERNAL_LOOPBACK;
    }
    return REQOP_NORMAL_FD;
}

/* 32-bit TBC is extended to 64 bit here. The status task polls it so an
 * idle bus does not hide a wrap for more than one period. */
static portMUX_TYPE s_ts_mux = portMUX_INITIALIZER_UNLOCKED;
static uint32_t s_ts_last;
static uint64_t s_ts_high;

static uint64_t extend_timestamp(uint32_t raw)
{
    taskENTER_CRITICAL(&s_ts_mux);
    const uint32_t previous = s_ts_last;
    /* Only a large backwards jump is a real 32-bit wrap. A small one is an
     * RX object timestamp captured before a status-task poll of TBC. */
    if (raw < previous && (previous - raw) > 0x80000000u) {
        s_ts_high += (1ULL << 32);
    }
    if (raw > previous) {
        s_ts_last = raw;
    }
    const uint64_t value = s_ts_high | raw;
    taskEXIT_CRITICAL(&s_ts_mux);
    return value;
}

static void reset_timestamp_state(void)
{
    taskENTER_CRITICAL(&s_ts_mux);
    s_ts_last = 0;
    s_ts_high = 0;
    taskEXIT_CRITICAL(&s_ts_mux);
}

static const uint8_t s_dlc_to_len[16] = {
    0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64,
};

/* CiTXQUA/CiFIFOUAm return an offset inside the 2 KB message RAM.
 * The SPI address of message RAM starts at 0x400. */
static uint16_t ram_address(uint32_t user_address)
{
    return (uint16_t)(0x400u + (user_address & 0x7FFu));
}

static uint8_t len_to_dlc(uint8_t len)
{
    if (len <= 8) {
        return len;
    }
    if (len <= 12) return 9;
    if (len <= 16) return 10;
    if (len <= 20) return 11;
    if (len <= 24) return 12;
    if (len <= 32) return 13;
    if (len <= 48) return 14;
    return 15;
}

static esp_err_t xfer(const uint8_t *tx, uint8_t *rx, size_t length)
{
    spi_transaction_t transaction = {
        .length = length * 8,
        .tx_buffer = tx,
        .rx_buffer = rx,
    };
    /* CAN RX task and the BSTP config/calibration task share SPI2. */
    if (s_spi_lock != NULL) {
        xSemaphoreTake(s_spi_lock, portMAX_DELAY);
    }
    const esp_err_t err = spi_device_transmit(s_spi, &transaction);
    if (s_spi_lock != NULL) {
        xSemaphoreGive(s_spi_lock);
    }
    if (err != ESP_OK) {
        if (s_ready && ++s_io_failures >= 3) {
            s_ready = false;
            ESP_LOGE(TAG, "SPI lost; controller marked unavailable");
        }
    } else {
        s_io_failures = 0;
    }
    return err;
}

esp_err_t mcp2518fd_read_reg(uint16_t address, uint32_t *value)
{
    /*
     * 2-byte command/address header:
     *   byte0 = 4-bit READ(0011) | address[11:8]
     *   byte1 = address[7:0]
     * Followed by 4 little-endian data bytes.
     */
    if (s_spi == NULL || value == NULL) {
        return ESP_ERR_INVALID_STATE;
    }
    const uint8_t tx[6] = {
        (uint8_t)((0x03 << 4) | ((address >> 8) & 0x0F)),
        (uint8_t)address, 0, 0, 0, 0,
    };
    uint8_t rx[6] = {0};
    esp_err_t err = xfer(tx, rx, sizeof(tx));
    if (err != ESP_OK) {
        return err;
    }
    /* 2-byte command/address header; SFR is little-endian. */
    *value = (uint32_t)rx[2] |
             ((uint32_t)rx[3] << 8) |
             ((uint32_t)rx[4] << 16) |
             ((uint32_t)rx[5] << 24);
    return ESP_OK;
}

esp_err_t mcp2518fd_write_reg(uint16_t address, uint32_t value)
{
    /* Same 2-byte header, then 4 little-endian data bytes. */
    if (s_spi == NULL) {
        return ESP_ERR_INVALID_STATE;
    }
    const uint8_t tx[6] = {
        (uint8_t)((0x02 << 4) | ((address >> 8) & 0x0F)),
        (uint8_t)address,
        (uint8_t)value, (uint8_t)(value >> 8),
        (uint8_t)(value >> 16), (uint8_t)(value >> 24),
    };
    return xfer(tx, NULL, sizeof(tx));
}

static esp_err_t ram_read(uint16_t address, uint8_t *data, size_t length)
{
    if ((length % 4) != 0) {
        return ESP_ERR_INVALID_ARG;
    }
    uint8_t tx[2 + 80] = {0};
    uint8_t rx[2 + 80] = {0};
    tx[0] = (uint8_t)((0x03 << 4) | ((address >> 8) & 0x0F));
    tx[1] = (uint8_t)address;
    esp_err_t err = xfer(tx, rx, 2 + length);
    if (err != ESP_OK) {
        return err;
    }
    memcpy(data, &rx[2], length);
    return ESP_OK;
}

static esp_err_t ram_write(uint16_t address, const uint8_t *data, size_t length)
{
    if ((length % 4) != 0) {
        return ESP_ERR_INVALID_ARG;
    }
    uint8_t tx[2 + 72];
    tx[0] = (uint8_t)((0x02 << 4) | ((address >> 8) & 0x0F));
    tx[1] = (uint8_t)address;
    memcpy(&tx[2], data, length);
    return xfer(tx, NULL, 2 + length);
}

static esp_err_t request_mode(uint8_t reqop)
{
    /*
     * REQOP[26:24] = requested mode, OPMOD[23:21] = current mode.
     * Poll OPMOD after writing REQOP. Normal FD and Internal Loopback
     * must pass through Configuration; set_normal() handles that.
     */
    uint32_t con;
    esp_err_t err = mcp2518fd_read_reg(REG_C1CON, &con);
    if (err != ESP_OK) {
        return err;
    }
    con &= ~(0x7u << 24);
    con |= ((uint32_t)(reqop & 0x7) << 24);
    err = mcp2518fd_write_reg(REG_C1CON, con);
    if (err != ESP_OK) {
        return err;
    }

    for (int i = 0; i < 100; i++) {
        err = mcp2518fd_read_reg(REG_C1CON, &con);
        if (err != ESP_OK) {
            return err;
        }
        if (((con >> 21) & 0x7) == reqop) {
            return ESP_OK;
        }
        vTaskDelay(1);
    }
    ESP_LOGE(TAG, "mode %u timeout, C1CON=0x%08lX", reqop,
             (unsigned long)con);
    return ESP_ERR_TIMEOUT;
}

static esp_err_t controller_reset(void)
{
    const uint8_t tx[2] = {0x00, 0x00};
    esp_err_t err = xfer(tx, NULL, sizeof(tx));
    if (err == ESP_OK) {
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    return err;
}

static bool calc_bit_timing(uint32_t rate_kbps, uint8_t sample_point,
                           uint32_t *nbcfg)
{
    if (rate_kbps == 0 || sample_point < 50 || sample_point > 95) {
        return false;
    }
    const uint32_t bit_hz = rate_kbps * 1000u;
    uint32_t best_brp = 0;
    uint32_t best_t1 = 0, best_t2 = 0;
    uint32_t best_error = 0xFFFFFFFFu;
    for (uint32_t brp = 1; brp <= 256; brp++) {
        const uint32_t total = MCP_CLOCK_HZ / (bit_hz * brp);
        if (total < 5 || total > 256) {
            continue;
        }
        uint32_t t2 = (total * (100u - sample_point) + 50u) / 100u;
        if (t2 < 1) t2 = 1;
        if (t2 > total - 2) t2 = total - 2;
        const uint32_t t1 = total - 1u - t2;
        if (t1 < 2) continue;
        const uint32_t actual = (1u + t1) * 100u / total;
        const uint32_t error = actual > sample_point
                                   ? actual - sample_point
                                   : sample_point - actual;
        if (error < best_error) {
            best_error = error;
            best_brp = brp;
            best_t1 = t1;
            best_t2 = t2;
        }
        if (best_error == 0) break;
    }
    if (best_brp == 0) {
        return false;
    }
    uint32_t sjw = best_t2 < 4 ? best_t2 : 4;
    *nbcfg = ((best_brp - 1u) << 24) |
             ((best_t1 - 1u) << 16) |
             ((best_t2 - 1u) << 8) |
             (sjw - 1u);
    return true;
}

static bool timing_reg_valid(uint32_t reg)
{
    const uint32_t brp = ((reg >> 24) & 0xFFu) + 1u;
    const uint32_t t1 = ((reg >> 16) & 0xFFu) + 1u;
    const uint32_t t2 = ((reg >> 8) & 0xFFu) + 1u;
    const uint32_t sjw = (reg & 0xFFu) + 1u;
    return brp >= 1 && t1 >= 2 && t1 <= 256 && t2 >= 1 && t2 <= 128 &&
           sjw >= 1 && sjw <= 128;
}

static uint32_t timing_reg_kbps(uint32_t reg)
{
    const uint32_t brp = ((reg >> 24) & 0xFFu) + 1u;
    const uint32_t t1 = ((reg >> 16) & 0xFFu) + 1u;
    const uint32_t t2 = ((reg >> 8) & 0xFFu) + 1u;
    const uint32_t total = 1u + t1 + t2;
    return MCP_CLOCK_HZ / (brp * total) / 1000u;
}

static uint8_t timing_reg_sample_point(uint32_t reg)
{
    const uint32_t t1 = ((reg >> 16) & 0xFFu) + 1u;
    const uint32_t t2 = ((reg >> 8) & 0xFFu) + 1u;
    const uint32_t total = 1u + t1 + t2;
    return (uint8_t)(((1u + t1) * 100u) / total);
}

static uint32_t filter_obj_word(const mcp_filter_t *filter)
{
    uint32_t word = filter->id & 0x1FFFFFFFu;
    if (filter->extended) {
        word |= (1u << 30);
    }
    return word;
}

static uint32_t filter_mask_word(const mcp_filter_t *filter)
{
    uint32_t word = filter->mask & 0x1FFFFFFFu;
    if (filter->extended) {
        word |= (1u << 30);
    }
    return word;
}

static esp_err_t configure_controller(void)
{
    /*
     * Configuration mode only.
     * 40 MHz: 500 kbit/s = 80 TQ, 2 Mbit/s = 20 TQ.
     * TXQ: 1 x 64 B. RX FIFO1: 16 x 64 B. Filter 0 accepts all to FIFO1.
     */
    uint32_t nbcfg = 0;
    uint32_t dbcfg = 0;
    if (s_raw_timing) {
        if (!timing_reg_valid(s_arb_nbcfg) ||
            !timing_reg_valid(s_data_nbcfg)) {
            return ESP_ERR_INVALID_ARG;
        }
        nbcfg = s_arb_nbcfg;
        dbcfg = s_data_nbcfg;
    } else if (!calc_bit_timing(s_arb_kbps, s_sample_point, &nbcfg) ||
               !calc_bit_timing(s_data_kbps, s_sample_point, &dbcfg)) {
        return ESP_ERR_INVALID_ARG;
    }
    esp_err_t err = mcp2518fd_write_reg(REG_C1NBTCFG, nbcfg);
    if (err != ESP_OK) return err;
    if ((err = mcp2518fd_write_reg(REG_C1DBTCFG, dbcfg)) != ESP_OK) return err;
    /* TDC off by default; manual/auto values are kept across resets. */
    if ((err = mcp2518fd_write_reg(REG_C1TDC, s_tdc_value)) != ESP_OK) return err;

    /* 1 us time base: 40 MHz / 40 = 1 MHz. Used for frame timestamps. */
    if ((err = mcp2518fd_write_reg(REG_C1TSCON, (1u << 16) | 39u)) != ESP_OK) return err;

    /* Optional CLKO reference: 40 MHz / 10 = 4 MHz, clock (not SOF).
     * SCLKDIV stays 0 so the MCP system clock/TBC are not divided.
     * The PCNT monitor uses BOARD_CAN1_CLKO_GPIO if the board is wired. */
    uint32_t osc = 0;
    if (mcp2518fd_read_reg(REG_OSC, &osc) == ESP_OK) {
        osc &= ~((3u << 5) | (1u << 4));
        osc |= (3u << 5);
        (void)mcp2518fd_write_reg(REG_OSC, osc);
    }
    uint32_t iocon = 0;
    if (mcp2518fd_read_reg(REG_IOCON, &iocon) == ESP_OK) {
        iocon &= ~(1u << 29);  /* IOCON.SOF = 0: CLKO outputs clock */
        (void)mcp2518fd_write_reg(REG_IOCON, iocon);
    }

    uint32_t con;
    /* TXQ: 64-byte payload, depth 1, TX enable, FIFO reset. */
    if ((err = mcp2518fd_write_reg(REG_C1TXQCON, 0xE0000480)) != ESP_OK) return err;
    /* RX FIFO1: 64-byte payload, 16-message queue, RX, timestamp capture,
     * FIFO reset. RXTSEN adds one 32-bit word to each object. */
    if ((err = mcp2518fd_write_reg(REG_C1FIFOCON1,
                                   0xEF000400u | FIFOCON_RXTSEN)) != ESP_OK) {
        return err;
    }
    /* Clear a stale RXOVIF left by the previous power cycle. */
    if ((err = mcp2518fd_write_reg(REG_C1FIFOSTA1, 0)) != ESP_OK) {
        return err;
    }

    /* Filters: clear all eight, then either program the host list or fall
     * back to a single accept-all filter on FIFO1. */
    for (uint8_t n = 0; n < MCP_MAX_FILTERS; n++) {
        if ((err = mcp2518fd_write_reg(
                 (uint16_t)(REG_C1FLTOBJ0 + 4u * n), 0)) != ESP_OK) return err;
        if ((err = mcp2518fd_write_reg(
                 (uint16_t)(REG_C1MASK0 + 4u * n), 0)) != ESP_OK) return err;
    }
    for (uint8_t n = 0; n < MCP_MAX_FILTERS / 4; n++) {
        if ((err = mcp2518fd_write_reg(
                 (uint16_t)(REG_C1FLTCON0 + 4u * n), 0)) != ESP_OK) return err;
    }
    if (s_filter_count == 0) {
        if ((err = mcp2518fd_write_reg(REG_C1FLTOBJ0, 0)) != ESP_OK) return err;
        if ((err = mcp2518fd_write_reg(REG_C1MASK0, 0)) != ESP_OK) return err;
        if ((err = mcp2518fd_write_reg(REG_C1FLTCON0, 0x00000081)) != ESP_OK) {
            return err;
        }
    } else {
        uint32_t fltcon[MCP_MAX_FILTERS / 4] = {0};
        for (uint8_t n = 0; n < s_filter_count && n < MCP_MAX_FILTERS; n++) {
            const mcp_filter_t *filter = &s_filters[n];
            if ((err = mcp2518fd_write_reg(
                     (uint16_t)(REG_C1FLTOBJ0 + 4u * n),
                     filter_obj_word(filter))) != ESP_OK) return err;
            if ((err = mcp2518fd_write_reg(
                     (uint16_t)(REG_C1MASK0 + 4u * n),
                     filter->mask == 0 ? 0 : filter_mask_word(filter))) != ESP_OK) {
                return err;
            }
            const uint8_t word_index = (uint8_t)(n / 4);
            const uint8_t shift = (uint8_t)((n % 4) * 8);
            fltcon[word_index] |= ((uint32_t)0x81u) << shift;
        }
        for (uint8_t n = 0; n < MCP_MAX_FILTERS / 4; n++) {
            if ((err = mcp2518fd_write_reg(
                     (uint16_t)(REG_C1FLTCON0 + 4u * n),
                     fltcon[n])) != ESP_OK) return err;
        }
    }

    /* Reserve TXQ RAM and select one-shot TX after the FIFO sizes are set. */
    if ((err = mcp2518fd_read_reg(REG_C1CON, &con)) != ESP_OK) return err;
    con &= ~(1u << 19);                 /* STEF = 0: no TEF */
    con |= (1u << 20);                  /* TXQEN = 1 */
    con |= (1u << 16);                  /* RTXAT = 1: one-shot TX */
    if (s_ctrl_type == MCP_CTRL_CLASSIC) {
        con |= (1u << 12);              /* BRSDIS = 1: no bit-rate switch */
    } else {
        con &= ~(1u << 12);
    }
    if (s_ctrl_type == MCP_CTRL_NON_ISO_FD) {
        con &= ~(1u << 5);              /* ISOCRCEN = 0 */
    } else {
        con |= (1u << 5);
    }
    if ((err = mcp2518fd_write_reg(REG_C1CON, con)) != ESP_OK) return err;

    return ESP_OK;
}

static void load_saved_timing(void)
{
    nvs_handle_t handle;
    if (nvs_open("canfd", NVS_READONLY, &handle) != ESP_OK) {
        return;
    }
    uint32_t value = 0;
    if (nvs_get_u32(handle, "arb", &value) == ESP_OK &&
        value >= 10 && value <= 1000) {
        s_arb_kbps = value;
    }
    if (nvs_get_u32(handle, "data", &value) == ESP_OK &&
        value >= 50 && value <= 8000) {
        s_data_kbps = value;
    }
    if (nvs_get_u32(handle, "sample", &value) == ESP_OK &&
        value >= 50 && value <= 95) {
        s_sample_point = (uint8_t)value;
    }
    uint8_t byte = 0;
    if (nvs_get_u8(handle, "type", &byte) == ESP_OK &&
        byte <= MCP_CTRL_NON_ISO_FD) {
        s_ctrl_type = byte;
    }
    if (nvs_get_u8(handle, "mode", &byte) == ESP_OK &&
        byte <= MCP_MODE_INTERNAL_LOOPBACK) {
        s_ctrl_mode = byte;
    }
    if (nvs_get_u8(handle, "raw", &byte) == ESP_OK && byte == 1) {
        uint32_t nbr = 0, dbr = 0;
        if (nvs_get_u32(handle, "nbr", &nbr) == ESP_OK &&
            nvs_get_u32(handle, "dbr", &dbr) == ESP_OK &&
            timing_reg_valid(nbr) && timing_reg_valid(dbr)) {
            s_raw_timing = true;
            s_arb_nbcfg = nbr;
            s_data_nbcfg = dbr;
            s_arb_kbps = timing_reg_kbps(nbr);
            s_data_kbps = timing_reg_kbps(dbr);
            s_sample_point = timing_reg_sample_point(nbr);
        }
    }
    nvs_close(handle);
}

static void save_timing(void)
{
    nvs_handle_t handle;
    if (nvs_open("canfd", NVS_READWRITE, &handle) != ESP_OK) {
        return;
    }
    (void)nvs_set_u32(handle, "arb", s_arb_kbps);
    (void)nvs_set_u32(handle, "data", s_data_kbps);
    (void)nvs_set_u32(handle, "sample", s_sample_point);
    (void)nvs_set_u8(handle, "type", s_ctrl_type);
    (void)nvs_set_u8(handle, "mode", s_ctrl_mode);
    (void)nvs_set_u8(handle, "raw", s_raw_timing ? 1 : 0);
    (void)nvs_set_u32(handle, "nbr", s_arb_nbcfg);
    (void)nvs_set_u32(handle, "dbr", s_data_nbcfg);
    (void)nvs_commit(handle);
    nvs_close(handle);
}

esp_err_t mcp2518fd_init(void)
{
    if (!s_ready) {
        load_saved_timing();
    }
    if (s_ready) {
        return ESP_OK;
    }

    if (s_spi_lock == NULL) {
        s_spi_lock = xSemaphoreCreateMutex();
        if (s_spi_lock == NULL) {
            return ESP_ERR_NO_MEM;
        }
    }
    reset_timestamp_state();

    const spi_bus_config_t bus_config = {
        .mosi_io_num = BOARD_CAN1_MOSI_GPIO,
        .miso_io_num = BOARD_CAN1_MISO_GPIO,
        .sclk_io_num = BOARD_CAN1_SCK_GPIO,
        .quadwp_io_num = -1,
        .quadhd_io_num = -1,
        .max_transfer_sz = 128,
    };
    esp_err_t err = ESP_OK;
    if (s_spi == NULL) {
        err = spi_bus_initialize(MCP_SPI_HOST, &bus_config, SPI_DMA_CH_AUTO);
        if (err != ESP_OK && err != ESP_ERR_INVALID_STATE) {
            ESP_LOGE(TAG, "SPI bus init failed: %s", esp_err_to_name(err));
            return err;
        }

        const spi_device_interface_config_t device_config = {
            .clock_speed_hz = MCP_SPI_CLOCK_HZ,
            .mode = 0,
            .spics_io_num = BOARD_CAN1_CS_GPIO,
            .queue_size = 1,
        };
        err = spi_bus_add_device(MCP_SPI_HOST, &device_config, &s_spi);
        if (err != ESP_OK) {
            ESP_LOGE(TAG, "SPI device add failed: %s", esp_err_to_name(err));
            return err;
        }
    }

    /* The controller may not be in Configuration mode after a warm reset. */
    if ((err = request_mode(REQOP_CONFIG)) != ESP_OK) {
        ESP_LOGW(TAG, "Could not enter configuration mode: %s",
                 esp_err_to_name(err));
        return err;
    }
    if ((err = controller_reset()) != ESP_OK) {
        ESP_LOGE(TAG, "Reset failed: %s", esp_err_to_name(err));
        return err;
    }
    if ((err = request_mode(REQOP_CONFIG)) != ESP_OK) {
        ESP_LOGE(TAG, "Not in configuration mode after reset: %s",
                 esp_err_to_name(err));
        return err;
    }
    if ((err = configure_controller()) != ESP_OK) {
        ESP_LOGE(TAG, "Register configuration failed: %s",
                 esp_err_to_name(err));
        return err;
    }

    s_ready = true;
    s_io_failures = 0;
    ESP_LOGI(TAG, "MCP2518FD configured for 500 kbit/s classic CAN");
    return ESP_OK;
}

esp_err_t mcp2518fd_set_bitrate(uint32_t arb_kbps, uint32_t data_kbps,
                                uint8_t sample_point)
{
    uint32_t nbcfg = 0;
    uint32_t dbcfg = 0;
    if (!calc_bit_timing(arb_kbps, sample_point, &nbcfg) ||
        !calc_bit_timing(data_kbps, sample_point, &dbcfg)) {
        return ESP_ERR_INVALID_ARG;
    }
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    const uint32_t old_arb = s_arb_kbps;
    const uint32_t old_data = s_data_kbps;
    const uint8_t old_sample = s_sample_point;
    const bool old_raw = s_raw_timing;
    s_arb_kbps = arb_kbps;
    s_data_kbps = data_kbps;
    s_sample_point = sample_point;
    s_raw_timing = false;
    const esp_err_t err = mcp2518fd_set_normal();
    if (err != ESP_OK) {
        s_arb_kbps = old_arb;
        s_data_kbps = old_data;
        s_sample_point = old_sample;
        s_raw_timing = old_raw;
        (void)mcp2518fd_set_normal();
    } else {
        save_timing();
    }
    return err;
}

esp_err_t mcp2518fd_set_raw_timing(uint32_t nbcfg, uint32_t dbcfg)
{
    if (!timing_reg_valid(nbcfg) || !timing_reg_valid(dbcfg)) {
        return ESP_ERR_INVALID_ARG;
    }
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    const bool old_raw = s_raw_timing;
    const uint32_t old_nb = s_arb_nbcfg;
    const uint32_t old_db = s_data_nbcfg;
    s_raw_timing = true;
    s_arb_nbcfg = nbcfg;
    s_data_nbcfg = dbcfg;
    s_arb_kbps = timing_reg_kbps(nbcfg);
    s_data_kbps = timing_reg_kbps(dbcfg);
    s_sample_point = timing_reg_sample_point(nbcfg);
    const esp_err_t err = mcp2518fd_set_normal();
    if (err != ESP_OK) {
        s_raw_timing = old_raw;
        s_arb_nbcfg = old_nb;
        s_data_nbcfg = old_db;
        (void)mcp2518fd_set_normal();
    } else {
        save_timing();
    }
    return err;
}

esp_err_t mcp2518fd_set_normal(void)
{
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    /* Rebuild the FIFO/filter configuration while in Configuration mode.
     * This also makes BUS_ON deterministic after a long offline period. */
    esp_err_t err = request_mode(REQOP_CONFIG);
    if (err != ESP_OK) {
        s_ready = false;
        return err;
    }
    if ((err = configure_controller()) != ESP_OK) {
        s_ready = false;
        return err;
    }
    err = request_mode(mode_to_reqop(s_ctrl_mode));
    if (err == ESP_OK) {
        s_offline = false;
        s_io_failures = 0;
        mcp2518fd_write_reg(REG_C1FIFOSTA1, 0);
    } else {
        s_ready = false;
    }
    return err;
}

esp_err_t mcp2518fd_set_offline(void)
{
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    /* Abort the pending TXQ object, then stop the controller. Configuration
     * mode keeps the bus silent and does not acknowledge frames. */
    uint32_t txqcon;
    esp_err_t err = mcp2518fd_read_reg(REG_C1TXQCON, &txqcon);
    if (err == ESP_OK) {
        txqcon |= (1u << 10);              /* TXABT */
        err = mcp2518fd_write_reg(REG_C1TXQCON, txqcon);
    }
    if (err == ESP_OK) {
        err = request_mode(REQOP_CONFIG);
    }
    if (err == ESP_OK) {
        s_offline = true;
        ESP_LOGI(TAG, "Controller offline (Configuration mode)");
    }
    return err;
}

bool mcp2518fd_is_offline(void)
{
    return s_offline;
}

bool mcp2518fd_is_ready(void)
{
    return s_ready;
}

esp_err_t mcp2518fd_reset(void)
{
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    esp_err_t err = request_mode(REQOP_CONFIG);
    if (err != ESP_OK) {
        return err;
    }
    if ((err = controller_reset()) != ESP_OK) {
        return err;
    }
    if ((err = request_mode(REQOP_CONFIG)) != ESP_OK) {
        return err;
    }
    if ((err = configure_controller()) != ESP_OK) {
        return err;
    }
    reset_timestamp_state();
    s_rx_drop = 0;
    s_first_rx = true;
    s_rx_std = 0;
    s_rx_ext = 0;
    s_rx_remote = 0;
    s_rx_fd = 0;
    s_rx_classic = 0;
    err = request_mode(mode_to_reqop(s_ctrl_mode));
    if (err == ESP_OK) {
        s_offline = false;
        ESP_LOGI(TAG, "Controller reset and restored to mode %u",
                 (unsigned)s_ctrl_mode);
    }
    return err;
}

esp_err_t mcp2518fd_set_ctrl_type(uint8_t type)
{
    if (type > MCP_CTRL_NON_ISO_FD) {
        return ESP_ERR_INVALID_ARG;
    }
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    const uint8_t old = s_ctrl_type;
    s_ctrl_type = type;
    esp_err_t err;
    if (s_offline) {
        /* Stay offline: enter Configuration, rebuild, do not go online. */
        err = request_mode(REQOP_CONFIG);
        if (err == ESP_OK) {
            err = configure_controller();
        }
        if (err == ESP_OK) {
            err = request_mode(REQOP_CONFIG);
        }
    } else {
        err = mcp2518fd_set_normal();
    }
    if (err != ESP_OK) {
        s_ctrl_type = old;
        if (!s_offline) {
            (void)mcp2518fd_set_normal();
        }
        return err;
    }
    save_timing();
    return ESP_OK;
}

esp_err_t mcp2518fd_set_ctrl_mode(uint8_t mode)
{
    if (mode > MCP_MODE_INTERNAL_LOOPBACK) {
        return ESP_ERR_INVALID_ARG;
    }
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    const uint8_t old = s_ctrl_mode;
    s_ctrl_mode = mode;
    esp_err_t err;
    if (s_offline) {
        err = ESP_OK;            /* applied on the next BUS_ON */
    } else {
        /* Normal -> Listen Only must pass through Configuration on some
         * silicon revisions; rebuilding also keeps filters deterministic. */
        err = mcp2518fd_set_normal();
    }
    if (err != ESP_OK) {
        s_ctrl_mode = old;
        return err;
    }
    save_timing();
    return ESP_OK;
}

uint8_t mcp2518fd_get_ctrl_type(void)
{
    return s_ctrl_type;
}

uint8_t mcp2518fd_get_ctrl_mode(void)
{
    return s_ctrl_mode;
}

esp_err_t mcp2518fd_set_filters(const mcp_filter_t *filters, size_t count)
{
    if (count > MCP_MAX_FILTERS || (count > 0 && filters == NULL)) {
        return ESP_ERR_INVALID_ARG;
    }
    if (!s_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    mcp_filter_t saved[MCP_MAX_FILTERS];
    memcpy(saved, s_filters, sizeof(saved));
    const uint8_t saved_count = s_filter_count;
    memset(s_filters, 0, sizeof(s_filters));
    if (count > 0) {
        memcpy(s_filters, filters, count * sizeof(mcp_filter_t));
    }
    s_filter_count = (uint8_t)count;
    esp_err_t err = s_offline ? ESP_OK : mcp2518fd_set_normal();
    if (err != ESP_OK) {
        memcpy(s_filters, saved, sizeof(s_filters));
        s_filter_count = saved_count;
        return err;
    }
    return ESP_OK;
}

size_t mcp2518fd_get_filter_count(void)
{
    return s_filter_count;
}

bool mcp2518fd_is_raw_timing(void)
{
    return s_raw_timing;
}

bool mcp2518fd_get_raw_timing(uint32_t *nbcfg, uint32_t *dbcfg)
{
    uint32_t nb = 0, db = 0;
    if (mcp2518fd_read_reg(REG_C1NBTCFG, &nb) != ESP_OK) {
        return false;
    }
    if (mcp2518fd_read_reg(REG_C1DBTCFG, &db) != ESP_OK) {
        return false;
    }
    if (nbcfg) *nbcfg = nb;
    if (dbcfg) *dbcfg = db;
    return true;
}

esp_err_t mcp2518fd_get_active_timing(uint32_t *arb_nbcfg,
                                      uint32_t *data_nbcfg)
{
    if (arb_nbcfg == NULL || data_nbcfg == NULL) {
        return ESP_ERR_INVALID_ARG;
    }
    if (mcp2518fd_read_reg(REG_C1NBTCFG, arb_nbcfg) != ESP_OK) {
        return ESP_FAIL;
    }
    if (mcp2518fd_read_reg(REG_C1DBTCFG, data_nbcfg) != ESP_OK) {
        return ESP_FAIL;
    }
    return ESP_OK;
}

uint32_t mcp2518fd_arb_kbps(void)
{
    return s_arb_kbps;
}

uint32_t mcp2518fd_data_kbps(void)
{
    return s_data_kbps;
}

uint8_t mcp2518fd_sample_point(void)
{
    return s_sample_point;
}

esp_err_t mcp2518fd_set_internal_loopback(void)
{
    esp_err_t err = request_mode(REQOP_CONFIG);
    if (err != ESP_OK) {
        return err;
    }
    return request_mode(REQOP_INTERNAL_LOOPBACK);
}

esp_err_t mcp2518fd_set_tdc(uint8_t mode, int8_t offset)
{
    /* TDC is only writable in Configuration mode. */
    esp_err_t err = request_mode(REQOP_CONFIG);
    if (err != ESP_OK) {
        return err;
    }

    uint32_t tdc = 0;
    if (mode == MCP_TDC_AUTO) {
        tdc = 0x00020000;                 /* TDCMOD=10: auto */
    } else if (mode == MCP_TDC_MANUAL) {
        tdc = (1u << 16) |                 /* TDCMOD=01: manual */
              (((uint32_t)offset & 0x7F) << 8);
    } else if (mode != MCP_TDC_OFF) {
        if (!s_offline) {
            (void)request_mode(REQOP_NORMAL_FD);
        }
        return ESP_ERR_INVALID_ARG;
    }
    if ((err = mcp2518fd_write_reg(REG_C1TDC, tdc)) != ESP_OK) {
        return err;
    }
    s_tdc_value = tdc;
    /* A host may change TDC while the controller is intentionally offline;
     * do not silently bring the bus back online. */
    if (s_offline) {
        return ESP_OK;
    }
    /* Restore the selected controller mode.  Hardcoding Normal here used to
     * drop Listen-Only/Internal-Loopback whenever CFG_SET also changed TDC
     * (CFG_SET always writes TDC after timing). */
    return request_mode(mode_to_reqop(s_ctrl_mode));
}

esp_err_t mcp2518fd_get_tdc(uint8_t *mode, int8_t *offset)
{
    if (mode == NULL || offset == NULL) {
        return ESP_ERR_INVALID_ARG;
    }
    uint32_t tdc;
    esp_err_t err = mcp2518fd_read_reg(REG_C1TDC, &tdc);
    if (err != ESP_OK) {
        return err;
    }
    const uint8_t tdcmod = (tdc >> 16) & 0x3;
    *mode = (tdcmod == 0) ? MCP_TDC_OFF :
            (tdcmod == 1) ? MCP_TDC_MANUAL : MCP_TDC_AUTO;
    uint8_t raw = (tdc >> 8) & 0x7F;
    if (raw & 0x40) {
        raw |= 0x80;                       /* sign-extend TDCO */
    }
    *offset = (int8_t)raw;
    return ESP_OK;
}

int8_t mcp2518fd_calibrate_tdc(void)
{
    /*
     * Empirical sweep: no scope required. For each TDCO, send a few FD/BRS
     * frames and watch the TEC increase plus send failures. A clean offset
     * transmits all frames with no TEC growth.
     */
    int8_t best = -1;
    uint32_t best_score = UINT32_MAX;

    for (int offset = -16; offset <= 16; offset++) {
        if (mcp2518fd_set_tdc(MCP_TDC_MANUAL, (int8_t)offset) != ESP_OK) {
            continue;
        }
        const uint32_t tec_before =
            (mcp2518fd_debug_trec() >> 8) & 0xFF;
        int ok = 0;
        for (int i = 0; i < 4; i++) {
            mcp2518fd_frame_t frame = {
                .id = 0x1FF, .dlc = 64, .fd = true, .brs = true,
            };
            memset(frame.data, 0x5A, sizeof(frame.data));
            if (mcp2518fd_send(&frame, pdMS_TO_TICKS(50)) == ESP_OK) {
                ok++;
            }
            vTaskDelay(1);
        }
        const uint32_t tec_after =
            (mcp2518fd_debug_trec() >> 8) & 0xFF;
        const uint32_t score = (tec_after - tec_before) * 4 +
                               (uint32_t)(4 - ok) * 100;
        if (score < best_score) {
            best_score = score;
            best = (int8_t)offset;
        }
        if (score == 0) {
            break;                         /* first clean offset is fine */
        }
    }

    if (best >= 0 && best_score <= 200) {
        mcp2518fd_set_tdc(MCP_TDC_MANUAL, best);
        return best;
    }
    mcp2518fd_set_tdc(MCP_TDC_OFF, 0);
    return -1;
}

esp_err_t mcp2518fd_send(const mcp2518fd_frame_t *frame, TickType_t timeout)
{
    /*
     * TXQ: read TXQUA, write T0/T1/data, set UINC then TXREQ.
     * Keep UINC and TXREQ in separate writes; together they can queue the
     * next uninitialized object instead of this one.
     */
    if (!s_ready || frame == NULL || frame->dlc > MCP2518FD_MAX_DATA) {
        return ESP_ERR_INVALID_ARG;
    }
    if (s_offline) {
        return ESP_ERR_INVALID_STATE;
    }
    if (s_ctrl_type == MCP_CTRL_CLASSIC && frame->fd) {
        return ESP_ERR_INVALID_ARG;
    }
    if (frame->rtr && frame->fd) {
        return ESP_ERR_INVALID_ARG;
    }
    if (!frame->fd && frame->dlc > 8) {
        return ESP_ERR_INVALID_ARG;
    }

    uint32_t txqua;
    esp_err_t err = mcp2518fd_read_reg(REG_C1TXQUA, &txqua);
    if (err != ESP_OK) {
        return err;
    }
    const uint16_t address = ram_address(txqua);

    uint32_t t0;
    if (frame->extended) {
        const uint32_t sid = (frame->id >> 18) & 0x7FF;
        const uint32_t eid = frame->id & 0x3FFFF;
        t0 = (eid << 11) | sid;
    } else {
        t0 = frame->id & 0x7FF;
    }

    const uint8_t dlc_code = frame->fd ? len_to_dlc(frame->dlc) : frame->dlc;
    uint32_t t1 = dlc_code;
    if (frame->extended) t1 |= (1u << 4);
    if (frame->rtr) t1 |= (1u << 5);
    if (frame->brs && frame->fd) t1 |= (1u << 6);
    if (frame->fd) t1 |= (1u << 7);

    uint8_t object[72] = {0};
    object[0] = (uint8_t)t0;
    object[1] = (uint8_t)(t0 >> 8);
    object[2] = (uint8_t)(t0 >> 16);
    object[3] = (uint8_t)(t0 >> 24);
    object[4] = (uint8_t)t1;
    object[5] = (uint8_t)(t1 >> 8);
    object[6] = (uint8_t)(t1 >> 16);
    object[7] = (uint8_t)(t1 >> 24);
    size_t object_length = 8;
    if (!frame->rtr) {
        memcpy(&object[8], frame->data, frame->dlc);
        object_length = 8 + ((frame->dlc + 3) & ~3u);
    }

    if ((err = ram_write(address, object, object_length)) != ESP_OK) {
        return err;
    }

    uint32_t txqcon;
    if ((err = mcp2518fd_read_reg(REG_C1TXQCON, &txqcon)) != ESP_OK) {
        return err;
    }
    txqcon |= (1u << 8); /* UINC: commit the message object */
    txqcon &= ~(1u << 9);
    if ((err = mcp2518fd_write_reg(REG_C1TXQCON, txqcon)) != ESP_OK) {
        return err;
    }
    txqcon &= ~(1u << 8);
    txqcon |= (1u << 9); /* TXREQ */
    if ((err = mcp2518fd_write_reg(REG_C1TXQCON, txqcon)) != ESP_OK) {
        return err;
    }

    const TickType_t start = xTaskGetTickCount();
    uint32_t status = 0;
    while ((xTaskGetTickCount() - start) < timeout) {
        if ((err = mcp2518fd_read_reg(REG_C1TXQSTA, &status)) != ESP_OK) {
            return err;
        }
        if (status & (1u << 2)) { /* TXQEIF: queue empty */
            break;
        }
        vTaskDelay(1);
    }
    if ((status & (1u << 2)) == 0) {
        return ESP_ERR_TIMEOUT;
    }
    if (status & (1u << 5)) { /* TXERR */
        mcp2518fd_write_reg(REG_C1TXQSTA, 0);
        return ESP_FAIL;
    }
    if (status & (1u << 7)) { /* TXABT */
        mcp2518fd_write_reg(REG_C1TXQSTA, 0);
        return ESP_ERR_INVALID_STATE;
    }
    return ESP_OK;
}

esp_err_t mcp2518fd_receive(mcp2518fd_frame_t *frame)
{
    /*
     * RX FIFO1: wait for non-empty, map FIFOUA1 + 0x400, parse
     * R0/R1/R2(timestamp)/data, then set FIFOCON1.UINC.
     * RXTSEN=1, so data starts at offset 12.
     */
    if (!s_ready || frame == NULL) {
        return ESP_ERR_INVALID_ARG;
    }
    if (s_offline) {
        return ESP_ERR_NOT_FOUND;
    }

    uint32_t status;
    esp_err_t err = mcp2518fd_read_reg(REG_C1FIFOSTA1, &status);
    if (err != ESP_OK) {
        return err;
    }
    if ((status & 1u) == 0) { /* FIFO not empty */
        return ESP_ERR_NOT_FOUND;
    }
    const bool first_rx = s_first_rx;
    s_first_rx = false;
    if ((status & (1u << 3)) && (status & (1u << 2))) {
        /* RXOVIF and FIFO full: a frame was really lost. A stale RXOVIF
         * left by power-on must not be reported as a drop; the first
         * received object is used to discard that boot-time flag. */
        if (!first_rx) {
            s_rx_drop++;
        }
        mcp2518fd_write_reg(REG_C1FIFOSTA1, 0);
    }

    uint32_t user_address;
    if ((err = mcp2518fd_read_reg(REG_C1FIFOUA1, &user_address)) != ESP_OK) {
        return err;
    }

    uint8_t object[80] = {0};
    const uint16_t rx_address = ram_address(user_address);
    if ((err = ram_read(rx_address, object, sizeof(object))) != ESP_OK) {
        return err;
    }

    const uint32_t r0 = (uint32_t)object[0] |
                        ((uint32_t)object[1] << 8) |
                        ((uint32_t)object[2] << 16) |
                        ((uint32_t)object[3] << 24);
    const uint32_t r1 = (uint32_t)object[4] |
                        ((uint32_t)object[5] << 8) |
                        ((uint32_t)object[6] << 16) |
                        ((uint32_t)object[7] << 24);
    const uint32_t ts_raw = (uint32_t)object[8] |
                            ((uint32_t)object[9] << 8) |
                            ((uint32_t)object[10] << 16) |
                            ((uint32_t)object[11] << 24);

    memset(frame, 0, sizeof(*frame));
    frame->extended = (r1 & (1u << 4)) != 0;
    frame->fd = (r1 & (1u << 7)) != 0;
    frame->brs = (r1 & (1u << 6)) != 0;
    frame->rtr = (r1 & (1u << 5)) != 0;
    if (frame->extended) {
        const uint32_t sid = r0 & 0x7FF;
        const uint32_t eid = (r0 >> 11) & 0x3FFFF;
        frame->id = (sid << 18) | eid;
    } else {
        frame->id = r0 & 0x7FF;
    }

    const uint8_t dlc_code = (uint8_t)(r1 & 0xF);
    frame->dlc = frame->rtr ? 0 : s_dlc_to_len[dlc_code];
    frame->timestamp_us = extend_timestamp(ts_raw);
    if (!frame->rtr) {
        memcpy(frame->data, &object[12], frame->dlc);
    }

    if (frame->extended) {
        s_rx_ext++;
    } else {
        s_rx_std++;
    }
    if (frame->rtr) {
        s_rx_remote++;
    }
    if (frame->fd) {
        s_rx_fd++;
    } else {
        s_rx_classic++;
    }

    uint32_t fifocon;
    if ((err = mcp2518fd_read_reg(REG_C1FIFOCON1, &fifocon)) != ESP_OK) {
        return err;
    }
    fifocon |= (1u << 8); /* UINC */
    return mcp2518fd_write_reg(REG_C1FIFOCON1, fifocon);
}

uint32_t mcp2518fd_debug_devinfo(void)
{
    uint32_t value = 0;
    mcp2518fd_read_reg(REG_DEVID, &value);
    return value;
}

uint32_t mcp2518fd_debug_osc(void)
{
    uint32_t value = 0;
    mcp2518fd_read_reg(REG_OSC, &value);
    return value;
}

uint32_t mcp2518fd_debug_trec(void)
{
    uint32_t value = 0;
    mcp2518fd_read_reg(REG_C1TREC, &value);
    return value;
}

uint32_t mcp2518fd_timestamp_us(void)
{
    uint32_t value = 0;
    mcp2518fd_read_reg(REG_C1TBC, &value);
    return value;
}

uint64_t mcp2518fd_timestamp_us64(void)
{
    uint32_t value = 0;
    if (mcp2518fd_read_reg(REG_C1TBC, &value) != ESP_OK) {
        return 0;
    }
    return extend_timestamp(value);
}

void mcp2518fd_poll_timestamp(void)
{
    /* Keep the wrap counter fresh even when the bus is idle. */
    (void)mcp2518fd_timestamp_us64();
}

uint32_t mcp2518fd_get_rx_drop(void)
{
    return s_rx_drop;
}

bool mcp2518fd_rx_pending(void)
{
    uint32_t status = 0;
    if (!s_ready || mcp2518fd_read_reg(REG_C1FIFOSTA1, &status) != ESP_OK) {
        return false;
    }
    return (status & 1u) != 0;
}

void mcp2518fd_get_rx_stats(uint32_t *standard, uint32_t *extended,
                            uint32_t *remote, uint32_t *fd,
                            uint32_t *classic)
{
    if (standard) *standard = s_rx_std;
    if (extended) *extended = s_rx_ext;
    if (remote) *remote = s_rx_remote;
    if (fd) *fd = s_rx_fd;
    if (classic) *classic = s_rx_classic;
}
