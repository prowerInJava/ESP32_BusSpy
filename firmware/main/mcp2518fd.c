#include "mcp2518fd.h"

#include <string.h>

#include "board.h"
#include "driver/gpio.h"
#include "driver/spi_master.h"
#include "esp_log.h"
#include "esp_rom_sys.h"
#include "esp_timer.h"
#include "nvs.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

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
#define FIFOSTA_RX_NOT_EMPTY (1u << 0)
#define FIFOSTA_RX_HALF_FULL (1u << 1)
#define FIFOSTA_RX_FULL (1u << 2)
#define FIFOSTA_RX_OVERFLOW (1u << 3)
/* CiFIFOCONm: PLSIZE[31:29] = 64 bytes, FSIZE[28:24] = depth - 1. */
#define MCP_FIFO_PLSIZE_64 (7u << 29)
#define MCP_RX_FIFO_FSIZE (18u << 24)
/* TXQ depth 8: 8 x 72 B = 576 B, plus 19 x 76 B RX objects = 2020 of 2048 B. */
#define MCP_TXQ_FSIZE (7u << 24)

static const char *const TAG = "mcp2518fd";

struct mcp2518fd {
    spi_host_device_t host;
    int mosi_gpio;
    int miso_gpio;
    int sck_gpio;
    int cs_gpio;
    int int_gpio;
    const char *nvs_namespace;
    spi_device_handle_t spi;
    SemaphoreHandle_t lock;
    portMUX_TYPE lock_mux;
    bool ready;
    bool offline;
    uint32_t io_failures;
    uint32_t tdc_value;
    uint32_t arb_kbps;
    uint32_t data_kbps;
    uint8_t sample_point;
    uint8_t ctrl_type;
    uint8_t ctrl_mode;
    bool raw_timing;
    uint32_t arb_nbcfg;
    uint32_t data_nbcfg;
    mcp_filter_t filters[MCP_MAX_FILTERS];
    uint8_t filter_count;
    uint32_t rx_drop;
    uint32_t rx_std;
    uint32_t rx_ext;
    uint32_t rx_remote;
    uint32_t rx_fd;
    uint32_t rx_classic;
    uint32_t ts_last;
    uint64_t ts_high;
    uint32_t timestamp_generation;
    uint32_t txqcon_base;
    uint32_t fifocon1_base;
    uint32_t txq_flush_count;
    uint32_t txq_spin_count;
    uint32_t txq_dropped;  /* objects discarded by a flush */
    uint32_t txq_last_dead_status;
    uint8_t txq_queued;   /* objects committed since the queue was seen empty */
};

static mcp2518fd_t s_devices[MCP2518FD_COUNT] = {
    {
        .host = SPI2_HOST,
        .mosi_gpio = BOARD_CAN1_MOSI_GPIO,
        .miso_gpio = BOARD_CAN1_MISO_GPIO,
        .sck_gpio = BOARD_CAN1_SCK_GPIO,
        .cs_gpio = BOARD_CAN1_CS_GPIO,
        .int_gpio = BOARD_CAN1_INT_GPIO,
        .nvs_namespace = "canfd",
        .lock_mux = portMUX_INITIALIZER_UNLOCKED,
        .offline = true,
        .arb_kbps = 500,
        .data_kbps = 2000,
        .sample_point = 80,
        .ctrl_type = MCP_CTRL_ISO_FD,
        .ctrl_mode = MCP_MODE_NORMAL,
    },
#if MCP2518FD_COUNT > 1
    {
        .host = SPI3_HOST,
        .mosi_gpio = BOARD_SPI3_MOSI_GPIO,
        .miso_gpio = BOARD_SPI3_MISO_GPIO,
        .sck_gpio = BOARD_SPI3_SCK_GPIO,
        .cs_gpio = BOARD_CAN2_CS_GPIO,
        .int_gpio = BOARD_CAN2_INT_GPIO,
        .nvs_namespace = "canfd2",
        .lock_mux = portMUX_INITIALIZER_UNLOCKED,
        .offline = true,
        .arb_kbps = 500,
        .data_kbps = 2000,
        .sample_point = 80,
        .ctrl_type = MCP_CTRL_ISO_FD,
        .ctrl_mode = MCP_MODE_NORMAL,
    },
#endif
};

mcp2518fd_t *mcp2518fd_get(unsigned index)
{
    return index < MCP2518FD_COUNT ? &s_devices[index] : NULL;
}

static esp_err_t lock_device(mcp2518fd_t *dev, bool require_ready)
{
    bool valid = false;
    for (unsigned i = 0; i < MCP2518FD_COUNT; i++) {
        valid = valid || dev == &s_devices[i];
    }
    if (!valid) {
        return ESP_ERR_INVALID_ARG;
    }
    taskENTER_CRITICAL(&dev->lock_mux);
    SemaphoreHandle_t lock = dev->lock;
    taskEXIT_CRITICAL(&dev->lock_mux);
    if (lock == NULL) {
        SemaphoreHandle_t created = xSemaphoreCreateRecursiveMutex();
        if (created == NULL) {
            return ESP_ERR_NO_MEM;
        }
        /* Publish once; allocation and SPI must never run under a task critical. */
        taskENTER_CRITICAL(&dev->lock_mux);
        if (dev->lock == NULL) {
            dev->lock = created;
            created = NULL;
        }
        lock = dev->lock;
        taskEXIT_CRITICAL(&dev->lock_mux);
        if (created != NULL) {
            vSemaphoreDelete(created);
        }
    }
    if (xSemaphoreTakeRecursive(lock, portMAX_DELAY) != pdTRUE) {
        return ESP_ERR_TIMEOUT;
    }
    if (require_ready && (!dev->ready || dev->spi == NULL)) {
        xSemaphoreGiveRecursive(lock);
        return ESP_ERR_INVALID_STATE;
    }
    return ESP_OK;
}

static void unlock_device(mcp2518fd_t *dev)
{
    xSemaphoreGiveRecursive(dev->lock);
}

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

/* Only serialized live TBC reads advance the epoch, never queued RX timestamps. */
static uint64_t extend_timestamp(mcp2518fd_t *dev, uint32_t raw)
{
    if (raw < dev->ts_last) {
        dev->ts_high += (1ULL << 32);
    }
    dev->ts_last = raw;
    return dev->ts_high | raw;
}

static void reset_runtime_state(mcp2518fd_t *dev)
{
    dev->timestamp_generation++;
    dev->ts_last = 0;
    dev->ts_high = 0;
    dev->rx_drop = 0;
    dev->rx_std = 0;
    dev->rx_ext = 0;
    dev->rx_remote = 0;
    dev->rx_fd = 0;
    dev->rx_classic = 0;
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
    if (len <= 8) return len;
    if (len <= 12) return 9;
    if (len <= 16) return 10;
    if (len <= 20) return 11;
    if (len <= 24) return 12;
    if (len <= 32) return 13;
    if (len <= 48) return 14;
    return 15;
}

