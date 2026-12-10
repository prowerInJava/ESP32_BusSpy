#include <stdbool.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <string.h>

#include "driver/gpio.h"
#include "driver/spi_master.h"
#include "esp_check.h"
#include "esp_err.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "esp_mac.h"

#define W5500_SPI_HOST SPI3_HOST
#define W5500_PIN_SCK GPIO_NUM_18
#define W5500_PIN_MOSI GPIO_NUM_17
#define W5500_PIN_MISO GPIO_NUM_16
#define W5500_PIN_CS GPIO_NUM_47
#define W5500_PIN_INT GPIO_NUM_38
#define W5500_PIN_RESET GPIO_NUM_4

#define W5500_COMMON_BLOCK 0U
#define W5500_SOCKET0_REG_BLOCK 1U
#define W5500_SOCKET0_TX_BLOCK 2U
#define W5500_SOCKET0_RX_BLOCK 3U

#define REG_RTR 0x0019U
#define REG_PHYCFGR 0x002EU
#define REG_VERSIONR 0x0039U

#define REG_S0_MR 0x0000U
#define REG_S0_CR 0x0001U
#define REG_S0_IR 0x0020U
#define REG_S0_SR 0x0003U
#define REG_S0_PORT 0x0004U
#define REG_S0_DIPR 0x000CU
#define REG_S0_DPORTR 0x0010U
#define REG_S0_TX_FSR 0x0020U
#define REG_S0_TX_RD 0x0022U
#define REG_S0_TX_WR 0x0024U
#define REG_S0_RX_RSR 0x0026U
#define REG_S0_RX_RD 0x0028U

#define W5500_S0_TX_BASE 0x4000U
#define W5500_S0_RX_BASE 0x6000U
#define W5500_TX_RX_MASK 0x07FFU
#define W5500_DIAG_PORT 5000U
#define W5500_DIAG_INTERVAL_MS 1000U

#define W5500_VERSION 0x04U
#define W5500_UDP_MODE 0x02U
#define W5500_CMD_OPEN 0x01U
#define W5500_CMD_SEND 0x20U
#define W5500_CMD_RECV 0x40U
#define W5500_SOCKET_UDP 0x22U
#define W5500_SOCKET_CLOSE 0x00U

static const char *TAG = "w5500_diag";
static spi_device_handle_t s_spi;

static esp_err_t w5500_transfer(uint16_t address, uint8_t block, bool read,
                                const uint8_t *write_data, uint8_t *read_data,
                                size_t length)
{
    if (length == 0 || length > 64 || block > 0x1FU) {
        return ESP_ERR_INVALID_ARG;
    }

    uint8_t tx[3 + 64] = {0};
    uint8_t rx[3 + 64] = {0};
    tx[0] = (uint8_t)(address >> 8);
    tx[1] = (uint8_t)address;
    tx[2] = (uint8_t)((block << 3) | (read ? 0U : 0x04U));
    if (!read) {
        if (write_data == NULL) {
            return ESP_ERR_INVALID_ARG;
        }
        memcpy(&tx[3], write_data, length);
    }

    spi_transaction_t transaction = {
        .length = (3 + length) * 8,
        .tx_buffer = tx,
        .rx_buffer = rx,
    };
    esp_err_t error = spi_device_transmit(s_spi, &transaction);
    if (error == ESP_OK && read) {
        if (read_data == NULL) {
            return ESP_ERR_INVALID_ARG;
        }
        memcpy(read_data, &rx[3], length);
    }
    return error;
}

static esp_err_t read_register(uint16_t address, uint8_t block,
                               uint8_t *data, size_t length)
{
    return w5500_transfer(address, block, true, NULL, data, length);
}

static esp_err_t write_register(uint16_t address, uint8_t block,
                                const uint8_t *data, size_t length)
{
    return w5500_transfer(address, block, false, data, NULL, length);
}

static esp_err_t read_u8(uint16_t address, uint8_t block, uint8_t *value)
{
    return read_register(address, block, value, 1);
}

static esp_err_t write_u8(uint16_t address, uint8_t block, uint8_t value)
{
    return write_register(address, block, &value, 1);
}

static esp_err_t read_u16(uint16_t address, uint8_t block, uint16_t *value)
{
    uint8_t bytes[2];
    esp_err_t error = read_register(address, block, bytes, sizeof(bytes));
    if (error == ESP_OK) {
        *value = (uint16_t)(((uint16_t)bytes[0] << 8) | bytes[1]);
    }
    return error;
}

static esp_err_t write_u16(uint16_t address, uint8_t block, uint16_t value)
{
    const uint8_t bytes[2] = {
        (uint8_t)(value >> 8),
        (uint8_t)value,
    };
    return write_register(address, block, bytes, sizeof(bytes));
}

static esp_err_t pulse_hardware_reset(void)
{
    esp_err_t error = gpio_set_level(W5500_PIN_RESET, 0);
    if (error != ESP_OK) {
        return error;
    }
    vTaskDelay(pdMS_TO_TICKS(10));
    error = gpio_set_level(W5500_PIN_RESET, 1);
    if (error != ESP_OK) {
        return error;
    }
    vTaskDelay(pdMS_TO_TICKS(100));
    return ESP_OK;
}

static esp_err_t setup_pins_and_spi(void)
{
    gpio_config_t reset_config = {
        .pin_bit_mask = 1ULL << W5500_PIN_RESET,
        .mode = GPIO_MODE_OUTPUT,
        .pull_up_en = GPIO_PULLUP_DISABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    ESP_RETURN_ON_ERROR(gpio_config(&reset_config), TAG, "configure RESET");
    ESP_RETURN_ON_ERROR(gpio_set_level(W5500_PIN_RESET, 1), TAG, "release RESET");

    gpio_config_t int_config = {
        .pin_bit_mask = 1ULL << W5500_PIN_INT,
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    ESP_RETURN_ON_ERROR(gpio_config(&int_config), TAG, "configure INT");

    spi_bus_config_t bus_config = {
        .mosi_io_num = W5500_PIN_MOSI,
        .miso_io_num = W5500_PIN_MISO,
        .sclk_io_num = W5500_PIN_SCK,
        .quadwp_io_num = -1,
        .quadhd_io_num = -1,
        .max_transfer_sz = 3 + 64,
    };
    ESP_RETURN_ON_ERROR(
        spi_bus_initialize(W5500_SPI_HOST, &bus_config, SPI_DMA_CH_AUTO),
        TAG, "initialize SPI3");

    spi_device_interface_config_t device_config = {
        .clock_speed_hz = 1 * 1000 * 1000,
        .mode = 0,
        .spics_io_num = W5500_PIN_CS,
        .queue_size = 1,
    };
    ESP_RETURN_ON_ERROR(
        spi_bus_add_device(W5500_SPI_HOST, &device_config, &s_spi),
        TAG, "add W5500 SPI device");
    return ESP_OK;
}

static bool test_version_register(void)
{
    uint8_t version = 0;
    for (unsigned attempt = 0; attempt < 5; ++attempt) {
        if (read_u8(REG_VERSIONR, W5500_COMMON_BLOCK, &version) != ESP_OK) {
            ESP_LOGE(TAG, "FAIL: VERSIONR SPI read error");
            return false;
        }
        ESP_LOGI(TAG, "VERSIONR[%u] = 0x%02X", attempt + 1, version);
        if (version != W5500_VERSION) {
            ESP_LOGE(TAG, "FAIL: expected W5500 VERSIONR 0x04");
            return false;
        }
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    ESP_LOGI(TAG, "PASS: chip ID and SPI read path");
    return true;
}

static bool test_spi_register_round_trip(void)
{
    uint16_t original = 0;
    const uint16_t pattern = 0x5AA5;
    uint16_t actual = 0;

    if (read_u16(REG_RTR, W5500_COMMON_BLOCK, &original) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: cannot read RTR");
        return false;
    }
    if (write_u16(REG_RTR, W5500_COMMON_BLOCK, pattern) != ESP_OK ||
        read_u16(REG_RTR, W5500_COMMON_BLOCK, &actual) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: SPI register write/read error");
        return false;
    }
    const bool matched = actual == pattern;
    ESP_LOGI(TAG, "%s: RTR write/read pattern 0x%04X (got 0x%04X)",
             matched ? "PASS" : "FAIL", pattern, actual);

    const esp_err_t restore_error =
        write_u16(REG_RTR, W5500_COMMON_BLOCK, original);
    uint16_t restored = 0;
    const esp_err_t verify_error =
        read_u16(REG_RTR, W5500_COMMON_BLOCK, &restored);
    if (restore_error != ESP_OK || verify_error != ESP_OK ||
        restored != original) {
        ESP_LOGE(TAG, "FAIL: RTR restore did not verify");
        return false;
    }
    ESP_LOGI(TAG, "PASS: restored RTR to 0x%04X", restored);
    return matched;
}

static bool test_reset_pin_and_interrupt_idle(void)
{
    if (write_u8(REG_S0_MR, W5500_SOCKET0_REG_BLOCK,
                 W5500_UDP_MODE) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: prepare socket register for RESET test");
        return false;
    }
    uint8_t mode = 0;
    if (read_u8(REG_S0_MR, W5500_SOCKET0_REG_BLOCK, &mode) != ESP_OK ||
        mode != W5500_UDP_MODE) {
        ESP_LOGE(TAG, "FAIL: socket register pre-reset check");
        return false;
    }

    if (pulse_hardware_reset() != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: cannot pulse GPIO%d RESET", W5500_PIN_RESET);
        return false;
    }

    uint8_t version = 0;
    if (read_u8(REG_VERSIONR, W5500_COMMON_BLOCK, &version) != ESP_OK ||
        version != W5500_VERSION) {
        ESP_LOGE(TAG, "FAIL: W5500 did not respond after hardware RESET");
        return false;
    }
    if (read_u8(REG_S0_MR, W5500_SOCKET0_REG_BLOCK, &mode) != ESP_OK ||
        mode != 0) {
        ESP_LOGE(TAG,
                 "FAIL: socket register did not reset; check GPIO4 -> RSTn");
        return false;
    }
    ESP_LOGI(TAG, "PASS: GPIO%d reset pin resets the W5500",
             W5500_PIN_RESET);

    const int int_level = gpio_get_level(W5500_PIN_INT);
    if (int_level != 1) {
        ESP_LOGE(TAG, "FAIL: INT is active at idle (GPIO%d=%d)",
                 W5500_PIN_INT, int_level);
        return false;
    }
    ESP_LOGI(TAG, "PASS: INT idle level is HIGH on GPIO%d",
             W5500_PIN_INT);
    return true;
}

static esp_err_t wait_socket_status(uint8_t expected)
{
    uint8_t status = 0;
    for (unsigned attempt = 0; attempt < 50; ++attempt) {
        if (read_u8(REG_S0_SR, W5500_SOCKET0_REG_BLOCK, &status) != ESP_OK) {
            return ESP_FAIL;
        }
        if (status == expected) {
            return ESP_OK;
        }
        if (attempt == 0 || attempt % 10 == 9) {
            ESP_LOGI(TAG, "Waiting UDP socket: Sn_SR=0x%02X (wanted 0x%02X)",
                     status, expected);
        }
        vTaskDelay(pdMS_TO_TICKS(20));
    }
    return ESP_ERR_TIMEOUT;
}

static esp_err_t configure_udp_socket(void)
{
    static const uint8_t gateway[4] = {192, 168, 4, 254};
    static const uint8_t subnet[4] = {255, 255, 255, 0};
    uint8_t mac[6] = {0};
    ESP_RETURN_ON_ERROR(esp_read_mac(mac, ESP_MAC_WIFI_STA), TAG,
                        "read ESP MAC");
    const uint8_t local_ip[4] = {
        192, 168, 4, (uint8_t)(10U + mac[5] % 200U),
    };
    if (write_register(0x0009U, W5500_COMMON_BLOCK, mac, sizeof(mac)) != ESP_OK ||
        write_register(0x0001U, W5500_COMMON_BLOCK, gateway,
                       sizeof(gateway)) != ESP_OK ||
        write_register(0x0005U, W5500_COMMON_BLOCK, subnet,
                       sizeof(subnet)) != ESP_OK ||
        write_register(0x000FU, W5500_COMMON_BLOCK, local_ip,
                       sizeof(local_ip)) != ESP_OK) {
        return ESP_FAIL;
    }

    ESP_LOGI(TAG, "Network MAC=%02X:%02X:%02X:%02X:%02X:%02X IP=%u.%u.%u.%u",
             mac[0], mac[1], mac[2], mac[3], mac[4], mac[5],
             local_ip[0], local_ip[1], local_ip[2], local_ip[3]);

    ESP_RETURN_ON_ERROR(write_u8(REG_S0_CR, W5500_SOCKET0_REG_BLOCK, 0x10U),
                        TAG, "close old socket");
    vTaskDelay(pdMS_TO_TICKS(10));
    ESP_RETURN_ON_ERROR(write_u8(REG_S0_MR, W5500_SOCKET0_REG_BLOCK,
                                 W5500_UDP_MODE),
                        TAG, "set UDP mode");
    ESP_RETURN_ON_ERROR(write_u16(REG_S0_PORT, W5500_SOCKET0_REG_BLOCK,
                                  W5500_DIAG_PORT),
                        TAG, "set local UDP port");
    ESP_RETURN_ON_ERROR(write_u8(REG_S0_CR, W5500_SOCKET0_REG_BLOCK,
                                 W5500_CMD_OPEN),
                        TAG, "open UDP socket");
    ESP_RETURN_ON_ERROR(wait_socket_status(W5500_SOCKET_UDP), TAG,
                        "wait for UDP socket");
    ESP_LOGI(TAG, "PASS: UDP socket opened on %u.%u.%u.%u:%u",
             local_ip[0], local_ip[1], local_ip[2], local_ip[3],
             W5500_DIAG_PORT);
    return ESP_OK;
}

static esp_err_t udp_broadcast(uint32_t sequence)
{
    uint16_t free_space = 0;
    if (read_u16(REG_S0_TX_FSR, W5500_SOCKET0_REG_BLOCK, &free_space) != ESP_OK) {
        return ESP_FAIL;
    }

    char payload[48];
    const int payload_len =
        snprintf(payload, sizeof(payload), "W5500-DIAG:%" PRIu32, sequence);
    if (payload_len <= 0 || payload_len >= (int)sizeof(payload)) {
        return ESP_ERR_INVALID_SIZE;
    }
    if ((uint16_t)payload_len > free_space) {
        return ESP_ERR_NO_MEM;
    }

    uint16_t tx_wr = 0;
    if (read_u16(REG_S0_TX_WR, W5500_SOCKET0_REG_BLOCK, &tx_wr) != ESP_OK) {
        return ESP_FAIL;
    }
    uint16_t tx_offset = tx_wr & W5500_TX_RX_MASK;
    if (write_register((uint16_t)(W5500_S0_TX_BASE + tx_offset),
                       W5500_SOCKET0_TX_BLOCK,
                       (const uint8_t *)payload, (size_t)payload_len) != ESP_OK) {
        return ESP_FAIL;
    }

    const uint8_t broadcast_ip[4] = {255, 255, 255, 255};
    if (write_register(REG_S0_DIPR, W5500_SOCKET0_REG_BLOCK,
                       broadcast_ip, sizeof(broadcast_ip)) != ESP_OK ||
        write_u16(REG_S0_DPORTR, W5500_SOCKET0_REG_BLOCK,
                  W5500_DIAG_PORT) != ESP_OK ||
        write_u16(REG_S0_TX_WR, W5500_SOCKET0_REG_BLOCK,
                  (uint16_t)((tx_wr + payload_len) & W5500_TX_RX_MASK)) != ESP_OK ||
        write_u8(REG_S0_CR, W5500_SOCKET0_REG_BLOCK,
                 W5500_CMD_SEND) != ESP_OK) {
        return ESP_FAIL;
    }
    return ESP_OK;
}

static esp_err_t process_udp_received(uint32_t *received_count)
{
    uint16_t received_size = 0;
    if (read_u16(REG_S0_RX_RSR, W5500_SOCKET0_REG_BLOCK,
                 &received_size) != ESP_OK) {
        return ESP_FAIL;
    }
    if (received_size == 0) {
        return ESP_OK;
    }
    if (received_size < 8) {
        ESP_LOGW(TAG, "UDP receive queue contains short packet: %u",
                 received_size);
        return ESP_ERR_INVALID_SIZE;
    }

    uint16_t rx_rd = 0;
    if (read_u16(REG_S0_RX_RD, W5500_SOCKET0_REG_BLOCK, &rx_rd) != ESP_OK) {
        return ESP_FAIL;
    }

    uint8_t header[8] = {0};
    uint16_t rx_offset = rx_rd & W5500_TX_RX_MASK;
    if (read_register((uint16_t)(W5500_S0_RX_BASE + rx_offset),
                      W5500_SOCKET0_RX_BLOCK, header, sizeof(header)) != ESP_OK) {
        return ESP_FAIL;
    }
    const uint16_t payload_len =
        (uint16_t)(((uint16_t)header[6] << 8) | header[7]);
    if (payload_len == 0 || payload_len > 48 ||
        (uint32_t)payload_len + 8U > received_size) {
        return ESP_ERR_INVALID_SIZE;
    }

    rx_offset = (rx_rd + 8U) & W5500_TX_RX_MASK;
    char payload[49] = {0};
    if (read_register((uint16_t)(W5500_S0_RX_BASE + rx_offset),
                      W5500_SOCKET0_RX_BLOCK,
                      (uint8_t *)payload, payload_len) != ESP_OK) {
        return ESP_FAIL;
    }
    payload[payload_len] = '\0';

    ++*received_count;
    ESP_LOGI(TAG,
             "PASS: UDP received from %u.%u.%u.%u:%u [%s] (#%u)",
             header[0], header[1], header[2], header[3],
             (unsigned)(((uint16_t)header[4] << 8) | header[5]),
             payload, (unsigned)*received_count);

    const uint16_t next_rd =
        (uint16_t)((rx_rd + 8U + payload_len) & W5500_TX_RX_MASK);
    if (write_u16(REG_S0_RX_RD, W5500_SOCKET0_REG_BLOCK, next_rd) != ESP_OK ||
        write_u8(REG_S0_CR, W5500_SOCKET0_REG_BLOCK,
                 W5500_CMD_RECV) != ESP_OK) {
        return ESP_FAIL;
    }
    return ESP_OK;
}

void app_main(void)
{
    ESP_LOGI(TAG, "W5500 wired UDP diagnostic firmware");
    ESP_LOGI(TAG, "Tests SPI, reset, INT, PHY and peer UDP broadcast.");

    ESP_ERROR_CHECK(setup_pins_and_spi());
    ESP_ERROR_CHECK(pulse_hardware_reset());

    const bool version_ok = test_version_register();
    const bool spi_ok = version_ok && test_spi_register_round_trip();
    const bool reset_ok = spi_ok && test_reset_pin_and_interrupt_idle();
    const bool udp_ok = reset_ok && configure_udp_socket() == ESP_OK;

    if (version_ok && spi_ok && reset_ok && udp_ok) {
        ESP_LOGI(TAG, "===== DIAGNOSTIC RESULT: PASS =====");
        ESP_LOGI(TAG,
                 "SPI, identity, reset and UDP socket setup passed.");
    } else {
        ESP_LOGE(TAG, "===== DIAGNOSTIC RESULT: FAIL =====");
        ESP_LOGE(TAG,
                 "Check module power/logic voltage, GND, SPI wiring, CS and RESET.");
    }

    uint32_t sequence = 0;
    uint32_t received_count = 0;
    bool link_up = false;
    for (;;) {
        vTaskDelay(pdMS_TO_TICKS(W5500_DIAG_INTERVAL_MS));
        ++sequence;

        uint8_t phy = 0;
        if (read_u8(REG_PHYCFGR, W5500_COMMON_BLOCK, &phy) == ESP_OK) {
            const bool new_link_up = (phy & 0x01U) != 0;
            ESP_LOGI(TAG, "PHYCFGR=0x%02X; physical link=%s",
                     phy, new_link_up ? "UP" : "DOWN");
            link_up = new_link_up;
        } else {
            ESP_LOGE(TAG, "FAIL: cannot read PHYCFGR");
        }

        if (udp_ok) {
            if (process_udp_received(&received_count) != ESP_OK) {
                ESP_LOGW(TAG, "UDP receive queue read warning");
            }
            if (link_up) {
                if (udp_broadcast(sequence) == ESP_OK) {
                    ESP_LOGI(TAG, "UDP broadcast sent: sequence=%" PRIu32,
                             sequence);
                } else {
                    ESP_LOGW(TAG, "UDP broadcast send failed");
                }
            }
        }
    }
}