static esp_err_t xfer(mcp2518fd_t *dev, const uint8_t *tx, uint8_t *rx,
                      size_t length)
{
    esp_err_t err = lock_device(dev, false);
    if (err != ESP_OK) return err;
    if (dev->spi == NULL) {
        unlock_device(dev);
        return ESP_ERR_INVALID_STATE;
    }
    spi_transaction_t transaction = {
        .length = length * 8,
        .tx_buffer = tx,
        .rx_buffer = rx,
    };
    err = spi_device_polling_transmit(dev->spi, &transaction);
    if (err != ESP_OK) {
        if (dev->ready && ++dev->io_failures >= 3) {
            dev->ready = false;
            ESP_LOGE(TAG, "%s SPI lost; controller marked unavailable",
                     dev->nvs_namespace);
        }
    } else {
        dev->io_failures = 0;
    }
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_read_reg(mcp2518fd_t *dev, uint16_t address, uint32_t *value)
{
    /* 2-byte command/address header; SFR is little-endian. */
    if (value == NULL) return ESP_ERR_INVALID_ARG;
    const uint8_t tx[6] = {
        (uint8_t)((0x03 << 4) | ((address >> 8) & 0x0F)),
        (uint8_t)address, 0, 0, 0, 0,
    };
    uint8_t rx[6] = {0};
    esp_err_t err = xfer(dev, tx, rx, sizeof(tx));
    if (err != ESP_OK) return err;
    *value = (uint32_t)rx[2] | ((uint32_t)rx[3] << 8) |
             ((uint32_t)rx[4] << 16) | ((uint32_t)rx[5] << 24);
    return ESP_OK;
}

static esp_err_t read_regs(mcp2518fd_t *dev, uint16_t address, uint32_t *values,
                           size_t count)
{
    if (values == NULL || count == 0 || count > 8) return ESP_ERR_INVALID_ARG;
    uint8_t tx[2 + 32] = {0};
    uint8_t rx[2 + 32] = {0};
    tx[0] = (uint8_t)((0x03 << 4) | ((address >> 8) & 0x0F));
    tx[1] = (uint8_t)address;
    const esp_err_t err = xfer(dev, tx, rx, 2 + 4 * count);
    if (err != ESP_OK) return err;
    for (size_t i = 0; i < count; i++) {
        const uint8_t *p = &rx[2 + 4 * i];
        values[i] = (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
                    ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
    }
    return ESP_OK;
}

esp_err_t mcp2518fd_write_reg(mcp2518fd_t *dev, uint16_t address, uint32_t value)
{
    /* Same 2-byte header, then 4 little-endian data bytes. */
    const uint8_t tx[6] = {
        (uint8_t)((0x02 << 4) | ((address >> 8) & 0x0F)),
        (uint8_t)address,
        (uint8_t)value, (uint8_t)(value >> 8),
        (uint8_t)(value >> 16), (uint8_t)(value >> 24),
    };
    return xfer(dev, tx, NULL, sizeof(tx));
}

/* The bus runs without DMA so a transaction never pays the descriptor and
 * cache-maintenance cost, which dominated the cyclic task at 1 ms. The 16-word
 * hardware FIFO caps a transaction at 64 bytes, so message-RAM objects are
 * split into word-aligned chunks. */
#define MCP_SPI_FIFO_BYTES 64
#define MCP_SPI_CHUNK 60

static esp_err_t ram_read(mcp2518fd_t *dev, uint16_t address, uint8_t *data,
                          size_t length)
{
    if (data == NULL || length > 80 || (length % 4) != 0) {
        return ESP_ERR_INVALID_ARG;
    }
    uint8_t tx[2 + MCP_SPI_CHUNK] = {0};
    uint8_t rx[2 + MCP_SPI_CHUNK] = {0};
    size_t done = 0;
    while (done < length) {
        const size_t chunk = length - done < MCP_SPI_CHUNK ? length - done
                                                           : MCP_SPI_CHUNK;
        const uint16_t chunk_address = (uint16_t)(address + done);
        tx[0] = (uint8_t)((0x03 << 4) | ((chunk_address >> 8) & 0x0F));
        tx[1] = (uint8_t)chunk_address;
        const esp_err_t err = xfer(dev, tx, rx, 2 + chunk);
        if (err != ESP_OK) return err;
        memcpy(&data[done], &rx[2], chunk);
        done += chunk;
    }
    return ESP_OK;
}

static esp_err_t ram_write(mcp2518fd_t *dev, uint16_t address, const uint8_t *data,
                           size_t length)
{
    if (data == NULL || length > 72 || (length % 4) != 0) {
        return ESP_ERR_INVALID_ARG;
    }
    uint8_t tx[2 + MCP_SPI_CHUNK];
    size_t done = 0;
    while (done < length) {
        const size_t chunk = length - done < MCP_SPI_CHUNK ? length - done
                                                           : MCP_SPI_CHUNK;
        const uint16_t chunk_address = (uint16_t)(address + done);
        tx[0] = (uint8_t)((0x02 << 4) | ((chunk_address >> 8) & 0x0F));
        tx[1] = (uint8_t)chunk_address;
        memcpy(&tx[2], &data[done], chunk);
        const esp_err_t err = xfer(dev, tx, NULL, 2 + chunk);
        if (err != ESP_OK) return err;
        done += chunk;
    }
    return ESP_OK;
}

static esp_err_t request_mode(mcp2518fd_t *dev, uint8_t reqop)
{
    /* REQOP[26:24] = requested mode, OPMOD[23:21] = current mode. */
    uint32_t con;
    esp_err_t err = mcp2518fd_read_reg(dev, REG_C1CON, &con);
    if (err != ESP_OK) return err;
    con &= ~(0x7u << 24);
    con |= ((uint32_t)(reqop & 0x7) << 24);
    err = mcp2518fd_write_reg(dev, REG_C1CON, con);
    if (err != ESP_OK) return err;

    for (int i = 0; i < 100; i++) {
        err = mcp2518fd_read_reg(dev, REG_C1CON, &con);
        if (err != ESP_OK) return err;
        if (((con >> 21) & 0x7) == reqop) return ESP_OK;
        vTaskDelay(1);
    }
    ESP_LOGE(TAG, "%s mode %u timeout, C1CON=0x%08lX", dev->nvs_namespace,
             reqop, (unsigned long)con);
    return ESP_ERR_TIMEOUT;
}

static esp_err_t controller_reset(mcp2518fd_t *dev)
{
    const uint8_t tx[2] = {0x00, 0x00};
    esp_err_t err = xfer(dev, tx, NULL, sizeof(tx));
    if (err == ESP_OK) {
        reset_runtime_state(dev);
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    return err;
}

static bool calc_bit_timing(uint32_t rate_kbps, uint8_t sample_point,
                           uint32_t *nbcfg)
{
    if (rate_kbps == 0 || rate_kbps > MCP_CLOCK_HZ / 1000u ||
        sample_point < 50 || sample_point > 95) {
        return false;
    }
    const uint32_t bit_hz = rate_kbps * 1000u;
    uint32_t best_brp = 0;
    uint32_t best_t1 = 0, best_t2 = 0;
    uint32_t best_error = UINT32_MAX;
    for (uint32_t brp = 1; brp <= 256; brp++) {
        const uint32_t total = MCP_CLOCK_HZ / ((uint64_t)bit_hz * brp);
        if (total < 5 || total > 256) continue;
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
    if (best_brp == 0) return false;
    const uint32_t sjw = best_t2 < 4 ? best_t2 : 4;
    *nbcfg = ((best_brp - 1u) << 24) | ((best_t1 - 1u) << 16) |
             ((best_t2 - 1u) << 8) | (sjw - 1u);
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
    return MCP_CLOCK_HZ / (brp * (1u + t1 + t2)) / 1000u;
}

static uint8_t timing_reg_sample_point(uint32_t reg)
{
    const uint32_t t1 = ((reg >> 16) & 0xFFu) + 1u;
    const uint32_t t2 = ((reg >> 8) & 0xFFu) + 1u;
    return (uint8_t)(((1u + t1) * 100u) / (1u + t1 + t2));
}

static uint32_t filter_obj_word(const mcp_filter_t *filter)
{
    uint32_t word = filter->id & 0x1FFFFFFFu;
    if (filter->extended) word |= (1u << 30);
    return word;
}

static uint32_t filter_mask_word(const mcp_filter_t *filter)
{
    uint32_t word = filter->mask & 0x1FFFFFFFu;
    if (filter->extended) word |= (1u << 30);
    return word;
}

static esp_err_t configure_controller(mcp2518fd_t *dev)
{
    /* Configuration mode only. TXQ: 8 x 64 B. RX FIFO1: 16 x 64 B. */
    uint32_t nbcfg = 0;
    uint32_t dbcfg = 0;
    if (dev->raw_timing) {
        if (!timing_reg_valid(dev->arb_nbcfg) ||
            !timing_reg_valid(dev->data_nbcfg)) return ESP_ERR_INVALID_ARG;
        nbcfg = dev->arb_nbcfg;
        dbcfg = dev->data_nbcfg;
    } else if (!calc_bit_timing(dev->arb_kbps, dev->sample_point, &nbcfg) ||
               !calc_bit_timing(dev->data_kbps, dev->sample_point, &dbcfg)) {
        return ESP_ERR_INVALID_ARG;
    }
    esp_err_t err = mcp2518fd_write_reg(dev, REG_C1NBTCFG, nbcfg);
    if (err != ESP_OK) return err;
    if ((err = mcp2518fd_write_reg(dev, REG_C1DBTCFG, dbcfg)) != ESP_OK) return err;
    /* TDC off by default; manual/auto values are kept across resets. */
    if ((err = mcp2518fd_write_reg(dev, REG_C1TDC, dev->tdc_value)) != ESP_OK) return err;

    /* 1 us time base: 40 MHz / 40 = 1 MHz. Used for frame timestamps. */
    if ((err = mcp2518fd_write_reg(dev, REG_C1TSCON, (1u << 16) | 39u)) != ESP_OK) return err;

    /* Optional CLKO reference: 40 MHz / 10 = 4 MHz, clock (not SOF).
     * Only CAN1 is wired to the PCNT reference input. */
    if (dev == &s_devices[0]) {
        uint32_t osc = 0;
        if ((err = mcp2518fd_read_reg(dev, REG_OSC, &osc)) != ESP_OK) return err;
        osc &= ~((3u << 5) | (1u << 4));
        osc |= (3u << 5);
        if ((err = mcp2518fd_write_reg(dev, REG_OSC, osc)) != ESP_OK) return err;
        uint32_t iocon = 0;
        if ((err = mcp2518fd_read_reg(dev, REG_IOCON, &iocon)) != ESP_OK) return err;
        iocon &= ~(1u << 29);  /* IOCON.SOF = 0: CLKO outputs clock */
        if ((err = mcp2518fd_write_reg(dev, REG_IOCON, iocon)) != ESP_OK) return err;
    }

    if ((err = mcp2518fd_write_reg(dev, REG_C1TXQCON,
                                   MCP_FIFO_PLSIZE_64 | MCP_TXQ_FSIZE |
                                   (1u << 7) |
                                   (1u << 10))) != ESP_OK) return err;
    /* 19 RX objects plus eight TX objects consume 2020 of the 2048 RAM bytes. */
    if ((err = mcp2518fd_write_reg(dev, REG_C1FIFOCON1,
                                   MCP_FIFO_PLSIZE_64 | MCP_RX_FIFO_FSIZE |
                                   FIFOCON_RXTSEN | (1u << 10))) != ESP_OK) return err;
    if ((err = mcp2518fd_write_reg(dev, REG_C1FIFOSTA1, 0)) != ESP_OK) return err;
    /* Cache the quiescent control words so a send or receive never has to read
     * them back, then drop the self-clearing command bits they may still
     * hold: FRESET read back as 1 flushes the queue on every UINC write. */
    dev->txqcon_base = 0;
    dev->fifocon1_base = 0;
    if ((err = mcp2518fd_read_reg(dev, REG_C1TXQCON, &dev->txqcon_base)) != ESP_OK) return err;
    if ((err = mcp2518fd_read_reg(dev, REG_C1FIFOCON1, &dev->fifocon1_base)) != ESP_OK) return err;
    dev->txqcon_base &= ~((1u << 8) | (1u << 9) | (1u << 10));
    dev->fifocon1_base &= ~((1u << 8) | (1u << 9) | (1u << 10));
    /* The configuration write above flushed the queue. */
    dev->txq_queued = 0;

    /* Filters: clear all eight, then either program the host list or fall
     * back to a single accept-all filter on FIFO1. */
    /* Filters must be disabled before their Object/Mask registers are changed. */
    for (uint8_t n = 0; n < MCP_MAX_FILTERS / 4; n++) {
        if ((err = mcp2518fd_write_reg(dev,
                 (uint16_t)(REG_C1FLTCON0 + 4u * n), 0)) != ESP_OK) return err;
    }
    for (uint8_t n = 0; n < MCP_MAX_FILTERS; n++) {
        if ((err = mcp2518fd_write_reg(dev,
                 (uint16_t)(REG_C1FLTOBJ0 + 8u * n), 0)) != ESP_OK) return err;
        if ((err = mcp2518fd_write_reg(dev,
                 (uint16_t)(REG_C1MASK0 + 8u * n), 0)) != ESP_OK) return err;
    }
    if (dev->filter_count == 0) {
        if ((err = mcp2518fd_write_reg(dev, REG_C1FLTCON0, 0x00000081)) != ESP_OK) return err;
    } else {
        uint32_t fltcon[MCP_MAX_FILTERS / 4] = {0};
        for (uint8_t n = 0; n < dev->filter_count; n++) {
            const mcp_filter_t *filter = &dev->filters[n];
            if ((err = mcp2518fd_write_reg(dev,
                     (uint16_t)(REG_C1FLTOBJ0 + 8u * n),
                     filter_obj_word(filter))) != ESP_OK) return err;
            if ((err = mcp2518fd_write_reg(dev,
                     (uint16_t)(REG_C1MASK0 + 8u * n),
                     filter->mask == 0 ? 0 : filter_mask_word(filter))) != ESP_OK) return err;
            fltcon[n / 4] |= ((uint32_t)0x81u) << ((n % 4) * 8);
        }
        for (uint8_t n = 0; n < MCP_MAX_FILTERS / 4; n++) {
            if ((err = mcp2518fd_write_reg(dev,
                     (uint16_t)(REG_C1FLTCON0 + 4u * n), fltcon[n])) != ESP_OK) return err;
        }
    }

    /* Reserve TXQ RAM and select one-shot TX after the FIFO sizes are set. */
    uint32_t con;
    if ((err = mcp2518fd_read_reg(dev, REG_C1CON, &con)) != ESP_OK) return err;
    con &= ~(1u << 19);                 /* STEF = 0: no TEF */
    con |= (1u << 20);                  /* TXQEN = 1 */
    con |= (1u << 16);                  /* RTXAT = 1: one-shot TX */
    if (dev->ctrl_type == MCP_CTRL_CLASSIC) {
        con |= (1u << 12);              /* BRSDIS = 1: no bit-rate switch */
    } else {
        con &= ~(1u << 12);
    }
    if (dev->ctrl_type == MCP_CTRL_NON_ISO_FD) {
        con &= ~(1u << 5);              /* ISOCRCEN = 0 */
    } else {
        con |= (1u << 5);
    }
    return mcp2518fd_write_reg(dev, REG_C1CON, con);
}

static void load_saved_timing(mcp2518fd_t *dev)
{
    nvs_handle_t handle;
    if (nvs_open(dev->nvs_namespace, NVS_READONLY, &handle) != ESP_OK) return;
    uint32_t value = 0;
    if (nvs_get_u32(handle, "arb", &value) == ESP_OK && value >= 10 && value <= 1000) {
        dev->arb_kbps = value;
    }
    if (nvs_get_u32(handle, "data", &value) == ESP_OK && value >= 50 && value <= 8000) {
        dev->data_kbps = value;
    }
    if (nvs_get_u32(handle, "sample", &value) == ESP_OK && value >= 50 && value <= 95) {
        dev->sample_point = (uint8_t)value;
    }
    uint8_t byte = 0;
    if (nvs_get_u8(handle, "type", &byte) == ESP_OK && byte <= MCP_CTRL_NON_ISO_FD) {
        dev->ctrl_type = byte;
    }
    if (nvs_get_u8(handle, "mode", &byte) == ESP_OK && byte <= MCP_MODE_INTERNAL_LOOPBACK) {
        dev->ctrl_mode = byte;
    }
    if (nvs_get_u8(handle, "raw", &byte) == ESP_OK) {
        dev->raw_timing = false;
        if (byte == 1) {
            uint32_t nbr = 0, dbr = 0;
            if (nvs_get_u32(handle, "nbr", &nbr) == ESP_OK &&
                nvs_get_u32(handle, "dbr", &dbr) == ESP_OK &&
                timing_reg_valid(nbr) && timing_reg_valid(dbr)) {
                dev->raw_timing = true;
                dev->arb_nbcfg = nbr;
                dev->data_nbcfg = dbr;
                dev->arb_kbps = timing_reg_kbps(nbr);
                dev->data_kbps = timing_reg_kbps(dbr);
                dev->sample_point = timing_reg_sample_point(nbr);
            }
        }
    }
    nvs_close(handle);
}

static void save_timing(mcp2518fd_t *dev)
{
    nvs_handle_t handle;
    if (nvs_open(dev->nvs_namespace, NVS_READWRITE, &handle) != ESP_OK) return;
    (void)nvs_set_u32(handle, "arb", dev->arb_kbps);
    (void)nvs_set_u32(handle, "data", dev->data_kbps);
    (void)nvs_set_u32(handle, "sample", dev->sample_point);
    (void)nvs_set_u8(handle, "type", dev->ctrl_type);
    (void)nvs_set_u8(handle, "mode", dev->ctrl_mode);
    (void)nvs_set_u8(handle, "raw", dev->raw_timing ? 1 : 0);
    (void)nvs_set_u32(handle, "nbr", dev->arb_nbcfg);
    (void)nvs_set_u32(handle, "dbr", dev->data_nbcfg);
    (void)nvs_commit(handle);
    nvs_close(handle);
}

static esp_err_t init_locked(mcp2518fd_t *dev)
{
    if (dev->ready) return ESP_OK;
    load_saved_timing(dev);
    dev->offline = true;

    const spi_bus_config_t bus_config = {
        .mosi_io_num = dev->mosi_gpio,
        .miso_io_num = dev->miso_gpio,
        .sclk_io_num = dev->sck_gpio,
        .quadwp_io_num = -1,
        .quadhd_io_num = -1,
        .max_transfer_sz = MCP_SPI_FIFO_BYTES,
    };
    esp_err_t err;
    if (dev->spi == NULL) {
        err = spi_bus_initialize(dev->host, &bus_config, SPI_DMA_DISABLED);
        if (err != ESP_OK && err != ESP_ERR_INVALID_STATE) {
            ESP_LOGE(TAG, "%s SPI bus init failed: %s", dev->nvs_namespace,
                     esp_err_to_name(err));
            return err;
        }
        const spi_device_interface_config_t device_config = {
            .clock_speed_hz = MCP_SPI_CLOCK_HZ,
            .mode = 0,
            .spics_io_num = dev->cs_gpio,
            .queue_size = 1,
        };
        err = spi_bus_add_device(dev->host, &device_config, &dev->spi);
        if (err != ESP_OK) {
            ESP_LOGE(TAG, "%s SPI device add failed: %s", dev->nvs_namespace,
                     esp_err_to_name(err));
            return err;
        }
    }
    const gpio_config_t int_config = {
        .pin_bit_mask = 1ULL << dev->int_gpio,
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    if ((err = gpio_config(&int_config)) != ESP_OK) return err;

    /* The controller may not be in Configuration mode after a warm reset. */
    if ((err = request_mode(dev, REQOP_CONFIG)) != ESP_OK) return err;
    if ((err = controller_reset(dev)) != ESP_OK) return err;
    if ((err = request_mode(dev, REQOP_CONFIG)) != ESP_OK) return err;
    if ((err = configure_controller(dev)) != ESP_OK) return err;
    dev->ready = true;
    dev->io_failures = 0;
    ESP_LOGI(TAG, "%s configured on SPI%d", dev->nvs_namespace, (int)dev->host + 1);
    return ESP_OK;
}

esp_err_t mcp2518fd_init(mcp2518fd_t *dev)
{
    esp_err_t err = lock_device(dev, false);
    if (err != ESP_OK) return err;
    err = init_locked(dev);
    unlock_device(dev);
    return err;
}

static esp_err_t apply_configuration(mcp2518fd_t *dev, bool offline)
{
    esp_err_t err = request_mode(dev, REQOP_CONFIG);
    if (err == ESP_OK) err = configure_controller(dev);
    if (err == ESP_OK && !offline) {
        err = request_mode(dev, mode_to_reqop(dev->ctrl_mode));
    }
    if (err == ESP_OK) {
        dev->offline = offline;
        dev->ready = true;
        dev->io_failures = 0;
    } else {
        dev->ready = false;
    }
    return err;
}

esp_err_t mcp2518fd_set_normal(mcp2518fd_t *dev)
{
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    err = apply_configuration(dev, false);
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_set_bitrate(mcp2518fd_t *dev, uint32_t arb_kbps,
                                uint32_t data_kbps, uint8_t sample_point)
{
    uint32_t nbcfg = 0, dbcfg = 0;
    if (!calc_bit_timing(arb_kbps, sample_point, &nbcfg) ||
        !calc_bit_timing(data_kbps, sample_point, &dbcfg)) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    const uint32_t old_arb = dev->arb_kbps;
    const uint32_t old_data = dev->data_kbps;
    const uint8_t old_sample = dev->sample_point;
    const bool old_raw = dev->raw_timing;
    const bool offline = dev->offline;
    dev->arb_kbps = arb_kbps;
    dev->data_kbps = data_kbps;
    dev->sample_point = sample_point;
    dev->raw_timing = false;
    err = apply_configuration(dev, offline);
    if (err != ESP_OK) {
        dev->arb_kbps = old_arb;
        dev->data_kbps = old_data;
        dev->sample_point = old_sample;
        dev->raw_timing = old_raw;
        (void)apply_configuration(dev, offline);
    } else {
        save_timing(dev);
    }
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_set_raw_timing(mcp2518fd_t *dev, uint32_t nbcfg, uint32_t dbcfg)
{
    if (!timing_reg_valid(nbcfg) || !timing_reg_valid(dbcfg)) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    const bool old_raw = dev->raw_timing;
    const uint32_t old_nb = dev->arb_nbcfg;
    const uint32_t old_db = dev->data_nbcfg;
    const uint32_t old_arb = dev->arb_kbps;
    const uint32_t old_data = dev->data_kbps;
    const uint8_t old_sample = dev->sample_point;
    const bool offline = dev->offline;
    dev->raw_timing = true;
    dev->arb_nbcfg = nbcfg;
    dev->data_nbcfg = dbcfg;
    dev->arb_kbps = timing_reg_kbps(nbcfg);
    dev->data_kbps = timing_reg_kbps(dbcfg);
    dev->sample_point = timing_reg_sample_point(nbcfg);
    err = apply_configuration(dev, offline);
    if (err != ESP_OK) {
        dev->raw_timing = old_raw;
        dev->arb_nbcfg = old_nb;
        dev->data_nbcfg = old_db;
        dev->arb_kbps = old_arb;
        dev->data_kbps = old_data;
        dev->sample_point = old_sample;
        (void)apply_configuration(dev, offline);
    } else {
        save_timing(dev);
    }
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_set_offline(mcp2518fd_t *dev)
{
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    /* Flush the TXQ, then stop the controller. Configuration mode keeps the bus
     * silent and does not acknowledge frames. */
    uint32_t txqcon;
    err = mcp2518fd_read_reg(dev, REG_C1TXQCON, &txqcon);
    if (err == ESP_OK) {
        txqcon |= (1u << 10);              /* FRESET */
        err = mcp2518fd_write_reg(dev, REG_C1TXQCON, txqcon);
        dev->txq_dropped += dev->txq_queued;
        dev->txq_queued = 0;
    }
    if (err == ESP_OK) err = request_mode(dev, REQOP_CONFIG);
    if (err == ESP_OK) {
        dev->offline = true;
    } else {
        dev->ready = false;
    }
    unlock_device(dev);
    return err;
}

bool mcp2518fd_is_offline(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return true;
    const bool value = dev->offline;
    unlock_device(dev);
    return value;
}

bool mcp2518fd_is_ready(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return false;
    const bool value = dev->ready;
    unlock_device(dev);
    return value;
}

/* ready && !offline && not listen-only under a single lock acquisition: the
 * cyclic path asks this once per frame, and three separate accessors cost
 * three mutex round trips against the RX task. */
bool mcp2518fd_can_transmit(mcp2518fd_t *dev)
{
    if (dev == NULL) return false;
    if (lock_device(dev, false) != ESP_OK) return false;
    const bool value = dev->ready && !dev->offline &&
                       dev->ctrl_mode != MCP_MODE_LISTEN_ONLY;
    unlock_device(dev);
    return value;
}

esp_err_t mcp2518fd_reset(mcp2518fd_t *dev)
{
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    err = request_mode(dev, REQOP_CONFIG);
    if (err == ESP_OK) err = controller_reset(dev);
    if (err == ESP_OK) err = apply_configuration(dev, false);
    if (err != ESP_OK) dev->ready = false;
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_set_ctrl_type(mcp2518fd_t *dev, uint8_t type)
{
    if (type > MCP_CTRL_NON_ISO_FD) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    const uint8_t old = dev->ctrl_type;
    const bool offline = dev->offline;
    dev->ctrl_type = type;
    err = apply_configuration(dev, offline);
    if (err != ESP_OK) {
        dev->ctrl_type = old;
        (void)apply_configuration(dev, offline);
    } else {
        save_timing(dev);
    }
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_set_ctrl_mode(mcp2518fd_t *dev, uint8_t mode)
{
    if (mode > MCP_MODE_INTERNAL_LOOPBACK) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    const uint8_t old = dev->ctrl_mode;
    dev->ctrl_mode = mode;
    if (!dev->offline) err = apply_configuration(dev, false);
    if (err != ESP_OK) {
        dev->ctrl_mode = old;
        (void)apply_configuration(dev, false);
    } else {
        save_timing(dev);
    }
    unlock_device(dev);
    return err;
}

uint8_t mcp2518fd_get_ctrl_type(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint8_t value = dev->ctrl_type;
    unlock_device(dev);
    return value;
}

uint8_t mcp2518fd_get_ctrl_mode(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint8_t value = dev->ctrl_mode;
    unlock_device(dev);
    return value;
}

esp_err_t mcp2518fd_set_filters(mcp2518fd_t *dev, const mcp_filter_t *filters,
                                size_t count)
{
    if (count > MCP_MAX_FILTERS || (count > 0 && filters == NULL)) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    mcp_filter_t saved[MCP_MAX_FILTERS];
    memcpy(saved, dev->filters, sizeof(saved));
    const uint8_t saved_count = dev->filter_count;
    const bool offline = dev->offline;
    memset(dev->filters, 0, sizeof(dev->filters));
    if (count > 0) memcpy(dev->filters, filters, count * sizeof(mcp_filter_t));
    dev->filter_count = (uint8_t)count;
    err = apply_configuration(dev, offline);
    if (err != ESP_OK) {
        memcpy(dev->filters, saved, sizeof(saved));
        dev->filter_count = saved_count;
        (void)apply_configuration(dev, offline);
    }
    unlock_device(dev);
    return err;
}

size_t mcp2518fd_get_filter_count(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return 0;
    const size_t value = dev->filter_count;
    unlock_device(dev);
    return value;
}

bool mcp2518fd_is_raw_timing(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return false;
    const bool value = dev->raw_timing;
    unlock_device(dev);
    return value;
}

bool mcp2518fd_get_raw_timing(mcp2518fd_t *dev, uint32_t *nbcfg, uint32_t *dbcfg)
{
    if (lock_device(dev, true) != ESP_OK) return false;
    uint32_t nb = 0, db = 0;
    esp_err_t err = mcp2518fd_read_reg(dev, REG_C1NBTCFG, &nb);
    if (err == ESP_OK) err = mcp2518fd_read_reg(dev, REG_C1DBTCFG, &db);
    if (err == ESP_OK) {
        if (nbcfg) *nbcfg = nb;
        if (dbcfg) *dbcfg = db;
    }
    unlock_device(dev);
    return err == ESP_OK;
}

esp_err_t mcp2518fd_get_active_timing(mcp2518fd_t *dev, uint32_t *arb_nbcfg,
                                      uint32_t *data_nbcfg)
{
    if (arb_nbcfg == NULL || data_nbcfg == NULL) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    uint32_t nb = 0, db = 0;
    err = mcp2518fd_read_reg(dev, REG_C1NBTCFG, &nb);
    if (err == ESP_OK) err = mcp2518fd_read_reg(dev, REG_C1DBTCFG, &db);
    if (err == ESP_OK) {
        *arb_nbcfg = nb;
        *data_nbcfg = db;
    }
    unlock_device(dev);
    return err;
}

uint32_t mcp2518fd_arb_kbps(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint32_t value = dev->arb_kbps;
    unlock_device(dev);
    return value;
}

uint32_t mcp2518fd_data_kbps(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint32_t value = dev->data_kbps;
    unlock_device(dev);
    return value;
}

uint8_t mcp2518fd_sample_point(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint8_t value = dev->sample_point;
    unlock_device(dev);
    return value;
}

esp_err_t mcp2518fd_set_internal_loopback(mcp2518fd_t *dev)
{
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    err = request_mode(dev, REQOP_CONFIG);
    if (err == ESP_OK) err = request_mode(dev, REQOP_INTERNAL_LOOPBACK);
    if (err == ESP_OK) {
        dev->offline = false;
    } else {
        dev->ready = false;
    }
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_set_tdc(mcp2518fd_t *dev, uint8_t mode, int8_t offset)
{
    if (mode > MCP_TDC_MANUAL ||
        (mode == MCP_TDC_MANUAL && (offset < -64 || offset > 63))) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    uint32_t tdc = 0;
    if (mode == MCP_TDC_AUTO) {
        tdc = 0x00020000;                 /* TDCMOD=10: auto */
    } else if (mode == MCP_TDC_MANUAL) {
        tdc = (1u << 16) | (((uint32_t)offset & 0x7F) << 8);
    }
    /* TDC is only writable in Configuration mode. */
    err = request_mode(dev, REQOP_CONFIG);
    if (err == ESP_OK) err = mcp2518fd_write_reg(dev, REG_C1TDC, tdc);
    if (err == ESP_OK) {
        dev->tdc_value = tdc;
        /* Do not silently bring an intentionally offline bus back online. */
        if (!dev->offline) err = request_mode(dev, mode_to_reqop(dev->ctrl_mode));
    }
    if (err != ESP_OK) dev->ready = false;
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_get_tdc(mcp2518fd_t *dev, uint8_t *mode, int8_t *offset)
{
    if (mode == NULL || offset == NULL) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    uint32_t tdc;
    err = mcp2518fd_read_reg(dev, REG_C1TDC, &tdc);
    if (err == ESP_OK) {
        const uint8_t tdcmod = (tdc >> 16) & 0x3;
        *mode = (tdcmod == 0) ? MCP_TDC_OFF :
                (tdcmod == 1) ? MCP_TDC_MANUAL : MCP_TDC_AUTO;
        uint8_t raw = (tdc >> 8) & 0x7F;
        if (raw & 0x40) raw |= 0x80;       /* sign-extend TDCO */
        *offset = (int8_t)raw;
    }
    unlock_device(dev);
    return err;
}

static int8_t calibrate_tdc_locked(mcp2518fd_t *dev)
{
    if (dev->offline) return -1;
    /* Empirical sweep: send FD/BRS frames and watch TEC plus send failures. */
    int8_t best = -1;
    uint32_t best_score = UINT32_MAX;
    for (int offset = -16; offset <= 16; offset++) {
        if (mcp2518fd_set_tdc(dev, MCP_TDC_MANUAL, (int8_t)offset) != ESP_OK) continue;
        const uint32_t tec_before = (mcp2518fd_debug_trec(dev) >> 8) & 0xFF;
        int ok = 0;
        for (int i = 0; i < 4; i++) {
            mcp2518fd_frame_t frame = {
                .id = 0x1FF, .dlc = 64, .fd = true, .brs = true,
            };
            memset(frame.data, 0x5A, sizeof(frame.data));
            if (mcp2518fd_send(dev, &frame, pdMS_TO_TICKS(50)) == ESP_OK) ok++;
            vTaskDelay(1);
        }
        const uint32_t tec_after = (mcp2518fd_debug_trec(dev) >> 8) & 0xFF;
        const uint32_t score = (tec_after - tec_before) * 4 + (uint32_t)(4 - ok) * 100;
        if (score < best_score) {
            best_score = score;
            best = (int8_t)offset;
        }
        if (score == 0) break;
    }
    if (best >= 0 && best_score <= 200 &&
        mcp2518fd_set_tdc(dev, MCP_TDC_MANUAL, best) == ESP_OK) return best;
    (void)mcp2518fd_set_tdc(dev, MCP_TDC_OFF, 0);
    return -1;
}

int8_t mcp2518fd_calibrate_tdc(mcp2518fd_t *dev)
{
    if (lock_device(dev, true) != ESP_OK) return -1;
    const int8_t value = calibrate_tdc_locked(dev);
    unlock_device(dev);
    return value;
}

static esp_err_t validate_frame(const mcp2518fd_t *dev,
                                const mcp2518fd_frame_t *frame)
{
    if (frame == NULL || frame->dlc > MCP2518FD_MAX_DATA) return ESP_ERR_INVALID_ARG;
    if (dev->offline) return ESP_ERR_INVALID_STATE;
    if ((dev->ctrl_type == MCP_CTRL_CLASSIC && frame->fd) ||
        (frame->rtr && frame->fd) || (!frame->fd && frame->dlc > 8)) return ESP_ERR_INVALID_ARG;
    return ESP_OK;
}

/* TXQ: write T0/T1/data at the given user address, then commit it with UINC
 * and TXREQ in a single write. TXREQ must stay asserted across that write:
 * the cached control word has TXREQ stripped, so writing it back unchanged
 * would clear the request and abort every object still waiting in the queue.
 * That sets TXABTIF, and the next reserve then flushes the whole queue. The
 * caller owns the queue state. */
static esp_err_t queue_object_locked(mcp2518fd_t *dev,
                                     const mcp2518fd_frame_t *frame,
                                     uint32_t user_address)
{
    esp_err_t err = ESP_OK;
    const uint16_t address = ram_address(user_address);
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
        object_length = 8 + ((s_dlc_to_len[dlc_code] + 3) & ~3u);
    }
    if ((err = ram_write(dev, address, object, object_length)) != ESP_OK) return err;

    uint32_t txqcon = dev->txqcon_base;
    if (txqcon == 0) {
        if ((err = mcp2518fd_read_reg(dev, REG_C1TXQCON, &txqcon)) != ESP_OK) return err;
    }
    txqcon |= (1u << 8) | (1u << 9); /* UINC commits, TXREQ stays asserted */
    if ((err = mcp2518fd_write_reg(dev, REG_C1TXQCON, txqcon)) != ESP_OK) return err;
    if (dev->txq_queued < MCP_TXQ_DEPTH) {
        dev->txq_queued++;
    }
    return ESP_OK;
}

/* TxAttemptIF, TxError, TxLostArbitration and TxAborted mark a message whose
 * transmission already failed. */
#define TXQ_DEAD_MASK ((1u << 4) | (1u << 5) | (1u << 6) | (1u << 7))
#define TXQ_NOT_FULL (1u << 0)  /* TXQNIF: at least one free object */
#define TXQ_EMPTY (1u << 2)     /* TXQEIF: queue drained */

/* Objects only enter the queue through our own UINC writes and only leave by
 * being transmitted, so the writes since the queue was last seen empty bound
 * how many objects can still be pending. A batch reserve uses that bound
 * instead of one status read per frame. */
static void note_txq_status(mcp2518fd_t *dev, uint32_t status)
{
    if (status & TXQ_EMPTY) {
        dev->txq_queued = 0;
    }
    if (status & TXQ_DEAD_MASK) {
        dev->txq_last_dead_status = status;
    }
}

/* CiTXQSTA and CiTXQUA are adjacent, so one burst read covers both. */
static esp_err_t wait_txq_empty(mcp2518fd_t *dev, TickType_t timeout,
                                uint32_t *status_out, uint32_t *address_out)
{
    const int64_t start_us = esp_timer_get_time();
    const int64_t timeout_us = (int64_t)timeout * portTICK_PERIOD_MS * 1000;
    uint32_t regs[2] = {0, 0};
    esp_err_t err = ESP_OK;
    while (true) {
        if ((err = read_regs(dev, REG_C1TXQSTA, regs, 2)) != ESP_OK) return err;
        if (regs[0] & (1u << 2)) break; /* TXQEIF: queue empty */
        if (esp_timer_get_time() - start_us >= timeout_us) break;
        esp_rom_delay_us(20);
    }
    note_txq_status(dev, regs[0]);
    if (status_out != NULL) {
        *status_out = regs[0];
    }
    if (address_out != NULL) {
        *address_out = regs[1];
    }
    if ((regs[0] & (1u << 2)) == 0) return ESP_ERR_TIMEOUT;
    return ESP_OK;
}

/* One-shot TX (RTXAT) spends its single attempt and then keeps the failed
 * message object, so anything queued behind it stalls until it is overwritten.
 * Callers therefore keep at most one message queued at a time and flush here
 * when they find the failed one, which drops that message and nothing else. */
static esp_err_t flush_txq_locked(mcp2518fd_t *dev)
{
    uint32_t txqcon = dev->txqcon_base;
    if (txqcon == 0) {
        const esp_err_t err = mcp2518fd_read_reg(dev, REG_C1TXQCON, &txqcon);
        if (err != ESP_OK) return err;
    }
    txqcon |= (1u << 10); /* FRESET */
    const esp_err_t err = mcp2518fd_write_reg(dev, REG_C1TXQCON, txqcon);
    if (err != ESP_OK) return err;
    (void)mcp2518fd_write_reg(dev, REG_C1TXQSTA, 0);
    dev->txq_flush_count++;
    dev->txq_dropped += dev->txq_queued;
    dev->txq_queued = 0;
    return ESP_OK;
}

/* Wait for a free TXQ object. The address of the object to fill is returned so
 * the caller can write it without a second status read. */
static esp_err_t acquire_txq_slot(mcp2518fd_t *dev, int64_t timeout_us,
                                  uint32_t *address_out)
{
    const int64_t start_us = esp_timer_get_time();
    uint32_t regs[2] = {0, 0};
    esp_err_t err = ESP_OK;
    bool flushed = false;
    while (true) {
        if ((err = read_regs(dev, REG_C1TXQSTA, regs, 2)) != ESP_OK) return err;
        note_txq_status(dev, regs[0]);
        if (regs[0] & TXQ_DEAD_MASK) {
            if (flushed) break;
            if ((err = flush_txq_locked(dev)) != ESP_OK) return err;
            flushed = true;
            continue;
        }
        if (regs[0] & TXQ_NOT_FULL) break;
        dev->txq_spin_count++;
        if (esp_timer_get_time() - start_us >= timeout_us) break;
        esp_rom_delay_us(20);
    }
    if (address_out != NULL) {
        *address_out = regs[1];
    }
    if ((regs[0] & TXQ_NOT_FULL) == 0) {
        return ESP_ERR_TIMEOUT;
    }
    return ESP_OK;
}

static esp_err_t txq_error(uint32_t status)
{
    if (status & (1u << 5)) return ESP_FAIL;               /* TXERR */
    if (status & ((1u << 4) | (1u << 6) | (1u << 7))) {
        return ESP_ERR_INVALID_STATE;                      /* TXATIF/TXLARB/TXABT */
    }
    return ESP_OK;
}

static esp_err_t send_locked(mcp2518fd_t *dev, const mcp2518fd_frame_t *frame,
                             TickType_t timeout)
{
    esp_err_t err = validate_frame(dev, frame);
    if (err != ESP_OK) return err;
    uint32_t user_address = 0;
    const int64_t timeout_us = (int64_t)timeout * portTICK_PERIOD_MS * 1000;
    if ((err = acquire_txq_slot(dev, timeout_us, &user_address)) != ESP_OK) return err;
    if ((err = queue_object_locked(dev, frame, user_address)) != ESP_OK) return err;
    uint32_t status = 0;
    if ((err = wait_txq_empty(dev, timeout, &status, NULL)) != ESP_OK) return err;
    if ((err = txq_error(status)) != ESP_OK) {
        (void)mcp2518fd_write_reg(dev, REG_C1TXQSTA, 0);
        return err;
    }
    return ESP_OK;
}

esp_err_t mcp2518fd_send(mcp2518fd_t *dev, const mcp2518fd_frame_t *frame,
                        TickType_t timeout)
{
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    err = send_locked(dev, frame, timeout);
    unlock_device(dev);
    return err;
}

/* Wait for an empty queue and hand back the address of the object to fill. One
 * status burst covers both, so serializing on the queue costs no extra SPI
 * traffic. The object is not reserved: the caller must serialize every TXQ
 * writer until it queues the frame, otherwise a second writer can take it in
 * between. */
esp_err_t mcp2518fd_txq_reserve_when_empty(mcp2518fd_t *dev, int64_t timeout_us,
                                          uint32_t *address_out)
{
    if (dev == NULL) return ESP_ERR_INVALID_ARG;
    const int64_t start_us = esp_timer_get_time();
    uint32_t regs[2] = {0, 0};
    esp_err_t result = ESP_ERR_TIMEOUT;
    while (true) {
        /* Sampled under the device lock, but the lock is dropped between
         * samples: the caller already serializes every TXQ writer, and holding
         * it for the whole wait would keep the RX task off the SPI bus. */
        esp_err_t err = lock_device(dev, true);
        if (err != ESP_OK) return err;
        err = read_regs(dev, REG_C1TXQSTA, regs, 2);
        if (err == ESP_OK) {
            note_txq_status(dev, regs[0]);
        }
        const bool dead = err == ESP_OK && (regs[0] & TXQ_DEAD_MASK) != 0;
        const bool empty = err == ESP_OK && (regs[0] & TXQ_EMPTY) != 0;
        if (dead) {
            /* Whatever was queued behind the failed message is gone with it. */
            (void)flush_txq_locked(dev);
        }
        unlock_device(dev);
        if (err != ESP_OK) {
            result = err;
            break;
        }
        if (dead) {
            result = ESP_ERR_INVALID_STATE;
            break;
        }
        if (empty) {
            result = ESP_OK;
            break;
        }
        if (esp_timer_get_time() - start_us >= timeout_us) break;
        esp_rom_delay_us(20);
    }
    if (address_out != NULL) {
        *address_out = regs[1];
    }
    return result;
}

/* Same contract as mcp2518fd_txq_reserve_when_empty() except that it stops as
 * soon as an object is free instead of waiting for the queue to drain, so a
 * caller that tracks its own queued frames can overlap preparing the next frame
 * with the controller transmitting the previous one. */
esp_err_t mcp2518fd_txq_reserve_when_free(mcp2518fd_t *dev, int64_t timeout_us,
                                          bool *empty_out,
                                          uint32_t *address_out)
{
    if (dev == NULL) return ESP_ERR_INVALID_ARG;
    const int64_t start_us = esp_timer_get_time();
    uint32_t regs[2] = {0, 0};
    esp_err_t result = ESP_ERR_TIMEOUT;
    bool empty = false;
    while (true) {
        /* Sampled under the device lock and dropped between samples, like the
         * empty-queue wait: holding it for the whole wait would keep the RX
         * task off the SPI bus. */
        esp_err_t err = lock_device(dev, true);
        if (err != ESP_OK) return err;
        err = read_regs(dev, REG_C1TXQSTA, regs, 2);
        if (err == ESP_OK) {
            note_txq_status(dev, regs[0]);
        }
        const bool dead = err == ESP_OK && (regs[0] & TXQ_DEAD_MASK) != 0;
        const bool free_object = err == ESP_OK && (regs[0] & TXQ_NOT_FULL) != 0;
        empty = err == ESP_OK && (regs[0] & TXQ_EMPTY) != 0;
        if (dead) {
            /* Whatever was queued behind the failed message is gone with it. */
            (void)flush_txq_locked(dev);
        }
        if (err == ESP_OK && !dead && !free_object) {
            dev->txq_spin_count++;
        }
        unlock_device(dev);
        if (err != ESP_OK) {
            result = err;
            break;
        }
        if (dead) {
            result = ESP_ERR_INVALID_STATE;
            break;
        }
        if (free_object) {
            result = ESP_OK;
            break;
        }
        if (esp_timer_get_time() - start_us >= timeout_us) break;
        esp_rom_delay_us(20);
    }
    if (empty_out != NULL) {
        *empty_out = empty;
    }
    if (address_out != NULL) {
        *address_out = regs[1];
    }
    return result;
}

esp_err_t mcp2518fd_send_queued_at(mcp2518fd_t *dev,
                                   const mcp2518fd_frame_t *frame,
                                   uint32_t user_address)
{
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    err = validate_frame(dev, frame);
    if (err == ESP_OK) err = queue_object_locked(dev, frame, user_address);
    unlock_device(dev);
    return err;
}

esp_err_t mcp2518fd_txq_flush(mcp2518fd_t *dev)
{
    if (dev == NULL) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, false);
    if (err != ESP_OK) return err;
    err = flush_txq_locked(dev);
    unlock_device(dev);
    return err;
}

/* Wait for an already queued frame to leave the controller. The device mutex is
 * only held for each status sample, so a long transmission does not keep the
 * cyclic and RX tasks off the bus. */
esp_err_t mcp2518fd_txq_drain_result(mcp2518fd_t *dev, int64_t timeout_us)
{
    const int64_t start_us = esp_timer_get_time();
    uint32_t status = 0;
    while (true) {
        esp_err_t err = lock_device(dev, false);
        if (err != ESP_OK) return err;
        uint32_t regs[2] = {0, 0};
        err = read_regs(dev, REG_C1TXQSTA, regs, 2);
        if (err == ESP_OK) {
            note_txq_status(dev, regs[0]);
            if (regs[0] & TXQ_EMPTY) {
                (void)mcp2518fd_write_reg(dev, REG_C1TXQSTA, 0);
            }
        }
        unlock_device(dev);
        if (err != ESP_OK) return err;
        status = regs[0];
        if (status & TXQ_EMPTY) break;
        if (esp_timer_get_time() - start_us >= timeout_us) return ESP_ERR_TIMEOUT;
        esp_rom_delay_us(20);
    }
    return txq_error(status);
}

uint32_t mcp2518fd_txq_flush_count(mcp2518fd_t *dev)
{
    if (dev == NULL) return 0;
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint32_t value = dev->txq_flush_count;
    unlock_device(dev);
    return value;
}

uint32_t mcp2518fd_txq_dropped_frames(mcp2518fd_t *dev)
{
    if (dev == NULL) return 0;
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint32_t value = dev->txq_dropped;
    unlock_device(dev);
    return value;
}

uint32_t mcp2518fd_txq_spin_count(mcp2518fd_t *dev)
{
    if (dev == NULL) return 0;
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint32_t value = dev->txq_spin_count;
    unlock_device(dev);
    return value;
}

uint32_t mcp2518fd_txq_last_dead_status(mcp2518fd_t *dev)
{
    if (dev == NULL) return 0;
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint32_t value = dev->txq_last_dead_status;
    unlock_device(dev);
    return value;
}

static esp_err_t receive_locked(mcp2518fd_t *dev, mcp2518fd_frame_t *frame)
{
    /* RX FIFO1: map FIFOUA1 + 0x400, parse R0/R1/R2/data, then set UINC.
     * RXTSEN=1, so data starts at offset 12. */
    if (frame == NULL) return ESP_ERR_INVALID_ARG;
    if (dev->offline) return ESP_ERR_NOT_FOUND;
    /* CiFIFOSTA1 and CiFIFOUA1 are adjacent, so one burst read covers both. */
    uint32_t fifo[2] = {0, 0};
    esp_err_t err = read_regs(dev, REG_C1FIFOSTA1, fifo, 2);
    if (err != ESP_OK) return err;
    const uint32_t status = fifo[0];
    if (status & FIFOSTA_RX_OVERFLOW) {
        if ((err = mcp2518fd_write_reg(dev, REG_C1FIFOSTA1, 0)) != ESP_OK) return err;
        /* RXOVIF is sticky: this counts overflow events, not lost frames. */
        dev->rx_drop++;
    }
    if ((status & FIFOSTA_RX_NOT_EMPTY) == 0) return ESP_ERR_NOT_FOUND;
    const uint32_t user_address = fifo[1];
    uint8_t object[80] = {0};
    const uint16_t object_address = ram_address(user_address);
    if ((err = ram_read(dev, object_address, object, 24)) != ESP_OK) return err;
    const uint32_t r0 = (uint32_t)object[0] | ((uint32_t)object[1] << 8) |
                        ((uint32_t)object[2] << 16) | ((uint32_t)object[3] << 24);
    const uint32_t r1 = (uint32_t)object[4] | ((uint32_t)object[5] << 8) |
                        ((uint32_t)object[6] << 16) | ((uint32_t)object[7] << 24);
    const uint8_t dlc_code = (uint8_t)(r1 & 0xF);
    const uint8_t data_length = s_dlc_to_len[dlc_code];
    if (data_length > 12) {
        const size_t remaining = ((size_t)data_length - 12u + 3u) & ~3u;
        if ((err = ram_read(dev, (uint16_t)(object_address + 24),
                            object + 24, remaining)) != ESP_OK) return err;
    }
    const uint32_t ts_raw = (uint32_t)object[8] | ((uint32_t)object[9] << 8) |
                            ((uint32_t)object[10] << 16) | ((uint32_t)object[11] << 24);
    uint64_t timestamp = dev->ts_high | ts_raw;
    const uint64_t live_timestamp = dev->ts_high | dev->ts_last;
    /* Queued RX may lie on either side of the latest live TBC rollover. */
    if (timestamp < live_timestamp && live_timestamp - timestamp > (1ULL << 31)) {
        timestamp += (1ULL << 32);
    } else if (timestamp > live_timestamp &&
               timestamp - live_timestamp > (1ULL << 31) &&
               dev->ts_high >= (1ULL << 32)) {
        timestamp -= (1ULL << 32);
    }

    memset(frame, 0, sizeof(*frame));
    frame->extended = (r1 & (1u << 4)) != 0;
    frame->fd = (r1 & (1u << 7)) != 0;
    frame->brs = (r1 & (1u << 6)) != 0;
    frame->esi = (r1 & (1u << 8)) != 0;
    frame->rtr = (r1 & (1u << 5)) != 0;
    if (frame->extended) {
        const uint32_t sid = r0 & 0x7FF;
        const uint32_t eid = (r0 >> 11) & 0x3FFFF;
        frame->id = (sid << 18) | eid;
    } else {
        frame->id = r0 & 0x7FF;
    }
    frame->dlc = frame->rtr ? 0 : data_length;
    frame->timestamp_us = timestamp;
    frame->timestamp_generation = dev->timestamp_generation;
    if (!frame->rtr) memcpy(frame->data, &object[12], frame->dlc);

    uint32_t fifocon = dev->fifocon1_base;
    if (fifocon == 0) {
        if ((err = mcp2518fd_read_reg(dev, REG_C1FIFOCON1, &fifocon)) != ESP_OK) return err;
    }
    fifocon |= (1u << 8); /* UINC */
    if ((err = mcp2518fd_write_reg(dev, REG_C1FIFOCON1, fifocon)) != ESP_OK) return err;
    if (frame->extended) {
        dev->rx_ext++;
    } else {
        dev->rx_std++;
    }
    if (frame->rtr) dev->rx_remote++;
    if (frame->fd) {
        dev->rx_fd++;
    } else {
        dev->rx_classic++;
    }
    return ESP_OK;
}

esp_err_t mcp2518fd_receive(mcp2518fd_t *dev, mcp2518fd_frame_t *frame)
{
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    err = receive_locked(dev, frame);
    unlock_device(dev);
    return err;
}

uint32_t mcp2518fd_debug_devinfo(mcp2518fd_t *dev)
{
    uint32_t value = 0;
    (void)mcp2518fd_read_reg(dev, REG_DEVID, &value);
    return value;
}

uint32_t mcp2518fd_debug_osc(mcp2518fd_t *dev)
{
    uint32_t value = 0;
    (void)mcp2518fd_read_reg(dev, REG_OSC, &value);
    return value;
}

uint32_t mcp2518fd_debug_trec(mcp2518fd_t *dev)
{
    uint32_t value = 0;
    (void)mcp2518fd_read_reg(dev, REG_C1TREC, &value);
    return value;
}

uint32_t mcp2518fd_trec(mcp2518fd_t *dev)
{
    if (dev == NULL) return 0;
    if (lock_device(dev, false) != ESP_OK) return 0;
    uint32_t value = 0;
    (void)mcp2518fd_read_reg(dev, REG_C1TREC, &value);
    unlock_device(dev);
    return value;
}

uint32_t mcp2518fd_timestamp_us(mcp2518fd_t *dev)
{
    return (uint32_t)mcp2518fd_timestamp_us64(dev);
}

esp_err_t mcp2518fd_read_timestamp(mcp2518fd_t *dev, uint64_t *timestamp_us, uint32_t *generation)
{
    if (timestamp_us != NULL) *timestamp_us = 0;
    if (generation != NULL) *generation = 0;
    if (timestamp_us == NULL || generation == NULL) return ESP_ERR_INVALID_ARG;
    esp_err_t err = lock_device(dev, true);
    if (err != ESP_OK) return err;
    uint32_t value;
    err = mcp2518fd_read_reg(dev, REG_C1TBC, &value);
    if (err == ESP_OK) {
        *timestamp_us = extend_timestamp(dev, value);
        *generation = dev->timestamp_generation;
    }
    unlock_device(dev);
    return err;
}

uint64_t mcp2518fd_timestamp_us64(mcp2518fd_t *dev)
{
    uint64_t timestamp = 0;
    uint32_t generation = 0;
    if (mcp2518fd_read_timestamp(dev, &timestamp, &generation) != ESP_OK) return 0;
    return timestamp;
}

void mcp2518fd_poll_timestamp(mcp2518fd_t *dev)
{
    (void)mcp2518fd_timestamp_us64(dev);
}

uint32_t mcp2518fd_get_rx_drop(mcp2518fd_t *dev)
{
    if (lock_device(dev, false) != ESP_OK) return 0;
    const uint32_t value = dev->rx_drop;
    unlock_device(dev);
    return value;
}

bool mcp2518fd_rx_pending(mcp2518fd_t *dev)
{
    if (lock_device(dev, true) != ESP_OK) return false;
    uint32_t status = 0;
    const bool pending = !dev->offline &&
                         mcp2518fd_read_reg(dev, REG_C1FIFOSTA1, &status) == ESP_OK &&
                         (status & FIFOSTA_RX_NOT_EMPTY) != 0;
    unlock_device(dev);
    return pending;
}

bool mcp2518fd_rx_fifo_half_full(mcp2518fd_t *dev)
{
    if (lock_device(dev, true) != ESP_OK) return false;
    uint32_t status = 0;
    const bool half_full = !dev->offline &&
                           mcp2518fd_read_reg(dev, REG_C1FIFOSTA1, &status) == ESP_OK &&
                           (status & (FIFOSTA_RX_HALF_FULL | FIFOSTA_RX_FULL)) != 0;
    unlock_device(dev);
    return half_full;
}

void mcp2518fd_get_rx_stats(mcp2518fd_t *dev, uint32_t *standard, uint32_t *extended,
                            uint32_t *remote, uint32_t *fd, uint32_t *classic)
{
    const bool locked = lock_device(dev, false) == ESP_OK;
    if (standard) *standard = locked ? dev->rx_std : 0;
    if (extended) *extended = locked ? dev->rx_ext : 0;
    if (remote) *remote = locked ? dev->rx_remote : 0;
    if (fd) *fd = locked ? dev->rx_fd : 0;
    if (classic) *classic = locked ? dev->rx_classic : 0;
    if (locked) unlock_device(dev);
}
